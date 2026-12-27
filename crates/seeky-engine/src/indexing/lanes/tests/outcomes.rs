//! How a job ends when the lane puts nothing into the index (SPEC-0007-R10,
//! R36).

use super::*;
use crate::indexing::fake_volume::Volume;
use crate::indexing::{
    NoMemoryPressure, OcrLane, OcrPassHooks, OcrRasterizers, OcrRunConfig, SystemClock,
};
use seeky_core::{
    DocumentFormat, ExtractInput, ExtractedDocument, ImageInput, NewJob, OcrCapabilityIdentity,
    OcrEngine, OcrPageText, ParseStage,
};
use seeky_extract::{PageImage, PageRasterizer, RasterError, RasterRequest};
use std::io::ErrorKind;

/// A reader that ends every file like this.
struct Ends(ExtractError);

impl ExtractionService for Ends {
    fn recipe_versions(
        &self,
        _format: DocumentFormat,
        _extension: &str,
    ) -> Option<seeky_core::RecipeVersions> {
        Some(seeky_core::RecipeVersions::same(1))
    }

    fn extract(
        &self,
        _input: &ExtractInput<'_>,
        _limits: &ExtractLimits,
        _cancel: &CancelToken,
    ) -> Result<ExtractedDocument, ExtractError> {
        Err(self.0)
    }
}

/// One error of each kind that a reader has.
fn every_error_of_a_reader() -> Vec<ExtractError> {
    let format = DocumentFormat::PlainText;
    let stage = ParseStage::Open;
    let errors = vec![
        ExtractError::Unsupported { format },
        ExtractError::Malformed { format, stage },
        ExtractError::Encrypted { format },
        ExtractError::TooLarge { limit_bytes: 1 },
        ExtractError::TooManyChars {
            limit_chars: 1,
            observed_chars: 2,
        },
        ExtractError::Binary,
        ExtractError::Empty,
        ExtractError::ImageOnly,
        ExtractError::Timeout { stage },
        ExtractError::MemoryLimit { limit_bytes: 1 },
        ExtractError::PanicContained,
        ExtractError::Cancelled,
        ExtractError::OcrUnavailable,
        ExtractError::WorkerExited { code: 1 },
        ExtractError::Io {
            kind: ErrorKind::Other,
        },
        ExtractError::Io {
            kind: ErrorKind::PermissionDenied,
        },
    ];
    for error in &errors {
        // A new kind does not compile before it is in the list above.
        match error {
            ExtractError::Unsupported { .. }
            | ExtractError::Malformed { .. }
            | ExtractError::Encrypted { .. }
            | ExtractError::TooLarge { .. }
            | ExtractError::TooManyChars { .. }
            | ExtractError::Binary
            | ExtractError::Empty
            | ExtractError::ImageOnly
            | ExtractError::Timeout { .. }
            | ExtractError::MemoryLimit { .. }
            | ExtractError::PanicContained
            | ExtractError::Cancelled
            | ExtractError::OcrUnavailable
            | ExtractError::WorkerExited { .. }
            | ExtractError::Io { .. } => {}
        }
    }
    errors
}

/// The text of the file in the index, if it is there.
fn indexed_text(store: &Store, job: &IndexJob) -> Option<String> {
    let snapshot = store.read().unwrap();
    let file = snapshot
        .file_id_by_rel_path(&job.root_id, job.rel_path.as_str())
        .unwrap()?;
    let passages = snapshot.passages_for_file(file).unwrap();
    Some(passages.into_iter().map(|passage| passage.text).collect())
}

/// Queue the job again, as a change of the file does.
fn queue_again(store: &Store, job: &IndexJob) {
    let command = WriteCommand::EnqueueJobs(vec![NewJob {
        root_id: job.root_id.clone(),
        rel_path: job.rel_path.clone(),
        lane: job.lane,
        generation: job.generation,
        trigger: job.trigger,
        priority: job.priority,
        enqueued_at_ms: job.enqueued_at_ms,
    }]);
    store.writer().submit(command).unwrap().wait().unwrap();
}

fn ends(reason: JobErrorKind) -> JobOutcome {
    if reason.is_transient() {
        JobOutcome::Failed {
            reason,
            attempts: 0,
        }
    } else {
        JobOutcome::Skipped { reason }
    }
}

// SPEC-0007-R10, R36: whatever a reader says about a file, what can pass comes back
// as a failure, which the scheduler tries again, and the rest is a property of the
// file. Neither takes away what the index has of it.
#[test]
fn what_can_pass_is_tried_again_and_the_rest_is_not() {
    for error in every_error_of_a_reader() {
        with_fast_lane_file(|store, control, job, path| {
            let expected = ends(crate::extraction::job_error_kind(error));
            let run = |extraction| {
                fast_lane_for_test(store.clone(), control.clone(), extraction)
                    .fast(&job)
                    .outcome
            };
            assert_eq!(
                run(Arc::new(Ends(error))),
                expected,
                "{error:?}, a new file"
            );

            run(Arc::new(seeky_extract::InProcessExtraction::new()));
            let text = indexed_text(&store, &job);
            assert!(text.as_ref().is_some_and(|text| text.contains("Atlas")));
            std::fs::write(&path, "A newer version of the document.").unwrap();
            queue_again(&store, &job);
            assert_eq!(
                run(Arc::new(Ends(error))),
                expected,
                "{error:?}, a new version"
            );
            // A file without text has no text in the index either.
            let empty = matches!(
                error,
                ExtractError::Empty | ExtractError::ImageOnly | ExtractError::OcrUnavailable
            );
            let kept = if empty { Some(String::new()) } else { text };
            assert_eq!(indexed_text(&store, &job), kept, "{error:?}");
        });
    }
}

// SPEC-0007-R36, R42: a file that leaves while the lane reads it is gone, and stays
// out of the index.
#[test]
fn a_file_that_leaves_while_the_lane_reads_it_is_gone() {
    struct LeavesMeanwhile(Store, IndexJob);
    impl ExtractionService for LeavesMeanwhile {
        fn recipe_versions(
            &self,
            _format: DocumentFormat,
            _extension: &str,
        ) -> Option<seeky_core::RecipeVersions> {
            None
        }

        fn extract(
            &self,
            input: &ExtractInput<'_>,
            limits: &ExtractLimits,
            cancel: &CancelToken,
        ) -> Result<ExtractedDocument, ExtractError> {
            let removal = WriteCommand::RemovePath {
                root_id: self.1.root_id.clone(),
                rel_path: self.1.rel_path.as_str().into(),
            };
            self.0.writer().submit(removal).unwrap().wait().unwrap();
            seeky_extract::InProcessExtraction::new().extract(input, limits, cancel)
        }
    }

    with_fast_lane_file(|store, control, job, _| {
        let reader = Arc::new(LeavesMeanwhile(store.clone(), job.clone()));
        let lane = fast_lane_for_test(store.clone(), control, reader);
        assert_eq!(lane.fast(&job).outcome, ends(JobErrorKind::Vanished));
        assert_eq!(indexed_text(&store, &job), None);
    });
}

// SPEC-0007-R36: a file that is broken, gone, held, or closed to us ends its job with
// its own reason, and so does a database that cannot be read. Nothing panics.
#[test]
fn unreadable_and_vanished_files_yield_typed_outcomes() {
    type Change = fn(&Store, &mut IndexJob, &Path) -> Option<std::fs::File>;
    #[allow(unused_mut)]
    let mut cases: Vec<(&str, &str, Change, JobErrorKind)> = vec![
        (
            "broken.docx",
            "no container",
            |_, _, _| None,
            JobErrorKind::Corrupt,
        ),
        (
            "binary.txt",
            "\0\u{1}\u{2}\0\u{3}\0\0\u{4}",
            |_, _, _| None,
            JobErrorKind::Binary,
        ),
        (
            "gone.txt",
            "text",
            |_, _, path| {
                std::fs::remove_file(path).unwrap();
                None
            },
            JobErrorKind::Vanished,
        ),
        (
            "folder.txt",
            "text",
            |_, _, path| {
                std::fs::remove_file(path).unwrap();
                std::fs::create_dir(path).unwrap();
                None
            },
            JobErrorKind::Vanished,
        ),
        (
            "removed.txt",
            "text",
            |store, job, _| {
                let removal = WriteCommand::RemoveRoot {
                    id: job.root_id.clone(),
                };
                store.writer().submit(removal).unwrap().wait().unwrap();
                None
            },
            JobErrorKind::Vanished,
        ),
        (
            "unknown.txt",
            "text",
            |_, job, _| {
                // The system says nothing about a file with a name of this length.
                job.rel_path = seeky_core::RelPath(format!("{}.txt", "a".repeat(300)));
                None
            },
            JobErrorKind::Io,
        ),
        (
            "database.txt",
            "text",
            |store, _, path| {
                store.clone().shutdown().unwrap();
                let database = path.with_file_name("data").join("seeky.db");
                std::fs::write(database, "no database").unwrap();
                None
            },
            JobErrorKind::Store,
        ),
    ];
    // Only Windows lets a program keep the others out of a file.
    #[cfg(windows)]
    cases.push((
        "held.txt",
        "text",
        |_, _, path| {
            use std::os::windows::fs::OpenOptionsExt;
            let mut alone = std::fs::OpenOptions::new();
            Some(alone.read(true).share_mode(0).open(path).unwrap())
        },
        JobErrorKind::Io,
    ));
    #[cfg(unix)]
    cases.push((
        "closed.txt",
        "text",
        |_, _, path| {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0)).unwrap();
            None
        },
        JobErrorKind::PermissionDenied,
    ));
    for (name, content, change, reason) in cases {
        with_fast_lane_job(name, content, |store, control, mut job, path| {
            let held = change(&store, &mut job, &path);
            if reason == JobErrorKind::PermissionDenied && std::fs::File::open(&path).is_ok() {
                // A superuser reads every file.
                return;
            }
            let real = Arc::new(seeky_extract::InProcessExtraction::new());
            let outcome = fast_lane_for_test(store, control, real).fast(&job).outcome;
            assert_eq!(outcome, ends(reason), "{name}");
            drop(held);
        });
    }
}

/// A scan of four pages on a disk that can go away.
struct Disk(Mutex<DiskState>);

struct DiskState {
    /// From this page on nothing can be read, for this reason. Page `0` is the
    /// opening of the file.
    gone_from: Option<(u32, ErrorKind)>,
    rendered: Vec<u32>,
}

impl Disk {
    const PAGES: u32 = 4;

    fn goes_at(&self, page: u32, kind: ErrorKind) {
        self.0.lock().unwrap().gone_from = Some((page, kind));
    }

    fn comes_back(&self) {
        self.0.lock().unwrap().gone_from = None;
    }

    fn read(&self, page: u32) -> Result<(), RasterError> {
        match self.0.lock().unwrap().gone_from {
            Some((gone, kind)) if page >= gone => Err(RasterError::Unreadable(kind)),
            _ => Ok(()),
        }
    }
}

impl OcrRasterizers for Arc<Disk> {
    fn rasterizer(&self, _path: &Path) -> Result<(Arc<dyn PageRasterizer>, u32), RasterError> {
        self.read(0)?;
        Ok((Arc::clone(self) as Arc<dyn PageRasterizer>, Disk::PAGES))
    }
}

impl PageRasterizer for Disk {
    fn page_count(&self) -> Result<u32, RasterError> {
        Ok(Self::PAGES)
    }

    fn render(&self, page: u32, request: &RasterRequest<'_>) -> Result<PageImage, RasterError> {
        self.read(page)?;
        self.0.lock().unwrap().rendered.push(page);
        let pixel = vec![u8::try_from(page).unwrap(); 3];
        PageImage::new(
            page,
            1,
            1,
            pixel,
            request.dpi,
            request.preprocessing_version,
        )
    }
}

/// An OCR engine that finds the same words on every page.
struct Words(OcrCapabilityIdentity);

impl OcrEngine for Words {
    fn identity(&self) -> &OcrCapabilityIdentity {
        &self.0
    }

    fn recognize_page_detailed(
        &self,
        _image: ImageInput<'_>,
        _cancel: &CancelToken,
    ) -> Result<OcrPageText, InferError> {
        Ok(OcrPageText {
            text: "the words of one page".into(),
            lines: Vec::new(),
            mean_confidence: Some(0.95),
            stage_timings: None,
        })
    }
}

/// Run `test` with a scan that waits for its OCR, and the lane that does it.
fn with_a_scan(test: impl FnOnce(&Store, &Disk, &FileLaneExecutor, &IndexJob, &Path)) {
    with_a_scan_on(&Volume::new(), test);
}

/// The same with an index on this volume.
fn with_a_scan_on(
    volume: &Volume,
    test: impl FnOnce(&Store, &Disk, &FileLaneExecutor, &IndexJob, &Path),
) {
    let (dir, store, root) = recipe_store_on("scan", volume);
    let path = dir.join("corpus").join("scan.pdf");
    std::fs::write(&path, "pages").unwrap();
    let write = |command| store.writer().submit(command).unwrap().wait().unwrap();
    // The fast lane finds no text in it.
    let fast = recipe_job(&store, &root, "scan.pdf");
    let no_text = Arc::new(Ends(ExtractError::ImageOnly));
    let outcome = recipe_executor(&store, no_text).fast(&fast).outcome;
    write(WriteCommand::FinishJob {
        id: fast.id,
        outcome,
    });
    let model = RecordingEmbedder::new();
    let generation = store
        .ensure_text_generation(recipe_of(&model.descriptor))
        .unwrap();
    write(WriteCommand::EnqueueJobs(vec![NewJob {
        root_id: root.clone(),
        rel_path: fast.rel_path.clone(),
        lane: Lane::Semantic,
        generation,
        trigger: JobTrigger::Watcher,
        priority: seeky_core::BAND_WATCHER,
        enqueued_at_ms: 0,
    }]));
    let job = store
        .read()
        .unwrap()
        .job_row(&root, "scan.pdf", Lane::Semantic, generation)
        .unwrap()
        .unwrap();

    let disk = Arc::new(Disk(Mutex::new(DiskState {
        gone_from: None,
        rendered: Vec::new(),
    })));
    let ocr = OcrLane::production(
        OcrRunConfig::default(),
        Arc::new(Arc::clone(&disk)),
        Arc::new(SystemClock),
        Arc::new(NoMemoryPressure),
        Arc::new(|| seeky_core::GovernorMode::Default),
        OcrPassHooks::default(),
    );
    ocr.install(Arc::new(Words(OcrCapabilityIdentity::Asset {
        asset_id: "words".into(),
        revision: "r1".into(),
    })));
    let model: Arc<dyn TextEmbedder> = Arc::new(model);
    let executor = FileLaneExecutor {
        lexical_only: false,
        embedder: Arc::new(move || Some(Arc::clone(&model))),
        ocr: Some(Arc::new(ocr)),
        ..recipe_executor(&store, Arc::new(seeky_extract::InProcessExtraction::new()))
    };
    test(&store, &disk, &executor, &job, &path);
    drop(executor);
    let _ = store.shutdown();
    std::fs::remove_dir_all(dir).unwrap();
}

// SPEC-0007-R10, SPEC-0009 §5.6: a disk that goes away says nothing about the pages of
// a scan. The pages before keep their text, and the next try goes on from there.
#[test]
fn a_scan_waits_for_its_file() {
    with_a_scan(|store, disk, executor, job, _| {
        let pages = || {
            let snapshot = store.read().unwrap();
            let file = snapshot.file_id_by_rel_path(&job.root_id, "scan.pdf");
            let (_, pages) = snapshot.ocr_provenance(file.unwrap().unwrap()).unwrap();
            pages.into_iter().map(|row| row.page).collect::<Vec<_>>()
        };
        let waits = ends(JobErrorKind::Io);
        for page in [0, 1] {
            disk.goes_at(page, ErrorKind::NotConnected);
            assert_eq!(executor.semantic(job).outcome, waits, "page {page}");
            assert!(pages().is_empty(), "page {page}: {:?}", pages());
        }

        disk.goes_at(3, ErrorKind::NotConnected);
        assert!(executor.semantic(job).partial, "two pages were read");
        assert_eq!(pages(), [1, 2]);
        assert_eq!(executor.semantic(job).outcome, waits, "page 3");
        assert_eq!(pages(), [1, 2]);

        disk.comes_back();
        let outcome = executor.semantic(job).outcome;
        assert!(matches!(outcome, JobOutcome::Done { .. }), "{outcome:?}");
        assert_eq!(pages(), [1, 2, 3, 4]);
        assert_eq!(disk.0.lock().unwrap().rendered, [1, 2, 3, 4]);
    });
}

// SPEC-0007-R33: the disk has no room for what a lane wants to keep. The job has not
// failed: a small write may still fit, such as the one that counts its tries.
#[test]
fn a_job_that_finds_no_room_has_not_failed() {
    let volume = Volume::new();
    with_a_scan_on(&volume, |_, _, executor, scan, _| {
        volume.refuse_after(0);
        assert!(executor.semantic(scan).interrupted, "a page of a scan");
    });

    let volume = Volume::new();
    let (dir, store, root) = recipe_store_on("no-room", &volume);
    std::fs::write(dir.join("corpus").join("new.txt"), "a new note").unwrap();
    let job = recipe_job(&store, &root, "new.txt");
    let reader = Arc::new(seeky_extract::InProcessExtraction::new());
    let executor = recipe_executor(&store, reader);
    volume.refuse_after(0);
    // The disk is full, and then the store takes nothing more.
    for _ in 0..2 {
        assert!(executor.fast(&job).interrupted, "the words of a file");
    }
    drop(executor);
    let _ = store.shutdown();
    std::fs::remove_dir_all(dir).unwrap();
}

// SPEC-0007-R36: the other ends of the OCR of a scan.
#[test]
fn a_scan_that_gets_no_text_says_why() {
    type Change = fn(&Store, &Disk, &Path);
    let cases: [(&str, Change, JobErrorKind); 5] = [
        (
            "gone",
            |_, _, path| std::fs::remove_file(path).unwrap(),
            JobErrorKind::Vanished,
        ),
        (
            "a folder has its name",
            |_, _, path| {
                std::fs::remove_file(path).unwrap();
                std::fs::create_dir(path).unwrap();
            },
            JobErrorKind::Vanished,
        ),
        (
            "closed to us",
            |_, disk, _| disk.goes_at(0, ErrorKind::PermissionDenied),
            JobErrorKind::PermissionDenied,
        ),
        (
            "the index takes no text",
            |store, _, _| store.clone().shutdown().unwrap(),
            JobErrorKind::Store,
        ),
        (
            "the index cannot be read",
            |store, _, path| {
                store.clone().shutdown().unwrap();
                let database = path.with_file_name("../data/seeky.db");
                std::fs::write(database, "no database").unwrap();
            },
            JobErrorKind::Store,
        ),
    ];
    for (what, change, reason) in cases {
        with_a_scan(|store, disk, executor, job, path| {
            change(store, disk, path);
            assert_eq!(executor.semantic(job).outcome, ends(reason), "{what}");
        });
    }
}
