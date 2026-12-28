//! A new OCR pack reads a page before the old one goes (SPEC-0013-R49, ADR-0131):
//! the whole engine over a real provisioner, with a made-up source of the
//! downloads and made-up OCR packs.

// The manifest of a test is named to the provisioner, which only a debug build
// allows.
#![cfg(debug_assertions)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::ocr::{CountingEmbedder, NoPressure};
use common::{NoopEvents, TestDir, config, settle_class_changes, tiff_of, wait_until};
use seeky_core::{
    ASSET_MANIFEST_SCHEMA_VERSION, AssetClass, AssetEntry, AssetFile, AssetId, AssetLicense,
    AssetManifest, CancelToken, CpuIsaLevel, FileRole, GovernorMode, ImageInput, InferError,
    LicenseStatus, OcrCapabilityIdentity, OcrEngine, OcrLine, OcrPageText, PlatformArch,
    PlatformOs, PlatformReq, SearchRequest,
};
use seeky_engine::indexing::{
    DocumentRasterizers, FakeClock, OcrLane, OcrPassHooks, OcrRunConfig, ReconcileScope,
};
use seeky_engine::{Engine, OpenOcrPack, ProvisioningLink, StandIns};
use seeky_provision::{
    GetRequest, GetResponse, HttpTransport, InstalledAssets, OcrPackProof, Proof, ProvisionConfig,
    ProvisionOutcome, Provisioner, SystemClock, TargetProfile, TransportError,
};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const BASE: &str = "https://assets.example.invalid/stable";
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
struct Source(Mutex<HashMap<String, Vec<u8>>>);

impl HttpTransport for Source {
    fn get(&self, url: &str, _request: GetRequest) -> Result<GetResponse, TransportError> {
        let body = self.0.lock().unwrap().get(url).cloned();
        Ok(match body {
            Some(body) => GetResponse::from_bytes(200, body),
            None => GetResponse::from_bytes(404, Vec::new()),
        })
    }
}

struct AlwaysWorks;

impl OcrPackProof for AlwaysWorks {
    fn check(&self, _new: &Path, _installed: &Path) -> Proof {
        Proof::Works
    }
}

/// A computer with its data folder, the source, and the OCR packs.
struct Computer {
    dir: TestDir,
    source: Arc<Source>,
    packs: Arc<Packs>,
}

impl Computer {
    fn new(name: &str) -> Self {
        Self {
            dir: TestDir::new(name).expect("test folder"),
            source: Arc::new(Source::default()),
            packs: Arc::new(Packs::default()),
        }
    }

    /// An asset whose files the source serves.
    fn asset(&self, id: &str, class: AssetClass, files: &[(FileRole, &str, &[u8])]) -> AssetEntry {
        let files = files
            .iter()
            .map(|(role, name, bytes)| {
                let sha256: [u8; 32] = Sha256::digest(bytes).into();
                let url = format!("{BASE}/{}", seeky_core::sha256_hex(&sha256));
                self.source.0.lock().unwrap().insert(url, bytes.to_vec());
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
        let lane = Arc::new(OcrLane::production(
            OcrRunConfig::default(),
            Arc::new(DocumentRasterizers::new(None)),
            Arc::new(FakeClock::new(1_000)),
            Arc::new(NoPressure(AtomicBool::new(false))),
            Arc::new(|| GovernorMode::Default),
            OcrPassHooks::default(),
        ));
        let engine = Engine::open_with_stand_ins_for_test(
            config(&self.dir),
            Arc::new(NoopEvents),
            StandIns {
                embedder: Some(Arc::new(CountingEmbedder::new())),
                ocr: Some(lane),
                ocr_packs: Some(self.packs.opener()),
                ..StandIns::default()
            },
        )
        .expect("open the engine");
        engine.set_ocr_enabled(true).expect("OCR on");
        engine.set_image_ocr(true).expect("images on");
        settle_class_changes(&engine);
        std::fs::create_dir_all(self.corpus()).unwrap();
        let root = engine.add_root(&self.corpus()).expect("add the folder");
        engine
            .set_root_watching(&root.id, false)
            .expect("no watcher");
        let link = Arc::new(ProvisioningLink::new(Arc::new(())));
        link.attach(Arc::new(self.provisioner(assets, vec![old.clone()])));
        engine.attach_provisioning(link);
        engine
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
