//! Fuzz-target and seed-corpus inspection, and the bounded smoke that stands in
//! for `cargo fuzz run` inside `cargo test` (SPEC-0008-R12).
//!
//! The real targets live in `crates/seeky-extract/fuzz/`, a separate Cargo
//! workspace so the workspace build never compiles libFuzzer (the tooling rule
//! of plan §9: fuzzing is CI-only). This test reads the committed layout, so a
//! format family without a target, a target without a corpus, or a format with
//! no target fails a hardware-free test instead of waiting for CI.
//!
//! The corpus layout is documented in `fuzz/corpus/README.md`: a seed's first
//! byte is the index into the target's `FORMATS` table and the rest is the
//! payload, which is how one target covers a whole parser family.

#![allow(clippy::unwrap_used)]

use seeky_core::{
    CancelToken, DocumentFormat, ExtractError, ExtractInput, ExtractLimits, ExtractionService,
    SUPPORTED_EXTENSIONS,
};
use seeky_extract::InProcessExtraction;
use std::path::PathBuf;
/// The root of the fuzz workspace inside this crate.
fn fuzz_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fuzz")
}

/// One fuzz target's declared family.
struct Target {
    /// Target name; also its corpus directory and its `[[bin]]` name.
    name: String,
    /// Formats the target drives, in selector order.
    formats: Vec<String>,
}

fn targets() -> Vec<Target> {
    let directory = fuzz_root().join("fuzz_targets");
    let mut targets = Vec::new();
    let mut entries: Vec<PathBuf> = std::fs::read_dir(&directory)
        .expect("fuzz_targets directory")
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "rs"))
        .collect();
    entries.sort();
    for source in entries {
        let text = std::fs::read_to_string(&source).expect("read target");
        let formats = declared_formats(&text).unwrap_or_else(|| {
            panic!(
                "{} declares no `// formats:` line (SPEC-0008-R12)",
                source.display()
            )
        });
        targets.push(Target {
            name: source
                .file_stem()
                .map(|stem| stem.to_string_lossy().to_string())
                .unwrap_or_default(),
            formats,
        });
    }
    targets
}

/// The `// formats: A, B` contract of every target.
fn declared_formats(source: &str) -> Option<Vec<String>> {
    source
        .lines()
        .find_map(|line| line.trim().strip_prefix("// formats:"))
        .map(|list| {
            list.split(',')
                .map(|name| name.trim().to_string())
                .filter(|name| !name.is_empty())
                .collect()
        })
}

fn corpus_directory(name: &str) -> PathBuf {
    fuzz_root().join("corpus").join(name)
}

fn seeds(name: &str) -> Vec<PathBuf> {
    let mut seeds: Vec<PathBuf> = std::fs::read_dir(corpus_directory(name))
        .unwrap_or_else(|_| panic!("no corpus directory for target {name}"))
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && path.extension().is_some_and(|ext| ext == "bin"))
        .collect();
    seeds.sort();
    seeds
}

fn format_from_name(name: &str) -> DocumentFormat {
    seeky_core::supported_formats()
        .into_iter()
        .find(|format| format!("{format:?}") == name)
        .unwrap_or_else(|| panic!("{name} is not an Appendix A format"))
}

/// The extension Appendix A gives a format, so the detector routes on content
/// and extension the way production does.
fn extension_of(format: DocumentFormat) -> &'static str {
    SUPPORTED_EXTENSIONS
        .iter()
        .find(|entry| entry.format == format)
        .map(|entry| entry.extension)
        .unwrap_or("txt")
}

/// Split a seed the way the targets do: first byte selects, rest is payload.
fn split<'a>(seed: &'a [u8], formats: &[DocumentFormat]) -> Option<(DocumentFormat, &'a [u8])> {
    let (selector, payload) = seed.split_first()?;
    let index = usize::from(*selector) % formats.len();
    formats.get(index).map(|format| (*format, payload))
}

struct Scratch {
    directory: PathBuf,
}

impl Scratch {
    fn new(name: &str) -> Self {
        let directory =
            std::env::temp_dir().join(format!("seeky-fuzz-smoke-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("temp dir");
        Self { directory }
    }

    fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.directory.join(name);
        std::fs::write(&path, bytes).expect("write seed");
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

/// SPEC-0009-R17: the image decoder is fuzzed, and it is not a format family.
const IMAGE_DECODER_TARGET: &str = "ocr_image_decode_never_panics";

// SPEC-0008-R12: one target per format family, and every Appendix A format is
// driven by exactly one of them. SPEC-0009-R17 adds the image decoder beside
// that set; it declares no formats, so it cannot take a family's place.
#[test]
fn fuzz_targets_cover_every_format_family() {
    let targets = targets();
    assert!(
        targets.len() >= 9,
        "expected one target per parser family, found {}",
        targets.len()
    );
    let image_decoder = targets
        .iter()
        .find(|target| target.name == IMAGE_DECODER_TARGET)
        .expect("SPEC-0009-R17: ocr_image_decode_never_panics is missing");
    assert!(
        image_decoder.formats.is_empty(),
        "the image decoder is not a SPEC-0008 format family: {:?}",
        image_decoder.formats
    );

    let mut seen: Vec<String> = Vec::new();
    for target in &targets {
        if target.name == IMAGE_DECODER_TARGET {
            // ADR-0078: `DocumentFormat::Image` is fuzzed via raw image bytes
            // by `ocr_image_decode_never_panics`.
            seen.push("Image".to_string());
            continue;
        }
        for format in &target.formats {
            assert!(
                !seen.contains(format),
                "{format} is driven by more than one target"
            );
            seen.push(format.clone());
        }
    }

    let mut expected: Vec<String> = seeky_core::supported_formats()
        .into_iter()
        .map(|format| format!("{format:?}"))
        .collect();
    expected.sort();
    seen.sort();
    assert_eq!(
        seen, expected,
        "the fuzz targets and Appendix A disagree; each format family needs one \
         target and every format needs one target"
    );
}

// SPEC-0008-R12: the manifest declares one binary per target, so `cargo fuzz
// run <name>` resolves and CI needs no hand-maintained list.
#[test]
fn every_target_has_a_binary_and_a_seed_corpus() {
    let manifest = std::fs::read_to_string(fuzz_root().join("Cargo.toml")).expect("fuzz manifest");
    assert!(
        manifest.contains("cargo-fuzz = true"),
        "the fuzz crate must declare itself to cargo-fuzz"
    );
    assert!(
        manifest.contains("libfuzzer-sys"),
        "the fuzz crate must depend on libfuzzer-sys"
    );
    for target in targets() {
        assert!(
            manifest.contains(&format!("name = \"{}\"", target.name)),
            "{} has no [[bin]] entry",
            target.name
        );
        assert!(
            manifest.contains(&format!("fuzz_targets/{}.rs", target.name)),
            "{} has no [[bin]] path",
            target.name
        );
        assert!(
            !seeds(&target.name).is_empty(),
            "{} has no committed seed corpus",
            target.name
        );
    }
}

// SPEC-0008-R12: the committed corpus carries malformed and truncated variants,
// so a fresh CI run starts from the parser's failure modes, not only from valid
// documents.
#[test]
fn corpus_has_malformed_and_truncated_variants() {
    for target in targets() {
        let seeds = seeds(&target.name);
        let names: Vec<String> = seeds
            .iter()
            .map(|seed| {
                seed.file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_default()
            })
            .collect();
        for variant in ["malformed", "truncated"] {
            assert!(
                names.iter().any(|name| name.starts_with(variant)),
                "{} has no {variant} seed: {names:?}",
                target.name
            );
        }
    }
}

// SPEC-0008-R12: no committed seed panics, hangs, or returns an untyped result.
// This is the hardware-free stand-in for a bounded `cargo fuzz run`; the real
// run and its CPU-hour budget are the report's.
#[test]
fn committed_seeds_produce_typed_outcomes() {
    let scratch = Scratch::new("seeds");
    let service = InProcessExtraction::new();
    let mut extracted = 0usize;
    let mut rejected = 0usize;
    for target in targets() {
        let formats: Vec<DocumentFormat> = target
            .formats
            .iter()
            .map(|name| format_from_name(name))
            .collect();
        if target.name == IMAGE_DECODER_TARGET {
            check_image_decoder_seeds(&target.name);
            continue;
        }
        for seed in seeds(&target.name) {
            let bytes = std::fs::read(&seed).expect("read seed");
            let Some((format, payload)) = split(&bytes, &formats) else {
                continue;
            };
            let name = seed
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default();
            let path = scratch.write(
                &format!("{}-{}-{name}", target.name, extension_of(format)),
                payload,
            );
            let input = ExtractInput {
                path: &path,
                format,
                class: seeky_core::classify_extension(extension_of(format))
                    .map(|(_, class)| class)
                    .unwrap_or(seeky_core::FileClass::Document),
            };
            match service.extract(
                &input,
                &ExtractLimits::for_format(format),
                &CancelToken::new(),
            ) {
                Ok(document) => {
                    let total = document.char_len();
                    let mut previous = 0u32;
                    for block in &document.blocks {
                        assert!(block.span.is_within(total), "{name}: span out of bounds");
                        assert!(block.span.start >= previous, "{name}: spans overlap");
                        previous = block.span.end;
                    }
                    extracted += 1;
                }
                Err(error) => {
                    // SPEC-0008-R4/R12: a panic is never an acceptable outcome,
                    // contained or not. The bounded run of 2026-11-29 found one
                    // in the RTF parser (`malformed-utf8-control.bin`); the
                    // parser now returns a typed outcome for it, and this guard
                    // fails the moment any seed panics again.
                    assert_ne!(
                        error,
                        ExtractError::PanicContained,
                        "{name}: the parser panicked (SPEC-0008-R4)"
                    );
                    // Every rejection is one of the typed variants of §4.2 and
                    // carries no text (R9).
                    assert!(
                        matches!(
                            error,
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
                                | ExtractError::Io { .. }
                        ),
                        "{name}: untyped outcome {error:?}"
                    );
                    assert!(
                        !format!("{error:?}").contains(&name),
                        "{name}: the error names the input"
                    );
                    rejected += 1;
                }
            }
        }
    }
    assert!(
        extracted > 0,
        "no seed extracted at all: {rejected} rejected"
    );
    assert!(rejected > 0, "no seed was rejected: {extracted} extracted");
}

// SPEC-0008-R12: a valid seed of a text-like family really extracts, so the
// corpus is not only byte soup.
#[test]
fn valid_text_seeds_extract() {
    let scratch = Scratch::new("valid");
    let service = InProcessExtraction::new();
    let text_like = ["text", "markdown", "html", "rtf", "mail"];
    for target in targets() {
        if !text_like.contains(&target.name.as_str()) {
            continue;
        }
        let formats: Vec<DocumentFormat> = target
            .formats
            .iter()
            .map(|name| format_from_name(name))
            .collect();
        let valid: Vec<PathBuf> = seeds(&target.name)
            .into_iter()
            .filter(|seed| {
                seed.file_name()
                    .map(|name| name.to_string_lossy().starts_with("valid"))
                    .unwrap_or(false)
            })
            .collect();
        assert!(!valid.is_empty(), "{} has no valid seed", target.name);
        for seed in valid {
            let bytes = std::fs::read(&seed).expect("read seed");
            let Some((format, payload)) = split(&bytes, &formats) else {
                continue;
            };
            let path = scratch.write(
                &format!(
                    "{}-{}.{}",
                    target.name,
                    seed.file_stem().unwrap_or_default().to_string_lossy(),
                    extension_of(format)
                ),
                payload,
            );
            let input = ExtractInput {
                path: &path,
                format,
                class: seeky_core::FileClass::Document,
            };
            let document = service
                .extract(
                    &input,
                    &ExtractLimits::for_format(format),
                    &CancelToken::new(),
                )
                .unwrap_or_else(|error| {
                    panic!(
                        "{}: valid seed {} produced {error:?}",
                        target.name,
                        seed.display()
                    )
                });
            assert!(
                !document.text.trim().is_empty(),
                "{}: valid seed produced no text",
                target.name
            );
        }
    }
}

/// SPEC-0009-R17: image-decoder seeds are raw bytes and produce a typed result.
fn check_image_decoder_seeds(name: &str) {
    use seeky_extract::{ImageDecodeCaps, ImageDecodeError, decode_image_file};
    let caps = ImageDecodeCaps::provisional();
    let mut decoded = 0usize;
    let mut rejected = 0usize;
    for seed in seeds(name) {
        let bytes = std::fs::read(&seed).expect("read seed");
        let label = seed
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            decode_image_file(&bytes, &caps)
        }));
        let outcome = outcome.unwrap_or_else(|_| panic!("{label}: the image decoder panicked"));
        match outcome {
            Ok(document) => {
                assert_eq!(document.page, 1, "{label}");
                assert_eq!(document.page_count, 1, "{label}");
                assert!(document.width > 0 && document.height > 0, "{label}");
                let pixels = u64::from(document.width).saturating_mul(u64::from(document.height));
                assert!(pixels <= u64::from(caps.max_pixels), "{label}");
                assert_eq!(
                    u64::try_from(document.rgb.len()).unwrap_or(u64::MAX),
                    pixels.saturating_mul(3),
                    "{label}"
                );
                decoded += 1;
            }
            Err(error) => {
                assert!(
                    matches!(
                        error,
                        ImageDecodeError::UnsupportedImage
                            | ImageDecodeError::ImageTooLarge
                            | ImageDecodeError::DecodeFailed
                    ),
                    "{label}: untyped {error:?}"
                );
                rejected += 1;
            }
        }
    }
    assert!(decoded > 0, "no image seed decoded");
    assert!(rejected > 0, "no image seed was rejected");
}

/// The seeded corpus is small enough to stay in the repository.
#[test]
fn corpus_stays_small() {
    let mut total = 0u64;
    for target in targets() {
        for seed in seeds(&target.name) {
            total += std::fs::metadata(&seed).map(|size| size.len()).unwrap_or(0);
        }
    }
    assert!(
        total < 64 * 1024,
        "the committed seed corpus is {total} bytes; keep it under 64 KiB"
    );
}
