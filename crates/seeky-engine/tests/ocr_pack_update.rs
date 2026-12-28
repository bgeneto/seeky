//! A new OCR pack reads a page before the old one goes, and a replaced pack in
//! use is updated by itself (SPEC-0013-R49 and R50, ADR-0131): the whole engine
//! over a real provisioner, with a made-up source of the downloads and made-up
//! OCR packs.

// The manifest of a test is named to the provisioner, which only a debug build
// allows.
#![cfg(debug_assertions)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::ocr::{CountingEmbedder, NoPressure};
use common::{NoopEvents, TestDir, config, settle_class_changes, tiff_of, wait_until};
use seeky_core::{
    ASSET_MANIFEST_SCHEMA_VERSION, AssetClass, AssetEntry, AssetFile, AssetId, AssetLicense,
    AssetManifest, CancelToken, CpuIsaLevel, EnergySample, FileRole, GovernorMode, ImageInput,
    InferError, LicenseStatus, MEASUREMENT_SCHEMA_VERSION, OcrCapabilityIdentity, OcrEngine,
    OcrLine, OcrPageText, PlatformArch, PlatformOs, PlatformReq, ProviderId, SearchRequest,
    Workload, WorkloadMeasurement, WorkloadMetric,
};
use seeky_engine::indexing::{
    DocumentRasterizers, FakeClock, OcrLane, OcrPassHooks, OcrRunConfig, ReconcileScope,
};
use seeky_engine::{
    Engine, MakeRegistry, MeasureProviders, OcrUpdate, OpenOcrPack, ProvisioningLink, StandIns,
};
use seeky_infer::ModelRegistry;
use seeky_provision::{
    FreeSpaceProbe, GetRequest, GetResponse, HttpTransport, InstalledAssets, OcrPackProof, Proof,
    ProvisionConfig, ProvisionError, ProvisionEvent, ProvisionEventSink, ProvisionOperation,
    ProvisionOutcome, Provisioner, RetryPolicy, SystemClock, TargetProfile, TransportError,
};
use seeky_store::every_row;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const BASE: &str = "https://assets.example.invalid/stable";
const LIMIT: Duration = Duration::from_secs(120);
/// How long a test watches for something that must not happen.
const QUIET: Duration = Duration::from_millis(500);
const OLD: &str = "old";
const NEW: &str = "new";

/// The pages of the scans: the green of each and the word on it.
const WORDS: [(u8, &str); 3] = [(10, "moradia"), (20, "senhorio"), (30, "hipoteca")];

/// How a pack behaves on this computer.
#[derive(Clone, Copy)]
enum Behaves {
    Reads,
    ReadsTooLittle,
    DoesNotLoad,
    LacksMemory,
}

/// The made-up packs. The folder of a pack holds its name in `model.json`.
#[derive(Default)]
struct Packs {
    behaves: Mutex<HashMap<&'static str, Behaves>>,
    opened: Mutex<Vec<String>>,
    /// The new pack waits here when it reads the page of the proof: it says that
    /// it is there, and goes on when the test lets it.
    hold: Mutex<Option<(Sender<()>, Receiver<()>)>>,
    /// Runs once, when the old pack is opened, before its files are read.
    before_old: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl Packs {
    fn set(&self, pack: &'static str, behaves: Behaves) {
        self.behaves.lock().unwrap().insert(pack, behaves);
    }

    fn opened(&self) -> Vec<String> {
        self.opened.lock().unwrap().clone()
    }

    fn opener(self: &Arc<Self>) -> OpenOcrPack {
        let packs = Arc::clone(self);
        Arc::new(move |folder: &Path| {
            let old = folder.to_string_lossy().contains("example-old");
            if old && let Some(hook) = packs.before_old.lock().unwrap().take() {
                hook();
            }
            let name = std::fs::read_to_string(folder.join("model.json"))
                .map_err(|error| InferError::Io(error.kind()))?;
            let name = revision_of(&name).unwrap_or(name);
            packs.opened.lock().unwrap().push(name.clone());
            let behaves = packs
                .behaves
                .lock()
                .unwrap()
                .get(name.as_str())
                .copied()
                .unwrap_or(Behaves::Reads);
            match behaves {
                Behaves::DoesNotLoad => Err(InferError::NonFiniteOutput),
                Behaves::LacksMemory => Err(InferError::Io(std::io::ErrorKind::OutOfMemory)),
                Behaves::Reads | Behaves::ReadsTooLittle => Ok(Arc::new(Pack {
                    identity: OcrCapabilityIdentity::Asset {
                        asset_id: format!("ocr/{name}"),
                        revision: name.clone(),
                    },
                    name,
                    lines: if matches!(behaves, Behaves::Reads) {
                        24
                    } else {
                        3
                    },
                    packs: Arc::clone(&packs),
                })
                    as Arc<dyn OcrEngine>),
            }
        })
    }
}

struct Pack {
    identity: OcrCapabilityIdentity,
    name: String,
    lines: usize,
    packs: Arc<Packs>,
}

impl OcrEngine for Pack {
    fn identity(&self) -> &OcrCapabilityIdentity {
        &self.identity
    }

    fn supported_languages(&self) -> &[String] {
        &[]
    }

    fn recognize_page_detailed(
        &self,
        image: ImageInput<'_>,
        _cancel: &CancelToken,
    ) -> Result<OcrPageText, InferError> {
        let ImageInput::Rgb8 { width, bytes, .. } = image else {
            return Err(InferError::Cancelled);
        };
        // Only the page of the speed test is this wide.
        if width > 1_000
            && self.name == NEW
            && let Some((reached, go)) = self.packs.hold.lock().unwrap().take()
        {
            reached.send(()).expect("the test waits");
            go.recv_timeout(Duration::from_secs(120)).expect("let go");
        }
        let word = WORDS
            .iter()
            .find(|(green, _)| *green == bytes[1])
            .map_or("page", |(_, word)| word);
        let text = format!("read by the {} model {word}", self.name);
        Ok(OcrPageText {
            lines: (0..self.lines)
                .map(|_| OcrLine {
                    text: text.clone(),
                    confidence: Some(0.95),
                })
                .collect(),
            text,
            mean_confidence: Some(0.95),
            stage_timings: None,
        })
    }
}

/// The source of the downloads: every file by its hash.
#[derive(Default)]
struct Source {
    files: Mutex<HashMap<String, Vec<u8>>>,
    requests: Mutex<Vec<String>>,
    offline: AtomicBool,
    /// The body of one file waits here, once.
    held: Mutex<Option<Held>>,
}

struct Held {
    url: String,
    reached: Sender<()>,
    release: Receiver<()>,
}

/// A body that says that it is read, and gives nothing before the test lets it
/// go or drops the other end.
struct HeldBody {
    reached: Sender<()>,
    release: Option<Receiver<()>>,
    body: Box<dyn std::io::Read + Send>,
}

impl std::io::Read for HeldBody {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if let Some(release) = self.release.take() {
            let _ = self.reached.send(());
            let _ = release.recv();
        }
        self.body.read(buffer)
    }
}

impl Source {
    fn url(bytes: &[u8]) -> String {
        let sha256: [u8; 32] = Sha256::digest(bytes).into();
        format!("{BASE}/{}", seeky_core::sha256_hex(&sha256))
    }

    /// Hold the download of the file with `bytes`. The first end says when it
    /// is read; the second lets it go.
    fn hold(&self, bytes: &[u8]) -> (Receiver<()>, Sender<()>) {
        let (reached, at_source) = channel();
        let (let_go, release) = channel();
        *self.held.lock().unwrap() = Some(Held {
            url: Self::url(bytes),
            reached,
            release,
        });
        (at_source, let_go)
    }

    /// What was asked for since the last call.
    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut self.requests.lock().unwrap())
    }
}

impl HttpTransport for Source {
    fn get(&self, url: &str, _request: GetRequest) -> Result<GetResponse, TransportError> {
        self.requests.lock().unwrap().push(url.to_owned());
        if self.offline.load(Ordering::SeqCst) {
            return Err(TransportError::Offline);
        }
        let Some(body) = self.files.lock().unwrap().get(url).cloned() else {
            return Ok(GetResponse::from_bytes(404, Vec::new()));
        };
        let mut response = GetResponse::from_bytes(200, body);
        let mut held = self.held.lock().unwrap();
        if held.as_ref().is_some_and(|held| held.url == url)
            && let Some(held) = held.take()
        {
            response.body = Box::new(HeldBody {
                reached: held.reached,
                release: Some(held.release),
                body: response.body,
            });
        }
        Ok(response)
    }
}

/// What the interface hears of the installations.
struct Events {
    sent: Mutex<Vec<(&'static str, &'static str)>>,
    ended: Sender<()>,
    end: Mutex<Receiver<()>>,
}

impl Default for Events {
    fn default() -> Self {
        let (ended, end) = channel();
        Self {
            sent: Mutex::new(Vec::new()),
            ended,
            end: Mutex::new(end),
        }
    }
}

impl Events {
    /// The events of the update so far.
    fn of_the_update(&self) -> Vec<&'static str> {
        self.sent
            .lock()
            .unwrap()
            .iter()
            .filter(|(operation, _)| *operation == "ocr_update")
            .map(|(_, event)| *event)
            .collect()
    }

    fn update_ended(&self) {
        self.end
            .lock()
            .unwrap()
            .recv_timeout(LIMIT)
            .expect("the update ends");
    }
}

impl ProvisionEventSink for Events {
    fn send(&self, _event: ProvisionEvent) {}

    fn send_for(&self, operation: ProvisionOperation, event: ProvisionEvent) {
        self.sent
            .lock()
            .unwrap()
            .push((operation.as_str(), event.as_str()));
        if operation == ProvisionOperation::OcrUpdate && event == ProvisionEvent::OperationEnded {
            let _ = self.ended.send(());
        }
    }
}

struct AlwaysWorks;

impl OcrPackProof for AlwaysWorks {
    fn check(&self, _new: &Path, _installed: &Path) -> Proof {
        Proof::Works
    }
}

/// The revision of a `model.json` that is a manifest.
fn revision_of(model_json: &str) -> Option<String> {
    let manifest: serde_json::Value = serde_json::from_str(model_json).ok()?;
    manifest["revision"].as_str().map(str::to_owned)
}

/// What stands in for the measurements of the speed test.
struct Measure {
    /// Per call: whether it was for OCR alone, and the model in the pack.
    asked: Mutex<Vec<(bool, String)>>,
    fails: AtomicBool,
    done: Sender<()>,
    ran: Mutex<Receiver<()>>,
}

impl Default for Measure {
    fn default() -> Self {
        let (done, ran) = channel();
        Self {
            asked: Mutex::new(Vec::new()),
            fails: AtomicBool::new(false),
            done,
            ran: Mutex::new(ran),
        }
    }
}

impl Measure {
    fn ran(&self) {
        self.ran
            .lock()
            .unwrap()
            .recv_timeout(LIMIT)
            .expect("a measurement");
    }

    fn runs_within(&self, limit: Duration) -> bool {
        self.ran.lock().unwrap().recv_timeout(limit).is_ok()
    }

    /// The calls since the last look.
    fn asked(&self) -> Vec<(bool, String)> {
        std::mem::take(&mut self.asked.lock().unwrap())
    }

    fn stand_in(self: &Arc<Self>, data: PathBuf) -> MeasureProviders {
        let measure = Arc::clone(self);
        Box::new(move |embedder, reranker, ocr| {
            let pack = ocr.expect("an OCR pack to measure");
            let model_json = std::fs::read_to_string(pack.join("model.json")).unwrap();
            let revision = revision_of(&model_json).expect("a manifest");
            let alone = embedder.is_none() && reranker.is_none();
            measure
                .asked
                .lock()
                .unwrap()
                .push((alone, revision.clone()));
            let fails = measure.fails.load(Ordering::SeqCst);
            if !fails {
                record(&data, &revision, ORT_OF_A_TEST);
            }
            measure.done.send(()).expect("the test waits");
            if fails {
                Err(InferError::NonFiniteOutput)
            } else {
                Ok(seeky_core::summarize_provider_benchmark(&[], 0.2, 0))
            }
        })
    }
}

const ORT_OF_A_TEST: &str = "test";

/// A registry as the one of the engine, on a computer with a graphics card.
fn registry(data: &Path, events: Arc<dyn seeky_core::InferEventSink>) -> ModelRegistry {
    let plugin = data.join("made-up-plugin");
    std::fs::create_dir_all(data).unwrap();
    std::fs::write(&plugin, b"made up").unwrap();
    ModelRegistry::with_made_up_sessions(
        data.join("cache").join("ort"),
        events,
        Arc::new(|_, _| Err(InferError::NonFiniteOutput)),
    )
    .with_made_up_card(&plugin)
}

/// Leave a measurement of `revision`, taken with the runtime `ort`.
fn record(data: &Path, revision: &str, ort: &str) {
    let registry = registry(data, Arc::new(seeky_core::NoopEventSink));
    registry
        .record_measurement(WorkloadMeasurement {
            schema_version: MEASUREMENT_SCHEMA_VERSION,
            provider: ProviderId::cpu(),
            workload: Workload::Indexing,
            model_revision: revision.to_owned(),
            variant_id: "fp32-cpu".to_owned(),
            ort_version: ort.to_owned(),
            device_fingerprint: registry.device_fingerprint().to_owned(),
            driver_version: None,
            metric: WorkloadMetric::IndexingThroughput {
                items_per_second: 1.0,
            },
            peak_rss_bytes: None,
            energy: EnergySample {
                microjoules_per_item: None,
            },
            measured_at_unix_s: 1,
            spread: None,
            samples: 3,
            capped: false,
        })
        .expect("record");
}

/// A computer with its data folder, the source, and the OCR packs.
struct Computer {
    dir: TestDir,
    source: Arc<Source>,
    packs: Arc<Packs>,
    events: Arc<Events>,
    measure: Arc<Measure>,
    /// Whether the engine can be asked for measurements.
    measurable: bool,
}

impl Computer {
    fn new(name: &str) -> Self {
        Self {
            dir: TestDir::new(name).expect("test folder"),
            source: Arc::new(Source::default()),
            packs: Arc::new(Packs::default()),
            events: Arc::new(Events::default()),
            measure: Arc::default(),
            measurable: false,
        }
    }

    fn data(&self) -> PathBuf {
        config(&self.dir).data_dir
    }

    /// The file that says that a measurement is due.
    fn marker(&self) -> PathBuf {
        self.data()
            .join("cache")
            .join("providers")
            .join("ocr-measurement-due.json")
    }

    /// A pack whose `model.json` is a manifest, so that its model can be told
    /// from another one.
    fn measurable_pack(&self, name: &str) -> AssetEntry {
        let fixture = common::write_reranker_fixture(&self.dir).expect("fixture");
        let manifest = std::fs::read(fixture.join("model.json")).unwrap();
        let mut manifest: serde_json::Value = serde_json::from_slice(&manifest).unwrap();
        manifest["revision"] = name.into();
        let manifest = serde_json::to_vec(&manifest).unwrap();
        self.asset(
            &format!("ocr/example-{name}/1"),
            AssetClass::OcrPack,
            &[
                (FileRole::ModelJson, "model.json", &manifest),
                (FileRole::Onnx, "rec.onnx", format!("{name} rec").as_bytes()),
            ],
        )
    }

    fn graphics_pack(&self) -> AssetEntry {
        let mut pack = self.asset(
            "ep/webgpu/example/1",
            AssetClass::ExecutionProvider,
            &[(FileRole::RuntimeLib, "plugin.dll", b"made up plugin")],
        );
        pack.provider = "webgpu".to_owned();
        pack
    }

    /// An asset whose files the source serves.
    fn asset(&self, id: &str, class: AssetClass, files: &[(FileRole, &str, &[u8])]) -> AssetEntry {
        let files = files
            .iter()
            .map(|(role, name, bytes)| {
                let sha256: [u8; 32] = Sha256::digest(bytes).into();
                let url = Source::url(bytes);
                self.source
                    .files
                    .lock()
                    .unwrap()
                    .insert(url, bytes.to_vec());
                AssetFile {
                    role: *role,
                    path: format!("{id}/{name}"),
                    bytes: bytes.len() as u64,
                    sha256,
                }
            })
            .collect();
        AssetEntry {
            id: AssetId(id.to_owned()),
            class,
            version: "1".to_owned(),
            provider: "cpu".to_owned(),
            platform: PlatformReq {
                os: PlatformOs::Any,
                arch: PlatformArch::Any,
                isa_min: None,
            },
            hardware: None,
            license: AssetLicense {
                spdx: "Apache-2.0".to_owned(),
                status: LicenseStatus::Allowed,
                license_file: "LICENSE".to_owned(),
                notice_file: "NOTICE".to_owned(),
                upstream_url: None,
            },
            files,
        }
    }

    fn pack(&self, name: &str) -> AssetEntry {
        self.asset(
            &format!("ocr/example-{name}/1"),
            AssetClass::OcrPack,
            &[
                (FileRole::ModelJson, "model.json", name.as_bytes()),
                (FileRole::Onnx, "rec.onnx", format!("{name} rec").as_bytes()),
            ],
        )
    }

    /// Something else that the same run installs.
    fn other_asset(&self) -> AssetEntry {
        self.asset(
            "notices/example/1",
            AssetClass::Notices,
            &[(FileRole::Notice, "NOTICE", b"made up")],
        )
    }

    fn runtime(&self, version: &str) -> AssetEntry {
        let library = format!("made-up runtime {version}");
        let mut runtime = self.asset(
            &format!("runtime/example/{version}"),
            AssetClass::Runtime,
            &[(FileRole::RuntimeLib, "onnxruntime.dll", library.as_bytes())],
        );
        version.clone_into(&mut runtime.version);
        runtime
    }

    /// Install what a build whose manifest names `assets` installs.
    fn install(&self, assets: Vec<AssetEntry>) {
        Self::apply(&self.provisioner(assets, Vec::new()));
    }

    /// The provisioner of a build whose manifest names `assets`.
    fn provisioner(&self, assets: Vec<AssetEntry>, replaced: Vec<AssetEntry>) -> Provisioner {
        let manifest = AssetManifest {
            schema: ASSET_MANIFEST_SCHEMA_VERSION,
            channel: "stable".to_owned(),
            manifest_id: "stable-test".to_owned(),
            generated_at: "2026-12-27T00:00:00Z".to_owned(),
            minimum_app_version: "0.1.0".to_owned(),
            signing_key_id: None,
            assets,
        };
        let path = self.dir.join("manifest.json");
        std::fs::write(&path, serde_json::to_vec(&manifest).unwrap()).unwrap();
        let mut config = ProvisionConfig::new(
            config(&self.dir).data_dir,
            BASE,
            env!("CARGO_PKG_VERSION"),
            "stable",
        );
        config.dev_manifest = Some(path);
        config.tuning.retry = RetryPolicy::new(1, 0, 0);
        let provisioner = Provisioner::open(config, self.source.clone(), Arc::new(SystemClock))
            .expect("open the provisioner")
            .with_replaced_packs(replaced);
        provisioner.load_manifest().expect("the manifest loads");
        provisioner
    }

    fn apply(provisioner: &Provisioner) -> ProvisionOutcome {
        let manifest = provisioner.manifest().expect("loaded");
        let profile =
            TargetProfile::cpu(PlatformOs::Windows, PlatformArch::X86_64, CpuIsaLevel::Avx2);
        let plan = provisioner.plan(&manifest, &profile).expect("plan");
        provisioner.apply(&plan, &()).expect("apply")
    }

    /// An installation that has the old pack.
    fn install_the_old_pack(&self) -> AssetEntry {
        let old = self.pack(OLD);
        Self::apply(&self.provisioner(vec![old.clone()], Vec::new()));
        old
    }

    fn corpus(&self) -> PathBuf {
        self.dir.join("corpus")
    }

    fn installed_pack(&self) -> PathBuf {
        InstalledAssets::read(&config(&self.dir).data_dir)
            .ocr_pack_dir()
            .expect("an OCR pack is installed")
    }

    fn pack_dir(&self, pack: &AssetEntry) -> PathBuf {
        seeky_provision::AssetPaths::new(config(&self.dir).data_dir).asset_dir(
            pack.class,
            &pack.id,
            &pack.version,
        )
    }

    /// The application started after an update that names `assets`.
    fn start(&self, assets: Vec<AssetEntry>, old: &AssetEntry) -> Engine {
        let engine = self.open();
        self.attach(&engine, assets, old);
        engine
    }

    /// The engine, before the provisioner is attached.
    fn open(&self) -> Engine {
        let lane = Arc::new(OcrLane::production(
            OcrRunConfig::default(),
            Arc::new(DocumentRasterizers::new(None)),
            Arc::new(FakeClock::new(1_000)),
            Arc::new(NoPressure(AtomicBool::new(false))),
            Arc::new(|| GovernorMode::Default),
            OcrPassHooks::default(),
        ));
        let mut stand_ins = StandIns {
            embedder: Some(Arc::new(CountingEmbedder::new())),
            ocr: Some(lane),
            ocr_packs: Some(self.packs.opener()),
            ..StandIns::default()
        };
        if self.measurable {
            let data = self.data();
            let make: MakeRegistry = Box::new(move |events| registry(&data, events));
            stand_ins.models = Some((self.dir.join("no-text-model"), make));
            stand_ins.speed_test = Some(self.measure.stand_in(self.data()));
        }
        let engine = Engine::open_with_stand_ins_for_test(
            config(&self.dir),
            Arc::new(NoopEvents),
            stand_ins,
        )
        .expect("open the engine");
        engine.set_ocr_enabled(true).expect("OCR on");
        engine.set_image_ocr(true).expect("images on");
        settle_class_changes(&engine);
        std::fs::create_dir_all(self.corpus()).unwrap();
        // A second start has the folder already.
        if let Ok(root) = engine.add_root(&self.corpus()) {
            engine
                .set_root_watching(&root.id, false)
                .expect("no watcher");
        }
        engine
    }

    fn attach(&self, engine: &Engine, assets: Vec<AssetEntry>, old: &AssetEntry) {
        let link = Arc::new(ProvisioningLink::new(self.events.clone()));
        link.attach(Arc::new(self.provisioner(assets, vec![old.clone()])));
        engine.attach_provisioning(link);
    }

    /// Add a scan of one page and say which model read it.
    fn scan_is_read_by(&self, engine: &Engine, page: usize) -> String {
        let (green, word) = WORDS[page];
        std::fs::write(
            self.corpus().join(format!("{word}.tif")),
            tiff_of(&[Some([220, green, 220])]),
        )
        .unwrap();
        let control = engine.index_control();
        let _ = control.reconcile(ReconcileScope::All);
        let mut snippet = String::new();
        assert!(
            wait_until(|| {
                let request = SearchRequest {
                    query: word.into(),
                    limit: Some(5),
                    utc_offset_minutes: None,
                    typing: false,
                };
                let hits = engine.search(&request).expect("search").hits;
                snippet = hits
                    .into_iter()
                    .find(|hit| hit.snippet.contains("model"))
                    .map(|hit| hit.snippet)
                    .unwrap_or_default();
                !snippet.is_empty()
            }),
            "the scan was not read: {:?}",
            control.status()
        );
        let model = [OLD, NEW]
            .into_iter()
            .find(|model| snippet.contains(&format!("{model} model")));
        model.unwrap_or_else(|| panic!("{snippet}")).to_owned()
    }
}

// SPEC-0013-R49
#[test]
fn ocr_reads_with_the_old_pack_until_the_new_one_has_read_a_page() {
    let computer = Computer::new("ocr-pack-proof-held");
    let old = computer.install_the_old_pack();
    let new = computer.pack(NEW);
    let engine = computer.start(vec![new.clone()], &old);
    assert_eq!(computer.scan_is_read_by(&engine, 0), OLD);

    let (reached, proof_reached) = channel();
    let (go, held) = channel();
    *computer.packs.hold.lock().unwrap() = Some((reached, held));
    std::thread::scope(|scope| {
        let update = scope.spawn(|| engine.apply_first_run().expect("the update"));
        proof_reached
            .recv_timeout(Duration::from_secs(120))
            .expect("the new pack reads the page of the proof");
        assert_eq!(computer.installed_pack(), computer.pack_dir(&old));
        assert_eq!(computer.scan_is_read_by(&engine, 1), OLD);
        go.send(()).expect("the proof waits");
        let outcome = update.join().expect("the update ran");
        assert!(outcome.installed.contains(&new.id));
    });

    assert_eq!(computer.installed_pack(), computer.pack_dir(&new));
    engine.shutdown().expect("shutdown");
}

// SPEC-0013-R49
#[test]
fn the_new_ocr_pack_reads_the_next_pass_without_a_restart() {
    let computer = Computer::new("ocr-pack-next-pass");
    let old = computer.install_the_old_pack();
    let new = computer.pack(NEW);
    let engine = computer.start(vec![new.clone()], &old);
    assert_eq!(computer.scan_is_read_by(&engine, 0), OLD);

    engine.apply_first_run().expect("the update");

    assert_eq!(computer.scan_is_read_by(&engine, 1), NEW);
    assert!(!computer.pack_dir(&old).exists());
    engine.shutdown().expect("shutdown");
}

// SPEC-0013-R49
#[test]
fn the_first_run_set_keeps_the_old_ocr_pack_when_the_new_one_does_not_load() {
    for (name, behaves) in [
        ("ocr-pack-no-load", Behaves::DoesNotLoad),
        ("ocr-pack-no-read", Behaves::ReadsTooLittle),
    ] {
        let computer = Computer::new(name);
        let old = computer.install_the_old_pack();
        let new = computer.pack(NEW);
        let other = computer.other_asset();
        computer.packs.set(NEW, behaves);
        let engine = computer.start(vec![new.clone(), other.clone()], &old);

        let outcome = engine.apply_first_run().expect("the rest installs");

        assert_eq!(outcome.refused, Some(new.id.clone()));
        assert_eq!(outcome.installed, vec![other.id]);
        assert_eq!(computer.installed_pack(), computer.pack_dir(&old));
        assert!(!computer.pack_dir(&new).exists());
        assert_eq!(computer.scan_is_read_by(&engine, 0), OLD);
        engine.shutdown().expect("shutdown");
    }
}

// SPEC-0013-R49
#[test]
fn too_little_memory_does_not_refuse_an_ocr_pack() {
    let computer = Computer::new("ocr-pack-memory");
    let old = computer.install_the_old_pack();
    let new = computer.pack(NEW);
    computer.packs.set(NEW, Behaves::LacksMemory);
    let engine = computer.start(vec![new.clone()], &old);

    let outcome = engine.apply_first_run().expect("the run");

    assert_eq!(outcome.refused, None);
    assert_eq!(outcome.unproved, Some(new.id.clone()));
    assert_eq!(computer.installed_pack(), computer.pack_dir(&old));
    assert!(computer.pack_dir(&new).join("model.json").is_file());
    engine.shutdown().expect("shutdown");
}

// SPEC-0013-R49: where the pack in use fails too, the computer is at fault.
#[test]
fn a_computer_that_cannot_read_with_the_old_pack_either_refuses_nothing() {
    let computer = Computer::new("ocr-pack-control");
    let old = computer.install_the_old_pack();
    let new = computer.pack(NEW);
    computer.packs.set(OLD, Behaves::DoesNotLoad);
    computer.packs.set(NEW, Behaves::DoesNotLoad);
    let engine = computer.start(vec![new.clone()], &old);

    let outcome = engine.apply_first_run().expect("the run");

    assert_eq!(outcome.refused, None);
    assert_eq!(outcome.unproved, Some(new.id.clone()));
    assert!(computer.pack_dir(&new).join("model.json").is_file());
    let opened = computer.packs.opened();
    assert!(
        opened.windows(2).any(|pair| pair == [NEW, OLD]),
        "{opened:?}"
    );
    engine.shutdown().expect("shutdown");
}

// SPEC-0013-R49: an update can replace the pack between the read of the record
// and the open of its files.
#[test]
fn a_pack_that_goes_while_it_is_opened_is_read_from_the_record_again() {
    let computer = Arc::new(Computer::new("ocr-pack-gone"));
    let old = computer.install_the_old_pack();
    let new = computer.pack(NEW);
    let update = computer.provisioner(vec![new.clone()], vec![old.clone()]);
    update.set_ocr_pack_proof(Arc::new(AlwaysWorks));
    *computer.packs.before_old.lock().unwrap() = Some(Box::new(move || {
        Computer::apply(&update);
    }));

    // Turning OCR on loads the pack, and the update runs in the middle of it.
    let engine = computer.start(vec![new.clone()], &old);

    assert_eq!(computer.packs.opened(), [NEW]);
    assert_eq!(computer.scan_is_read_by(&engine, 0), NEW);
    engine.shutdown().expect("shutdown");
}

// SPEC-0013-R49
#[test]
fn a_left_folder_of_a_replaced_pack_goes_when_the_provisioner_is_attached() {
    let computer = Computer::new("ocr-pack-sweep");
    let old = computer.install_the_old_pack();
    let new = computer.pack(NEW);
    let update = computer.provisioner(vec![new.clone()], vec![old.clone()]);
    update.set_ocr_pack_proof(Arc::new(AlwaysWorks));
    Computer::apply(&update);
    drop(update);
    let left = computer.pack_dir(&old);
    std::fs::create_dir_all(&left).unwrap();
    std::fs::write(left.join("model.json"), OLD).unwrap();

    let engine = computer.start(vec![new.clone()], &old);

    assert!(wait_until(|| !left.exists()));
    assert_eq!(computer.installed_pack(), computer.pack_dir(&new));
    engine.shutdown().expect("shutdown");
}

/// A computer that has the old pack and the runtime, and an update of the app
/// that names another OCR pack.
struct Replaced {
    computer: Computer,
    old: AssetEntry,
    new: AssetEntry,
    runtime: AssetEntry,
    graphics: Option<AssetEntry>,
}

/// The files of the new pack, as the source names them.
fn new_files() -> Vec<String> {
    let mut files = vec![
        Source::url(NEW.as_bytes()),
        Source::url(format!("{NEW} rec").as_bytes()),
    ];
    files.sort();
    files
}

impl Replaced {
    fn new(name: &str) -> Self {
        let computer = Computer::new(name);
        let old = computer.pack(OLD);
        let runtime = computer.runtime("1");
        computer.install(vec![runtime.clone(), old.clone()]);
        let new = computer.pack(NEW);
        computer.source.asked();
        Self {
            computer,
            old,
            new,
            runtime,
            graphics: None,
        }
    }

    /// As [`Replaced::new`], on an engine that can be asked for measurements,
    /// with the graphics pack or without it.
    fn measurable(name: &str, graphics: bool) -> Self {
        let mut computer = Computer::new(name);
        computer.measurable = true;
        let old = computer.measurable_pack(OLD);
        let runtime = computer.runtime("1");
        computer.install(vec![runtime.clone(), old.clone()]);
        let graphics = graphics.then(|| computer.graphics_pack());
        if let Some(pack) = &graphics {
            let provisioner =
                computer.provisioner(vec![runtime.clone(), old.clone(), pack.clone()], Vec::new());
            let manifest = provisioner.manifest().expect("loaded");
            let profile =
                TargetProfile::cpu(PlatformOs::Windows, PlatformArch::X86_64, CpuIsaLevel::Avx2);
            let plan = provisioner
                .plan_pack(&manifest, &profile, "webgpu")
                .expect("plan");
            provisioner.apply(&plan, &()).expect("apply");
        }
        let new = computer.measurable_pack(NEW);
        computer.source.asked();
        Self {
            computer,
            old,
            new,
            runtime,
            graphics,
        }
    }

    fn manifest(&self) -> Vec<AssetEntry> {
        let mut assets = vec![self.runtime.clone(), self.new.clone()];
        assets.extend(self.graphics.clone());
        assets
    }

    fn start(&self) -> Engine {
        self.computer.start(self.manifest(), &self.old)
    }

    fn attach(&self, engine: &Engine) {
        self.computer.attach(engine, self.manifest(), &self.old);
    }

    fn installed(&self) -> &'static str {
        let folder = self.computer.installed_pack();
        if folder == self.computer.pack_dir(&self.new) {
            NEW
        } else {
            assert_eq!(folder, self.computer.pack_dir(&self.old));
            OLD
        }
    }

    fn updated(&self) {
        self.computer.events.update_ended();
    }

    fn events(&self) -> Vec<&'static str> {
        self.computer.events.of_the_update()
    }
}

// SPEC-0013-R50
#[test]
fn a_replaced_ocr_pack_in_use_is_updated_after_the_start() {
    let replaced = Replaced::new("ocr-update-start");
    let engine = replaced.start();

    replaced.updated();

    assert_eq!(replaced.installed(), NEW);
    assert!(!replaced.computer.pack_dir(&replaced.old).exists());
    assert_eq!(engine.ocr_update(), OcrUpdate::None);
    let events = replaced.events();
    assert_eq!(events.first(), Some(&"operation_started"));
    assert_eq!(events.last(), Some(&"operation_ended"));
    assert!(events.contains(&"asset_installed"), "{events:?}");
    assert_eq!(replaced.computer.scan_is_read_by(&engine, 0), NEW);
    // The button after the update has been made.
    replaced.computer.source.asked();
    engine.update_ocr_pack().expect("nothing is left to do");
    assert!(replaced.computer.source.asked().is_empty());
    assert_eq!(replaced.events(), events);
    engine.shutdown().expect("shutdown");
}

// SPEC-0013-R50
#[test]
fn turning_ocr_on_starts_the_waiting_update() {
    let replaced = Replaced::new("ocr-update-on");
    let engine = replaced.computer.open();
    engine.set_ocr_enabled(false).expect("OCR off");
    replaced.attach(&engine);
    assert_eq!(engine.ocr_update(), OcrUpdate::None);
    assert!(replaced.events().is_empty());

    engine.set_ocr_enabled(true).expect("OCR on");
    replaced.updated();

    assert_eq!(replaced.installed(), NEW);
    assert_eq!(replaced.computer.scan_is_read_by(&engine, 0), NEW);
    engine.shutdown().expect("shutdown");
}

// SPEC-0013-R50
#[test]
fn a_failed_ocr_update_keeps_the_old_pack_and_waits_for_the_next_start() {
    let replaced = Replaced::new("ocr-update-offline");
    replaced
        .computer
        .source
        .offline
        .store(true, Ordering::SeqCst);
    let engine = replaced.start();

    replaced.updated();

    assert_eq!(replaced.installed(), OLD);
    assert_eq!(engine.ocr_update(), OcrUpdate::Waiting);
    let events = replaced.events();
    assert!(!events.contains(&"provision_failed"), "{events:?}");
    assert_eq!(replaced.computer.scan_is_read_by(&engine, 0), OLD);
    // OCR that is on already is not turned on.
    engine.set_ocr_enabled(true).expect("OCR on");
    assert_eq!(replaced.events(), events);
    engine.shutdown().expect("shutdown");

    replaced
        .computer
        .source
        .offline
        .store(false, Ordering::SeqCst);
    let engine = replaced.start();
    replaced.updated();

    assert_eq!(replaced.installed(), NEW);
    engine.shutdown().expect("shutdown");
}

// SPEC-0013-R50
#[test]
fn no_ocr_update_when_ocr_is_off_or_was_never_installed() {
    let replaced = Replaced::new("ocr-update-off");
    let engine = replaced.computer.open();
    engine.set_ocr_enabled(false).expect("OCR off");
    replaced.attach(&engine);
    assert_eq!(engine.ocr_update(), OcrUpdate::None);
    engine.update_ocr_pack().expect("nothing to do");
    assert!(replaced.events().is_empty());
    assert!(replaced.computer.source.asked().is_empty());
    engine.shutdown().expect("shutdown");

    let computer = Computer::new("ocr-update-never");
    let old = computer.pack(OLD);
    let runtime = computer.runtime("1");
    computer.install(vec![runtime.clone()]);
    let new = computer.pack(NEW);
    computer.source.asked();
    let engine = computer.start(vec![runtime, new], &old);
    assert_eq!(engine.ocr_update(), OcrUpdate::None);
    engine.update_ocr_pack().expect("nothing to do");
    assert!(computer.events.of_the_update().is_empty());
    assert!(computer.source.asked().is_empty());
    engine.shutdown().expect("shutdown");
}

// SPEC-0013-R50
#[test]
fn an_ocr_update_waits_for_the_runtime_of_the_manifest() {
    let mut replaced = Replaced::new("ocr-update-runtime");
    // The update of the app names another runtime too.
    replaced.runtime = replaced.computer.runtime("2");
    let engine = replaced.start();
    assert_eq!(engine.ocr_update(), OcrUpdate::None);
    assert!(replaced.events().is_empty());
    assert!(replaced.computer.source.asked().is_empty());
    engine.shutdown().expect("shutdown");

    replaced.computer.install(vec![replaced.runtime.clone()]);
    let engine = replaced.start();
    replaced.updated();

    assert_eq!(replaced.installed(), NEW);
    engine.shutdown().expect("shutdown");
}

// SPEC-0013-R50
#[test]
fn an_ocr_update_downloads_nothing_else() {
    let replaced = Replaced::new("ocr-update-only");
    let mut manifest = replaced.manifest();
    manifest.push(replaced.computer.other_asset());
    manifest.push(replaced.computer.asset(
        "models/example/2",
        AssetClass::EmbeddingModel,
        &[(
            FileRole::ModelJson,
            "model.json",
            b"another embedding model",
        )],
    ));
    let engine = replaced.computer.start(manifest, &replaced.old);

    replaced.updated();

    let mut asked = replaced.computer.source.asked();
    asked.sort();
    assert_eq!(asked, new_files());
    assert_eq!(replaced.installed(), NEW);
    engine.shutdown().expect("shutdown");
}

// SPEC-0013-R50
#[test]
fn an_ocr_update_keeps_the_switches_of_the_user() {
    let replaced = Replaced::new("ocr-update-switches");
    let (at_source, let_go) = replaced.computer.source.hold(NEW.as_bytes());
    let engine = replaced.start();
    at_source.recv_timeout(LIMIT).expect("the download");
    assert_eq!(replaced.computer.scan_is_read_by(&engine, 0), OLD);
    engine.set_image_ocr(false).expect("images off");
    settle_class_changes(&engine);
    // They write marks of their own, which have nothing to do with the update.
    assert!(engine.wait_for_backfills_for_test(LIMIT));
    rest(&engine);
    let data = config(&replaced.computer.dir).data_dir;
    let before = every_row(&data).unwrap().tables;

    let_go.send(()).expect("the download waits");
    replaced.updated();
    rest(&engine);

    assert_eq!(replaced.installed(), NEW);
    assert!(engine.ocr_enabled());
    assert!(!engine.image_ocr());
    // No job is queued, and nothing else changes.
    assert_eq!(every_row(&data).unwrap().tables, before);
    engine.shutdown().expect("shutdown");
}

// SPEC-0013-R50
#[test]
fn a_new_ocr_model_that_does_not_load_leaves_the_old_pack_and_is_not_downloaded_again() {
    let replaced = Replaced::new("ocr-update-refused");
    replaced.computer.packs.set(NEW, Behaves::DoesNotLoad);
    let engine = replaced.start();
    replaced.updated();
    assert_eq!(replaced.installed(), OLD);
    assert!(!replaced.computer.pack_dir(&replaced.new).exists());
    assert_eq!(engine.ocr_update(), OcrUpdate::Waiting);
    engine.shutdown().expect("shutdown");

    replaced.computer.source.asked();
    let events = replaced.events();
    let engine = replaced.start();
    assert_eq!(engine.ocr_update(), OcrUpdate::Waiting);
    engine.set_ocr_enabled(false).expect("OCR off");
    engine.set_ocr_enabled(true).expect("OCR on");
    assert_eq!(replaced.events(), events);
    assert!(replaced.computer.source.asked().is_empty());

    // The button asks for it.
    replaced.computer.packs.set(NEW, Behaves::Reads);
    engine.update_ocr_pack().expect("the update");
    assert_eq!(replaced.installed(), NEW);
    assert_eq!(engine.ocr_update(), OcrUpdate::None);
    assert_eq!(replaced.computer.scan_is_read_by(&engine, 0), NEW);
    engine.shutdown().expect("shutdown");
}

// SPEC-0013-R50
#[test]
fn an_action_of_the_user_ends_the_download_of_the_ocr_update() {
    let replaced = Replaced::new("ocr-update-ended");
    let (at_source, _hangs) = replaced.computer.source.hold(NEW.as_bytes());
    let engine = replaced.start();
    at_source.recv_timeout(LIMIT).expect("the download");
    assert_eq!(engine.ocr_update(), OcrUpdate::Running);

    // The source still hangs.
    engine.repair_assets().expect("the repair is not refused");
    replaced.updated();

    assert_eq!(replaced.installed(), OLD);
    assert_eq!(engine.ocr_update(), OcrUpdate::Waiting);
    let events = replaced.events();
    assert!(!events.contains(&"provision_failed"), "{events:?}");
    engine.shutdown().expect("shutdown");

    let engine = replaced.start();
    replaced.updated();
    assert_eq!(replaced.installed(), NEW);
    engine.shutdown().expect("shutdown");
}

// SPEC-0013-R50
#[test]
fn the_first_run_during_the_download_of_the_ocr_update_is_not_busy() {
    let replaced = Replaced::new("ocr-update-first-run");
    let (at_source, _hangs) = replaced.computer.source.hold(NEW.as_bytes());
    let engine = replaced.start();
    at_source.recv_timeout(LIMIT).expect("the download");

    let outcome = engine.apply_first_run().expect("not refused as busy");

    assert!(outcome.installed.contains(&replaced.new.id));
    assert_eq!(replaced.installed(), NEW);
    replaced.updated();
    engine.shutdown().expect("shutdown");
}

// SPEC-0013-R50
#[test]
fn an_action_during_the_change_of_the_pack_waits_and_then_runs() {
    let replaced = Replaced::new("ocr-update-change");
    let (reached, proof_reached) = channel();
    let (go, held) = channel();
    *replaced.computer.packs.hold.lock().unwrap() = Some((reached, held));
    let engine = replaced.start();
    proof_reached.recv_timeout(LIMIT).expect("the proof");

    std::thread::scope(|scope| {
        let repair = scope.spawn(|| engine.repair_assets());
        assert!(wait_until(|| engine.installations_waiting_for_test() == 1));
        assert!(!repair.is_finished());
        go.send(()).expect("the proof waits");
        repair.join().expect("the repair ran").expect("not refused");
    });

    assert_eq!(replaced.installed(), NEW);
    replaced.updated();
    engine.shutdown().expect("shutdown");
}

// SPEC-0013-R50
#[test]
fn the_ocr_update_waits_for_another_installation() {
    let replaced = Replaced::new("ocr-update-waits");
    let other = replaced.computer.other_asset();
    replaced.computer.install(vec![other.clone()]);
    let mut manifest = replaced.manifest();
    manifest.push(other.clone());
    let engine = replaced.computer.open();
    engine.set_ocr_enabled(false).expect("OCR off");
    replaced.computer.attach(&engine, manifest, &replaced.old);
    let notice = replaced.computer.pack_dir(&other).join("NOTICE");
    std::fs::write(notice, b"damaged").expect("damage a file");
    let (at_source, let_go) = replaced.computer.source.hold(b"made up");
    replaced.computer.source.asked();

    std::thread::scope(|scope| {
        let repair = scope.spawn(|| engine.repair_assets());
        at_source.recv_timeout(LIMIT).expect("the repair downloads");
        engine.set_ocr_enabled(true).expect("OCR on");
        assert_eq!(engine.ocr_update(), OcrUpdate::Running);
        let_go.send(()).expect("the repair waits");
        repair.join().expect("the repair ran").expect("repair");
    });
    replaced.updated();

    // Beside a running installation it would have been refused.
    assert_eq!(replaced.installed(), NEW);
    assert_eq!(replaced.computer.source.asked()[0], Source::url(b"made up"));
    engine.shutdown().expect("shutdown");
}

// SPEC-0013-R50
#[test]
fn the_end_of_the_app_ends_the_download_of_the_ocr_update() {
    let replaced = Replaced::new("ocr-update-exit");
    let (at_source, _hangs) = replaced.computer.source.hold(NEW.as_bytes());
    let engine = replaced.start();
    at_source.recv_timeout(LIMIT).expect("the download");

    engine.shutdown().expect("shutdown while the source hangs");

    replaced.updated();
    assert_eq!(replaced.installed(), OLD);
}

/// A disk with no room for any download.
struct FullDisk;

impl FreeSpaceProbe for FullDisk {
    fn available_bytes(&self, _data_dir: &Path) -> Result<u64, ProvisionError> {
        Ok(0)
    }
}

// SPEC-0014-R157
#[test]
fn a_replaced_ocr_pack_shows_no_first_installation_card() {
    // With OCR off the pack stays replaced. The disk is full, as after an update
    // that failed for this: nothing is missing, so this is no error.
    let replaced = Replaced::new("ocr-card");
    let engine = replaced.computer.open();
    engine.set_ocr_enabled(false).expect("OCR off");
    let link = Arc::new(ProvisioningLink::new(replaced.computer.events.clone()));
    link.attach(Arc::new(
        replaced
            .computer
            .provisioner(replaced.manifest(), vec![replaced.old.clone()])
            .with_free_space_probe(Arc::new(FullDisk)),
    ));
    engine.attach_provisioning(link);

    let plan = engine.plan_first_run().expect("the plan");

    assert_eq!((plan.download_count, plan.download_bytes), (0, 0));
    assert!(plan.rows.iter().all(|row| row.installed), "{:?}", plan.rows);
    engine.shutdown().expect("shutdown");

    // Something else is missing: the click downloads the new pack too, and the
    // card counts both.
    let other = replaced.computer.other_asset();
    let mut manifest = replaced.manifest();
    manifest.push(other.clone());
    let engine = replaced.computer.open();
    engine.set_ocr_enabled(false).expect("OCR off");
    replaced.computer.attach(&engine, manifest, &replaced.old);

    let plan = engine.plan_first_run().expect("the plan");

    let missing: u64 = [&replaced.new, &other]
        .iter()
        .filter_map(|asset| asset.total_bytes())
        .sum();
    assert_eq!((plan.download_count, plan.download_bytes), (2, missing));
    replaced.computer.source.asked();
    let outcome = engine.apply_first_run().expect("the download");
    assert_eq!(outcome.bytes_downloaded, missing);
    assert_eq!(replaced.installed(), NEW);
    let complete = engine.plan_first_run().expect("the plan");
    assert_eq!(complete.download_count, 0);
    engine.shutdown().expect("shutdown");
}

// SPEC-0012-R72
#[test]
fn a_new_ocr_model_is_measured_once_when_the_old_one_was() {
    let replaced = Replaced::measurable("ocr-measure-once", true);
    let data = replaced.computer.data();
    record(&data, OLD, ORT_OF_A_TEST);
    let engine = replaced.start();
    replaced.updated();
    replaced.computer.measure.ran();

    let asked = replaced.computer.measure.asked();
    assert_eq!(asked, [(true, NEW.to_owned())]);
    assert!(!replaced.computer.marker().exists());
    assert_eq!(replaced.computer.scan_is_read_by(&engine, 0), NEW);
    // Nothing is left to do, at this start and at the next.
    engine.set_ocr_enabled(false).expect("OCR off");
    engine.set_ocr_enabled(true).expect("OCR on");
    assert!(!replaced.computer.marker().exists());
    engine.shutdown().expect("shutdown");
    let engine = replaced.start();
    assert!(replaced.computer.measure.asked().is_empty());
    engine.shutdown().expect("shutdown");
}

// SPEC-0012-R72
#[test]
fn a_new_ocr_model_is_not_measured_when_the_old_one_was_not() {
    // No record, and records that another runtime took (SPEC-0012-R63) or that
    // are of another model. With OCR off a test that is due stays written down.
    for (name, records) in [
        ("ocr-measure-never", &[][..]),
        (
            "ocr-measure-other",
            &[(OLD, "another runtime"), ("third", ORT_OF_A_TEST)][..],
        ),
    ] {
        let replaced = Replaced::measurable(name, true);
        for (revision, ort) in records {
            record(&replaced.computer.data(), revision, ort);
        }
        let engine = replaced.computer.open();
        engine.set_ocr_enabled(false).expect("OCR off");
        replaced.attach(&engine);
        engine.apply_first_run().expect("the download");

        assert_eq!(replaced.installed(), NEW);
        assert!(!replaced.computer.marker().exists(), "{name}");
        engine.shutdown().expect("shutdown");
    }
    // No graphics pack, and a record of the new model that is there already:
    // the test is not due any more.
    for (name, graphics, measured) in [
        ("ocr-measure-no-card", false, &[OLD][..]),
        ("ocr-measure-done", true, &[OLD, NEW][..]),
    ] {
        let replaced = Replaced::measurable(name, graphics);
        for revision in measured {
            record(&replaced.computer.data(), revision, ORT_OF_A_TEST);
        }
        let engine = replaced.start();
        replaced.updated();

        assert!(
            wait_until(|| !replaced.computer.marker().exists()),
            "{name}"
        );
        // It would follow the removal within a moment.
        assert!(!replaced.computer.measure.runs_within(QUIET), "{name}");
        engine.shutdown().expect("shutdown");
    }
}

// SPEC-0012-R72
#[test]
fn a_waiting_ocr_measurement_runs_when_ocr_is_turned_on_or_at_the_next_start() {
    let replaced = Replaced::measurable("ocr-measure-waits", true);
    let data = replaced.computer.data();
    record(&data, OLD, ORT_OF_A_TEST);
    let engine = replaced.computer.open();
    engine.set_ocr_enabled(false).expect("OCR off");
    replaced.attach(&engine);
    engine.apply_first_run().expect("the download");
    assert_eq!(replaced.installed(), NEW);
    let due = std::fs::read(replaced.computer.marker()).expect("the test is due");
    assert!(replaced.computer.measure.asked().is_empty());

    engine.set_ocr_enabled(true).expect("OCR on");
    replaced.computer.measure.ran();
    assert_eq!(replaced.computer.measure.asked(), [(true, NEW.to_owned())]);
    assert!(!replaced.computer.marker().exists());
    engine.shutdown().expect("shutdown");

    // As after an app that ended before the test began.
    std::fs::write(replaced.computer.marker(), due).unwrap();
    std::fs::remove_file(
        replaced
            .computer
            .marker()
            .with_file_name("measurements.json"),
    )
    .expect("the table");
    record(&data, OLD, ORT_OF_A_TEST);
    let engine = replaced.start();
    replaced.computer.measure.ran();
    assert_eq!(replaced.computer.measure.asked(), [(true, NEW.to_owned())]);
    assert!(!replaced.computer.marker().exists());
    engine.shutdown().expect("shutdown");
}

// SPEC-0012-R72
#[test]
fn a_failed_ocr_measurement_is_not_repeated() {
    let replaced = Replaced::measurable("ocr-measure-fails", true);
    record(&replaced.computer.data(), OLD, ORT_OF_A_TEST);
    replaced
        .computer
        .measure
        .fails
        .store(true, Ordering::SeqCst);
    let engine = replaced.start();
    replaced.updated();
    replaced.computer.measure.ran();

    assert_eq!(replaced.computer.measure.asked().len(), 1);
    assert!(!replaced.computer.marker().exists());
    assert_eq!(replaced.computer.scan_is_read_by(&engine, 0), NEW);
    engine.shutdown().expect("shutdown");
    let engine = replaced.start();
    assert!(!replaced.computer.marker().exists());
    assert!(replaced.computer.measure.asked().is_empty());
    engine.shutdown().expect("shutdown");
}

// SPEC-0012-R72
#[test]
fn a_broken_ocr_measurement_marker_counts_as_none() {
    let replaced = Replaced::measurable("ocr-measure-broken", true);
    replaced.computer.install(replaced.manifest());
    let marker = replaced.computer.marker();
    std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
    for broken in ["", "{", "{\"schema_version\":2}"] {
        std::fs::write(&marker, broken).unwrap();
        let engine = replaced.start();
        assert_eq!(std::fs::read_to_string(&marker).unwrap(), broken);
        assert!(replaced.computer.measure.asked().is_empty());
        engine.shutdown().expect("shutdown");
    }
}

/// Wait for idle lanes.
fn rest(engine: &Engine) {
    let control = engine.index_control();
    assert!(
        wait_until(|| {
            control
                .status()
                .lanes
                .iter()
                .all(|lane| lane.pending == 0 && lane.in_flight == 0)
        }),
        "lanes did not settle: {:?}",
        control.status()
    );
}
