//! Model Manifest v1 loading, fail-closed validation, file verification, and
//! descriptor derivation (SPEC-0005 §4.1, §5.1, §5.2, R1–R4, R7).

use crate::Result;
use seeky_core::{
    ActiveModelDescriptor, ArtifactFile, AssetKind, ComponentSpec, InferError, LicenseInfo,
    LicenseStatus, MODEL_MANIFEST_SCHEMA_VERSION, ManifestViolation, Modality, ModelManifest,
    ModelRole, ModelVariant, OcrComponentSpec, PaddingSide, ProviderKind, SessionConfig,
};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fmt;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

/// Reads the model assets a load step needs (SPEC-0005-R4, R22).
///
/// File verification goes through this seam so tests can prove exactly which
/// paths a load touches: the text path must never open, read, or memory-map a
/// `vision` component's assets (R22).
pub trait AssetLoader: Send + Sync {
    /// Declared byte length of one asset.
    ///
    /// # Errors
    ///
    /// The underlying I/O failure.
    fn metadata_len(&self, path: &Path) -> std::io::Result<u64>;

    /// Whole asset payload.
    ///
    /// # Errors
    ///
    /// The underlying I/O failure.
    fn read(&self, path: &Path) -> std::io::Result<Vec<u8>>;

    /// Lowercase SHA-256 of one asset, streamed so loading never buffers a
    /// whole model file.
    ///
    /// # Errors
    ///
    /// The underlying I/O failure.
    fn sha256(&self, path: &Path) -> std::io::Result<String>;
}

/// The real filesystem, with no caching or mapping.
#[derive(Clone, Copy, Debug, Default)]
pub struct RealAssets;

impl AssetLoader for RealAssets {
    fn metadata_len(&self, path: &Path) -> std::io::Result<u64> {
        std::fs::metadata(path).map(|metadata| metadata.len())
    }

    fn read(&self, path: &Path) -> std::io::Result<Vec<u8>> {
        std::fs::read(path)
    }

    fn sha256(&self, path: &Path) -> std::io::Result<String> {
        let mut hasher = Sha256::new();
        let mut handle = std::fs::File::open(path)?;
        std::io::copy(&mut handle, &mut hasher)?;
        Ok(format!("{:x}", hasher.finalize()))
    }
}

/// A parsed, structurally validated manifest tied to the directory it came
/// from. No ONNX Runtime session or tokenizer has been created yet.
#[derive(Clone)]
pub struct ValidatedManifest {
    dir: PathBuf,
    manifest: ModelManifest,
    assets: Arc<dyn AssetLoader>,
}

impl fmt::Debug for ValidatedManifest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ValidatedManifest")
            .field("dir", &self.dir)
            .field("manifest", &self.manifest)
            .finish_non_exhaustive()
    }
}

impl ValidatedManifest {
    /// Directory that contains `model.json` and every declared asset.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The validated manifest document.
    #[must_use]
    pub fn manifest(&self) -> &ModelManifest {
        &self.manifest
    }

    /// The asset loader every load step of this manifest uses.
    #[must_use]
    pub fn assets(&self) -> &dyn AssetLoader {
        self.assets.as_ref()
    }

    /// Resolve a declared relative asset path under the model directory.
    #[must_use]
    pub fn asset_path(&self, relative: &str) -> PathBuf {
        self.dir.join(relative)
    }

    /// Look up a component by name.
    #[must_use]
    pub fn component(&self, name: &str) -> Option<&ComponentSpec> {
        self.manifest
            .components
            .iter()
            .find(|component| component.name == name)
    }

    /// First component with `modality`, if any.
    #[must_use]
    pub fn component_by_modality(&self, modality: Modality) -> Option<&ComponentSpec> {
        self.manifest
            .components
            .iter()
            .find(|component| component.modality == modality)
    }

    /// First component that carries a text tokenizer.
    #[must_use]
    pub fn text_component(&self) -> Option<&ComponentSpec> {
        self.manifest
            .components
            .iter()
            .find(|component| component.tokenizer.is_some())
    }
}

fn violation(reason: ManifestViolation, field: &'static str) -> InferError {
    InferError::ManifestInvalid { reason, field }
}

/// Parse raw `model.json` bytes into a manifest without touching the disk.
///
/// A malformed document is a typed error; arbitrary bytes never panic.
pub fn parse_manifest(bytes: &[u8]) -> Result<ModelManifest> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| violation(ManifestViolation::SchemaVersion, "schema_version"))?;
    let value: serde_json::Value = serde_json::from_str(text)
        .map_err(|_| violation(ManifestViolation::SchemaVersion, "schema_version"))?;
    let version = value
        .get("schema_version")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| violation(ManifestViolation::SchemaVersion, "schema_version"))?;
    if version != u64::from(MODEL_MANIFEST_SCHEMA_VERSION) {
        return Err(violation(
            ManifestViolation::SchemaVersion,
            "schema_version",
        ));
    }
    let manifest: ModelManifest = serde_json::from_value(value)
        .map_err(|_| violation(ManifestViolation::Manifest, "manifest"))?;
    Ok(manifest)
}

/// Read and structurally validate `model.json` in `dir`; no asset is opened.
///
/// `allow_review_required` admits ADR-0022 `review_required` licenses; it never
/// admits a forbidden license.
pub fn inspect_manifest(dir: &Path, allow_review_required: bool) -> Result<ValidatedManifest> {
    inspect_manifest_with(dir, allow_review_required, Arc::new(RealAssets))
}

/// Inspect a manifest through an explicit [`AssetLoader`].
///
/// Validation reads only `model.json`; every declared artifact is verified
/// later, per component, when that component loads (SPEC-0005 §5.1 step 6,
/// R22).
pub fn inspect_manifest_with(
    dir: &Path,
    allow_review_required: bool,
    assets: Arc<dyn AssetLoader>,
) -> Result<ValidatedManifest> {
    let path = dir.join("model.json");
    let bytes = assets.read(&path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            InferError::MissingAsset {
                kind: AssetKind::License,
            }
        } else {
            InferError::Io(error.kind())
        }
    })?;
    let manifest = parse_manifest(&bytes)?;
    validate_manifest(&manifest, dir)?;
    check_license(&manifest.license, allow_review_required)?;
    Ok(ValidatedManifest {
        dir: dir.to_path_buf(),
        manifest,
        assets,
    })
}

/// Enforce SPEC-0005 §5.1 steps 2–5 (identifiers, paths, license structure,
/// role/modality invariants, numeric invariants).
pub fn validate_manifest(manifest: &ModelManifest, dir: &Path) -> Result<()> {
    validate_identifier(&manifest.id, "id")?;
    validate_identifier(&manifest.revision, "revision")?;
    if let Some(space_id) = &manifest.space_id {
        validate_identifier(space_id, "space_id")?;
    }
    if manifest.languages.is_empty() {
        return Err(violation(ManifestViolation::EmptyList, "languages"));
    }
    if manifest.components.is_empty() {
        return Err(violation(ManifestViolation::EmptyList, "components"));
    }
    if manifest.modalities.is_empty() {
        return Err(violation(ManifestViolation::EmptyList, "modalities"));
    }
    let mut seen_modalities = HashSet::new();
    let mut previous = None;
    for modality in &manifest.modalities {
        if !seen_modalities.insert(*modality) {
            return Err(violation(
                ManifestViolation::ModalityInvariant,
                "modalities",
            ));
        }
        if previous.is_some_and(|value| value >= *modality) {
            return Err(violation(
                ManifestViolation::ModalityInvariant,
                "modalities",
            ));
        }
        previous = Some(*modality);
    }

    validate_relative_path(&manifest.license.license_file)?;
    validate_relative_path(&manifest.license.notice_file)?;
    check_license_shape(&manifest.license)?;
    ensure_contained(dir, &manifest.license.license_file)?;
    ensure_contained(dir, &manifest.license.notice_file)?;

    let mut component_names = HashSet::new();
    for component in &manifest.components {
        if !component_names.insert(component.name.as_str()) {
            return Err(violation(
                ManifestViolation::IdentifierDuplicate,
                "components",
            ));
        }
        validate_identifier(&component.name, "components.name")?;
        validate_component(manifest, component, dir)?;
    }

    if manifest.role == ModelRole::Embedding {
        if manifest.space_id.is_none() {
            return Err(violation(ManifestViolation::RoleInvariant, "space_id"));
        }
        if manifest.default_channel.is_none() {
            return Err(violation(
                ManifestViolation::RoleInvariant,
                "default_channel",
            ));
        }
        let mut base_dimension: Option<u32> = None;
        let mut base_truncation: Option<Vec<u32>> = None;
        for component in &manifest.components {
            let dimension = component.io.dimension.ok_or_else(|| {
                violation(ManifestViolation::RoleInvariant, "components.io.dimension")
            })?;
            if component.io.metric.is_none() {
                return Err(violation(
                    ManifestViolation::RoleInvariant,
                    "components.io.metric",
                ));
            }
            match base_dimension {
                None => {
                    base_dimension = Some(dimension);
                    base_truncation = Some(component.io.truncatable_to.clone());
                }
                Some(expected) if expected == dimension => {
                    if base_truncation.as_ref() != Some(&component.io.truncatable_to) {
                        return Err(violation(
                            ManifestViolation::RoleInvariant,
                            "components.io.truncatable_to",
                        ));
                    }
                }
                Some(_) => {
                    return Err(violation(
                        ManifestViolation::RoleInvariant,
                        "components.io.dimension",
                    ));
                }
            }
        }
    }

    let has_vision = manifest.components.iter().any(|component| {
        component.modality == Modality::Image && component.image_preprocessing.is_some()
    });
    if manifest.modalities.contains(&Modality::Image) && !has_vision {
        return Err(violation(
            ManifestViolation::ModalityInvariant,
            "components",
        ));
    }
    if manifest.role == ModelRole::OcrTranscribe
        && !manifest
            .components
            .iter()
            .any(|component| component.modality == Modality::Image)
    {
        return Err(violation(ManifestViolation::RoleInvariant, "components"));
    }
    validate_ocr_family(manifest)?;
    Ok(())
}

/// SPEC-0009-R2: a detection + recognition manifest names exactly one
/// detector and (for `ocr-rec`) exactly one recognizer, so one family loads.
fn validate_ocr_family(manifest: &ModelManifest) -> Result<()> {
    let detectors = manifest
        .components
        .iter()
        .filter(|component| matches!(component.ocr, Some(OcrComponentSpec::DbDetector(_))))
        .count();
    let recognizers = manifest
        .components
        .iter()
        .filter(|component| matches!(component.ocr, Some(OcrComponentSpec::CtcRecognizer(_))))
        .count();
    let valid = match manifest.role {
        ModelRole::OcrRecognize => {
            detectors == 1 && recognizers == 1 && manifest.components.len() == 2
        }
        ModelRole::OcrDetect => detectors == 1 && manifest.components.len() == 1,
        _ => detectors == 0 && recognizers == 0,
    };
    if valid {
        Ok(())
    } else {
        Err(violation(
            ManifestViolation::RoleInvariant,
            "components.ocr",
        ))
    }
}

fn require_tensor(
    tensors: &[seeky_core::TensorSpec],
    role: seeky_core::TensorRole,
    field: &'static str,
) -> Result<()> {
    if tensors.iter().any(|tensor| tensor.role == role) {
        Ok(())
    } else {
        Err(violation(ManifestViolation::IoSpec, field))
    }
}

fn unit_interval(value: f32) -> bool {
    value.is_finite() && (0.0..=1.0).contains(&value)
}

/// The OCR recipe of one `ocr-det`/`ocr-rec` component (SPEC-0009-R2, P8).
fn validate_ocr_component(
    manifest: &ModelManifest,
    component: &ComponentSpec,
    dir: &Path,
) -> Result<()> {
    let is_ocr_role = matches!(
        manifest.role,
        ModelRole::OcrDetect | ModelRole::OcrRecognize
    );
    let Some(ocr) = &component.ocr else {
        if is_ocr_role {
            return Err(violation(ManifestViolation::RoleInvariant, "ocr"));
        }
        return Ok(());
    };
    if !is_ocr_role {
        return Err(violation(ManifestViolation::RoleInvariant, "ocr"));
    }
    let preprocessing = component
        .image_preprocessing
        .as_ref()
        .filter(|_| component.modality == Modality::Image)
        .ok_or_else(|| violation(ManifestViolation::ModalityInvariant, "image_preprocessing"))?;
    require_tensor(
        &component.io.inputs,
        seeky_core::TensorRole::PixelValues,
        "components.io.inputs",
    )?;
    let numeric = |field| violation(ManifestViolation::NumericInvariant, field);
    match ocr {
        OcrComponentSpec::DbDetector(spec) => {
            require_tensor(
                &component.io.outputs,
                seeky_core::TensorRole::Boxes,
                "components.io.outputs",
            )?;
            if !matches!(
                preprocessing.resize_policy,
                seeky_core::ResizePolicy::ShortestEdge | seeky_core::ResizePolicy::LongestEdge
            ) {
                return Err(numeric("image_preprocessing.resize_policy"));
            }
            if spec.size_multiple == 0
                || spec.page_min_side == 0
                || spec.page_max_side < spec.page_min_side
                || spec.max_candidates == 0
            {
                return Err(numeric("ocr.page"));
            }
            if !unit_interval(spec.binarize_threshold) || !unit_interval(spec.box_threshold) {
                return Err(numeric("ocr.threshold"));
            }
            for value in [
                spec.unclip_ratio,
                spec.min_box_side,
                spec.rotate_tall_crop_ratio,
            ] {
                if !value.is_finite() || value < 0.0 {
                    return Err(numeric("ocr.geometry"));
                }
            }
            if spec.unclip_ratio <= 0.0 || spec.rotate_tall_crop_ratio <= 0.0 {
                return Err(numeric("ocr.geometry"));
            }
        }
        OcrComponentSpec::CtcRecognizer(spec) => {
            require_tensor(
                &component.io.outputs,
                seeky_core::TensorRole::RecognitionLogits,
                "components.io.outputs",
            )?;
            validate_artifact(&spec.dictionary, dir, AssetKind::Tokenizer)?;
            if !unit_interval(spec.min_line_score) {
                return Err(numeric("ocr.min_line_score"));
            }
        }
    }
    Ok(())
}

fn validate_component(
    manifest: &ModelManifest,
    component: &ComponentSpec,
    dir: &Path,
) -> Result<()> {
    if component.variants.is_empty() {
        return Err(violation(ManifestViolation::EmptyList, "variants"));
    }
    if component.io.inputs.is_empty() || component.io.outputs.is_empty() {
        return Err(violation(ManifestViolation::IoSpec, "components.io"));
    }
    if component.io.outputs.iter().any(|tensor| {
        tensor.role != seeky_core::TensorRole::Embeddings
            && tensor.role != seeky_core::TensorRole::Logits
            && tensor.role != seeky_core::TensorRole::SparseLogits
            && tensor.role != seeky_core::TensorRole::RecognitionLogits
            && tensor.role != seeky_core::TensorRole::EncoderHiddenStates
            && tensor.role != seeky_core::TensorRole::PresentKeyValues
            && tensor.role != seeky_core::TensorRole::Boxes
            && tensor.role != seeky_core::TensorRole::LastHiddenState
    }) {
        return Err(violation(
            ManifestViolation::TensorRole,
            "components.io.outputs",
        ));
    }
    if component.modality == Modality::Text {
        let tokenizer = component
            .tokenizer
            .as_ref()
            .ok_or_else(|| violation(ManifestViolation::TokenizerInvariant, "tokenizer"))?;
        if tokenizer.max_tokens == 0 {
            return Err(violation(
                ManifestViolation::TokenizerInvariant,
                "tokenizer.max_tokens",
            ));
        }
        if tokenizer.files.is_empty() {
            return Err(violation(
                ManifestViolation::TokenizerInvariant,
                "tokenizer.files",
            ));
        }
        if !tokenizer
            .files
            .iter()
            .any(|file| file.path == "tokenizer.json")
        {
            return Err(violation(
                ManifestViolation::TokenizerInvariant,
                "tokenizer.files",
            ));
        }
        for file in &tokenizer.files {
            validate_artifact(file, dir, AssetKind::Tokenizer)?;
        }
    } else if component.tokenizer.is_some() {
        return Err(violation(
            ManifestViolation::TokenizerInvariant,
            "tokenizer",
        ));
    }
    if component.modality == Modality::Image {
        let preprocessing = component.image_preprocessing.as_ref().ok_or_else(|| {
            violation(ManifestViolation::ModalityInvariant, "image_preprocessing")
        })?;
        validate_identifier(&preprocessing.recipe_id, "image_preprocessing.recipe_id")?;
        if preprocessing.width == 0 || preprocessing.height == 0 {
            return Err(violation(
                ManifestViolation::NumericInvariant,
                "image_preprocessing",
            ));
        }
        if !preprocessing.rescale_factor.is_finite()
            || preprocessing.rescale_factor <= 0.0
            || preprocessing.mean.iter().any(|value| !value.is_finite())
            || preprocessing
                .std
                .iter()
                .any(|value| !value.is_finite() || *value <= 0.0)
        {
            return Err(violation(
                ManifestViolation::NumericInvariant,
                "image_preprocessing",
            ));
        }
    } else if component.image_preprocessing.is_some() {
        return Err(violation(
            ManifestViolation::ModalityInvariant,
            "image_preprocessing",
        ));
    }

    if component.decode.is_some() && manifest.role != ModelRole::OcrTranscribe {
        return Err(violation(ManifestViolation::DecodeNotAllowed, "decode"));
    }
    if component
        .prompts
        .as_ref()
        .is_some_and(|prompts| prompts.fixed_transcription_prompt.is_some())
        && manifest.role != ModelRole::OcrTranscribe
    {
        return Err(violation(
            ManifestViolation::PromptsNotAllowed,
            "prompts.fixed_transcription_prompt",
        ));
    }
    if manifest.role == ModelRole::OcrTranscribe {
        let decode = component
            .decode
            .as_ref()
            .ok_or_else(|| violation(ManifestViolation::DecodeMissing, "decode"))?;
        if decode.max_new_tokens == 0 || decode.max_new_tokens > 1024 {
            return Err(violation(
                ManifestViolation::NumericInvariant,
                "decode.max_new_tokens",
            ));
        }
        if decode.eos_token_ids.is_empty() {
            return Err(violation(
                ManifestViolation::EmptyList,
                "decode.eos_token_ids",
            ));
        }
        if decode.repetition_window == 0 {
            return Err(violation(
                ManifestViolation::NumericInvariant,
                "decode.repetition_window",
            ));
        }
    }

    validate_ocr_component(manifest, component, dir)?;

    if let Some(thresholds) = Some(&component.parity.thresholds) {
        for value in [
            thresholds.min_mean_cosine,
            thresholds.min_neighbor_recall_at_100,
            thresholds.max_ndcg10_drop_points,
            thresholds.min_kendall_tau_b,
            thresholds.max_cer_delta_points,
            thresholds.min_cross_modal_recall_at_10,
        ]
        .into_iter()
        .flatten()
        {
            if !value.is_finite() {
                return Err(violation(
                    ManifestViolation::ParityInvariant,
                    "parity.thresholds",
                ));
            }
        }
    }
    if !component.parity.load_check_tolerance.is_finite()
        || component.parity.load_check_tolerance < 0.0
    {
        return Err(violation(
            ManifestViolation::ParityInvariant,
            "parity.load_check_tolerance",
        ));
    }
    validate_artifact(
        &component.parity.vectors_file,
        dir,
        AssetKind::ParityVectors,
    )?;

    if let Some(dimension) = component.io.dimension {
        if dimension == 0 {
            return Err(violation(
                ManifestViolation::IoSpec,
                "components.io.dimension",
            ));
        }
        let mut previous: Option<u32> = None;
        for value in &component.io.truncatable_to {
            if *value == 0 || *value >= dimension {
                return Err(violation(
                    ManifestViolation::TruncationDimension,
                    "components.io.truncatable_to",
                ));
            }
            if previous.is_some_and(|last| last <= *value) {
                return Err(violation(
                    ManifestViolation::TruncationDimension,
                    "components.io.truncatable_to",
                ));
            }
            previous = Some(*value);
        }
    } else if !component.io.truncatable_to.is_empty() {
        return Err(violation(
            ManifestViolation::TruncationDimension,
            "components.io.truncatable_to",
        ));
    }

    let mut variant_ids = HashSet::new();
    for variant in &component.variants {
        if !variant_ids.insert(variant.variant_id.as_str()) {
            return Err(violation(
                ManifestViolation::IdentifierDuplicate,
                "variants",
            ));
        }
        validate_variant(variant, dir)?;
    }

    if manifest.role == ModelRole::OcrTranscribe
        && !component
            .variants
            .iter()
            .any(|variant| variant.parity_group.is_some())
    {
        return Err(violation(
            ManifestViolation::ParityInvariant,
            "variants.parity_group",
        ));
    }
    Ok(())
}

fn validate_variant(variant: &ModelVariant, dir: &Path) -> Result<()> {
    validate_identifier(&variant.variant_id, "variant_id")?;
    if variant.providers.is_empty() {
        return Err(violation(
            ManifestViolation::EmptyList,
            "variants.providers",
        ));
    }
    let mut providers = HashSet::new();
    for provider in &variant.providers {
        if !providers.insert(*provider) {
            return Err(violation(
                ManifestViolation::IdentifierDuplicate,
                "variants.providers",
            ));
        }
    }
    if variant.files.is_empty() {
        return Err(violation(ManifestViolation::EmptyList, "variants.files"));
    }
    if !variant
        .files
        .iter()
        .any(|file| file.path.ends_with(".onnx"))
    {
        return Err(violation(ManifestViolation::FileEntry, "variants.files"));
    }
    for file in &variant.files {
        let kind = if file.path.ends_with(".onnx.data") {
            AssetKind::ExternalData
        } else {
            AssetKind::ModelWeights
        };
        validate_artifact(file, dir, kind)?;
    }
    if let seeky_core::ShapeMode::StaticBuckets {
        batch_sizes,
        seq_lengths,
    } = &variant.shape_mode
    {
        if batch_sizes.is_empty() || seq_lengths.is_empty() {
            return Err(violation(ManifestViolation::ShapeMode, "shape_mode"));
        }
        if batch_sizes.contains(&0) || seq_lengths.contains(&0) {
            return Err(violation(ManifestViolation::ShapeMode, "shape_mode"));
        }
    }
    if let Some(group) = &variant.parity_group {
        validate_identifier(group, "parity_group")?;
    }
    Ok(())
}

fn validate_artifact(file: &ArtifactFile, dir: &Path, _kind: AssetKind) -> Result<()> {
    validate_relative_path(&file.path)?;
    if file.sha256.len() != 64
        || !file
            .sha256
            .chars()
            .all(|value| value.is_ascii_hexdigit() && !value.is_ascii_uppercase())
    {
        return Err(violation(ManifestViolation::HashForm, "sha256"));
    }
    // Structural validation never resolves or stats the path: a multimodal
    // manifest must validate a text-only load without touching vision assets
    // (R22). Containment is proved when the component's files load.
    let _ = dir;
    Ok(())
}

/// Identifiers: `^[a-zA-Z0-9][a-zA-Z0-9._/-]{0,127}$`, no `..`, no `\`,
/// no whitespace (SPEC-0005 §5.1 step 2).
pub fn validate_identifier(value: &str, field: &'static str) -> Result<()> {
    let valid = !value.is_empty()
        && value.len() <= 128
        && !value.contains("..")
        && !value.contains('\\')
        && !value.chars().any(char::is_whitespace)
        && value
            .chars()
            .next()
            .is_some_and(|first| first.is_ascii_alphanumeric())
        && value
            .chars()
            .all(|value| value.is_ascii_alphanumeric() || matches!(value, '.' | '_' | '-' | '/'));
    if valid {
        Ok(())
    } else {
        Err(violation(ManifestViolation::Identifier, field))
    }
}

/// Every declared asset path must be a relative POSIX path (SPEC-0005-R2).
pub fn validate_relative_path(path: &str) -> Result<()> {
    if path.is_empty() || path.contains('\0') || path.contains('\\') || path.contains(':') {
        return Err(InferError::InvalidAssetPath);
    }
    if path.starts_with('/') {
        return Err(InferError::InvalidAssetPath);
    }
    let candidate = Path::new(path);
    for component in candidate.components() {
        match component {
            Component::Normal(value) => {
                if value.is_empty() {
                    return Err(InferError::InvalidAssetPath);
                }
            }
            _ => return Err(InferError::InvalidAssetPath),
        }
    }
    Ok(())
}

/// Resolve a relative asset path under `dir` and prove it cannot escape via a
/// symlink or a `..` segment (SPEC-0005-R2).
pub fn ensure_contained(dir: &Path, relative: &str) -> Result<()> {
    validate_relative_path(relative)?;
    let root = dir
        .canonicalize()
        .map_err(|error| InferError::Io(error.kind()))?;
    let candidate = root.join(relative);
    if candidate.exists() {
        let resolved = candidate
            .canonicalize()
            .map_err(|error| InferError::Io(error.kind()))?;
        if !resolved.starts_with(&root) {
            return Err(violation(ManifestViolation::PathEscape, "asset path"));
        }
    }
    Ok(())
}

/// ADR-0022 license gate (SPEC-0005-R3).
pub fn check_license(license: &LicenseInfo, allow_review_required: bool) -> Result<()> {
    check_license_shape(license)?;
    let spdx = license.spdx.trim();
    if is_forbidden(spdx) {
        return Err(InferError::LicenseRejected {
            spdx: spdx.to_string(),
        });
    }
    match license.status {
        LicenseStatus::Allowed => {
            if is_allowed_spdx(spdx) {
                Ok(())
            } else {
                Err(InferError::LicenseRejected {
                    spdx: spdx.to_string(),
                })
            }
        }
        LicenseStatus::ReviewRequired => {
            if allow_review_required && !spdx.is_empty() {
                Ok(())
            } else {
                Err(InferError::LicenseRejected {
                    spdx: spdx.to_string(),
                })
            }
        }
    }
}

fn check_license_shape(license: &LicenseInfo) -> Result<()> {
    if license.spdx.trim().is_empty() {
        return Err(violation(ManifestViolation::LicenseMissing, "license.spdx"));
    }
    Ok(())
}

/// SPDX identifiers permitted for shipped artifacts (ADR-0022).
#[must_use]
pub fn is_allowed_spdx(spdx: &str) -> bool {
    matches!(
        spdx,
        "MIT"
            | "Apache-2.0"
            | "BSD-2-Clause"
            | "BSD-3-Clause"
            | "ISC"
            | "Zlib"
            | "Unicode-3.0"
            | "MPL-2.0"
            | "CC0-1.0"
            | "CC-BY-4.0"
    )
}

/// Identifiers that are never allowed, whatever caller policy says.
#[must_use]
pub fn is_forbidden(spdx: &str) -> bool {
    let upper = spdx.to_ascii_uppercase();
    upper.is_empty()
        || upper.starts_with("GPL")
        || upper.starts_with("AGPL")
        || upper.starts_with("LGPL")
        || upper.starts_with("CC-BY-NC")
        || upper.starts_with("CC-BY-ND")
        || upper.starts_with("CC-BY-SA")
        || upper == "RESEARCH-ONLY"
        || upper == "PROPRIETARY"
}

/// Verify byte length and SHA-256 of every file of one component variant,
/// including external data, tokenizer files, and `parity.jsonl` (R4).
pub fn verify_component_files(
    manifest: &ValidatedManifest,
    component: &ComponentSpec,
    variant: &ModelVariant,
) -> Result<()> {
    for file in &variant.files {
        let kind = if file.path.ends_with(".onnx.data") {
            AssetKind::ExternalData
        } else {
            AssetKind::ModelWeights
        };
        verify_artifact(manifest.dir(), file, kind, manifest.assets())?;
    }
    if let Some(tokenizer) = &component.tokenizer {
        for file in &tokenizer.files {
            verify_artifact(
                manifest.dir(),
                file,
                AssetKind::Tokenizer,
                manifest.assets(),
            )?;
        }
    }
    if let Some(seeky_core::OcrComponentSpec::CtcRecognizer(spec)) = &component.ocr {
        verify_artifact(
            manifest.dir(),
            &spec.dictionary,
            AssetKind::Tokenizer,
            manifest.assets(),
        )?;
    }
    verify_artifact(
        manifest.dir(),
        &component.parity.vectors_file,
        AssetKind::ParityVectors,
        manifest.assets(),
    )?;
    Ok(())
}

fn verify_artifact(
    dir: &Path,
    file: &ArtifactFile,
    kind: AssetKind,
    assets: &dyn AssetLoader,
) -> Result<()> {
    // R2: prove containment before opening the file (a symlink cannot escape).
    ensure_contained(dir, &file.path)?;
    let path = dir.join(&file.path);
    let length = assets.metadata_len(&path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            InferError::MissingAsset { kind }
        } else {
            InferError::Io(error.kind())
        }
    })?;
    if length != file.bytes {
        return Err(InferError::ChecksumMismatch { kind });
    }
    let digest = assets
        .sha256(&path)
        .map_err(|error| InferError::Io(error.kind()))?;
    if digest != file.sha256 {
        return Err(InferError::ChecksumMismatch { kind });
    }
    Ok(())
}

/// Deterministic, path-free digest of one variant (SPEC-0005 §5.2).
#[must_use]
pub fn variant_digest(variant: &ModelVariant) -> String {
    let mut files: Vec<&ArtifactFile> = variant.files.iter().collect();
    files.sort_by(|left, right| left.path.cmp(&right.path));
    if files.len() == 1 {
        return files[0].sha256.clone();
    }
    let mut hasher = Sha256::new();
    for file in files {
        hasher.update(format!("{}:{}\n", file.path, file.sha256).as_bytes());
    }
    format!("{:x}", hasher.finalize())
}

/// Deterministic, path-free preprocessing recipe ID of a text component
/// (SPEC-0005 §5.2). Prompt text enters only as a truncated digest.
#[must_use]
pub fn text_preprocessing_recipe(component: &ComponentSpec, dimension: u32) -> String {
    let tokenizer = component.tokenizer.as_ref();
    let revision = tokenizer.map_or("", |spec| spec.revision.as_str());
    let max_tokens = tokenizer.map_or(0, |spec| spec.max_tokens);
    let padding = tokenizer.map_or("right", |spec| match spec.padding_side {
        PaddingSide::Right => "right",
        PaddingSide::Left => "left",
    });
    let pad_id = tokenizer.map_or(0, |spec| spec.pad_id);
    let query = prompt_digest(
        component
            .prompts
            .as_ref()
            .and_then(|prompts| prompts.query.as_deref()),
    );
    let passage = prompt_digest(
        component
            .prompts
            .as_ref()
            .and_then(|prompts| prompts.passage.as_deref()),
    );
    format!(
        "tok:{revision}/max:{max_tokens}/pad:{padding}:{pad_id}/pool:{:?}/norm:{}/q:{query}/p:{passage}/dim:{dimension}",
        component.io.pooling, component.io.normalize
    )
}

fn prompt_digest(prompt: Option<&str>) -> String {
    match prompt {
        None => "-".to_string(),
        Some(text) => {
            let digest = Sha256::digest(text.as_bytes());
            format!("{digest:x}")[..16].to_string()
        }
    }
}

/// Build the path-free descriptor of one loaded component variant (R7).
pub fn component_descriptor(
    manifest: &ModelManifest,
    component: &ComponentSpec,
    variant: &ModelVariant,
    provider: ProviderKind,
    config: &SessionConfig,
    sha256: String,
) -> Result<ActiveModelDescriptor> {
    let dimension = component
        .io
        .dimension
        .map(|dimension| match config.truncation_dimension {
            Some(requested) => requested,
            None => dimension,
        });
    let preprocessing = match component.modality {
        Modality::Text => {
            let dimension = component.io.dimension.unwrap_or(0);
            text_preprocessing_recipe(component, dimension)
        }
        Modality::Image => component
            .image_preprocessing
            .as_ref()
            .map(|spec| spec.recipe_id.clone())
            .unwrap_or_default(),
    };
    Ok(ActiveModelDescriptor {
        role: manifest.role,
        id: manifest.id.clone(),
        revision: manifest.revision.clone(),
        component: component.name.clone(),
        modality: component.modality,
        variant_id: variant.variant_id.clone(),
        precision: variant.precision,
        provider,
        dimension,
        space_id: manifest.space_id.clone(),
        parity_group: variant.parity_group.clone(),
        tokenizer_revision: component
            .tokenizer
            .as_ref()
            .map(|spec| spec.revision.clone()),
        preprocessing,
        sha256,
    })
}

/// Which component of a manifest a provider selection is for (SPEC-0012 §5.16).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SelectionComponent {
    /// The text embedder: the first component that carries a tokenizer.
    TextEmbedder,
    /// The reranker and OCR: the manifest's first component.
    FirstComponent,
}

/// The key a provider selection looks measurements up by, and the speed test
/// records them under (SPEC-0012 §5.16, R47, R50).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SelectionKey {
    /// Manifest id of the model.
    pub model_id: String,
    /// Manifest revision.
    pub revision: String,
    /// Name of the selected component (empty when the manifest has none).
    pub component: String,
    /// The component's CPU variant: the one [`select_variant`] picks for
    /// `Cpu`, else its first variant (empty when it has none).
    pub variant_id: String,
}

/// The one selection key for `kind`, shared by the engine's selection and the
/// speed test so a record is never stored where the lookup misses it
/// (SPEC-0012-R50).
#[must_use]
pub fn selection_key(manifest: &ModelManifest, kind: SelectionComponent) -> SelectionKey {
    let component = match kind {
        SelectionComponent::TextEmbedder => manifest
            .components
            .iter()
            .find(|component| component.tokenizer.is_some()),
        SelectionComponent::FirstComponent => manifest.components.first(),
    };
    let variant_id = component
        .and_then(|component| {
            select_variant(component, ProviderKind::Cpu).or_else(|| component.variants.first())
        })
        .map(|variant| variant.variant_id.clone())
        .unwrap_or_default();
    SelectionKey {
        model_id: manifest.id.clone(),
        revision: manifest.revision.clone(),
        component: component
            .map(|component| component.name.clone())
            .unwrap_or_default(),
        variant_id,
    }
}

/// Select a variant for one provider: prefer a parity-grouped variant, then
/// the smallest declared byte size (SPEC-0005 §5.5 step 2).
#[must_use]
pub fn select_variant(component: &ComponentSpec, provider: ProviderKind) -> Option<&ModelVariant> {
    let mut candidates: Vec<&ModelVariant> = component
        .variants
        .iter()
        .filter(|variant| variant.providers.contains(&provider))
        .collect();
    // ADR-0053 decisions 1, 6, 11: WebGPU accelerates the same shipped CPU
    // graphs without requiring a separate GPU-only variant; parity-on-load
    // decides per component on the user's machine.
    if candidates.is_empty() && provider == ProviderKind::WebGpu {
        candidates = component
            .variants
            .iter()
            .filter(|variant| variant.providers.contains(&ProviderKind::Cpu))
            .collect();
    }
    candidates.sort_by(|left, right| {
        let left_grouped = left.parity_group.is_some();
        let right_grouped = right.parity_group.is_some();
        right_grouped
            .cmp(&left_grouped)
            .then_with(|| declared_bytes(left).cmp(&declared_bytes(right)))
            .then_with(|| left.variant_id.cmp(&right.variant_id))
    });
    candidates.first().copied()
}

fn declared_bytes(variant: &ModelVariant) -> u64 {
    variant.files.iter().map(|file| file.bytes).sum()
}

/// One parity fixture line (`parity.jsonl`, SPEC-0005 §4.1).
#[derive(Clone, Debug, PartialEq)]
pub enum ParityRecord {
    Text {
        id: String,
        workload: seeky_core::Workload,
        text: String,
        expected: Vec<f32>,
    },
    Pair {
        id: String,
        query: String,
        passage: String,
        expected_logit: f32,
    },
    Sparse {
        id: String,
        workload: seeky_core::Workload,
        text: String,
        expected_terms: Vec<(u32, f32)>,
    },
    Ocr {
        id: String,
        expected_text: String,
    },
    Image {
        id: String,
        /// `png`, `jpeg`, `webp`, or `rgb8` raw bytes.
        format: String,
        /// Raw image bytes; never a preprocessed tensor (ADR-0023 1.3).
        bytes: Vec<u8>,
        width: Option<u32>,
        height: Option<u32>,
        expected: Vec<f32>,
    },
}

impl ParityRecord {
    /// Build the `seeky-core` image input of one image parity record.
    ///
    /// # Errors
    ///
    /// `InvalidImage` for an unsupported format or a raw record without its
    /// dimensions.
    pub fn image_input(&self) -> Result<seeky_core::ImageInput<'_>> {
        use seeky_core::{EncodedImageFormat, ImageInput};
        let Self::Image {
            format,
            bytes,
            width,
            height,
            ..
        } = self
        else {
            return Err(InferError::InvalidImage {
                reason: seeky_core::ImageErrorReason::UnsupportedLayout,
            });
        };
        match format.as_str() {
            "png" => Ok(ImageInput::Encoded {
                format: EncodedImageFormat::Png,
                bytes,
            }),
            "jpeg" | "jpg" => Ok(ImageInput::Encoded {
                format: EncodedImageFormat::Jpeg,
                bytes,
            }),
            "webp" => Ok(ImageInput::Encoded {
                format: EncodedImageFormat::Webp,
                bytes,
            }),
            "rgb8" => {
                let (Some(width), Some(height)) = (width, height) else {
                    return Err(InferError::InvalidImage {
                        reason: seeky_core::ImageErrorReason::DimensionsMismatch,
                    });
                };
                Ok(ImageInput::Rgb8 {
                    width: *width,
                    height: *height,
                    bytes,
                })
            }
            _ => Err(InferError::InvalidImage {
                reason: seeky_core::ImageErrorReason::EncodedUnsupported,
            }),
        }
    }
}

/// Decode standard base64 (RFC 4648 alphabet, optional `=` padding).
///
/// A tiny local decoder keeps `seeky-infer` free of another dependency; a
/// malformed payload returns `None` and the caller reports a typed error.
#[must_use]
pub fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let bytes = input.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    let mut output = Vec::with_capacity(bytes.len() / 4 * 3);
    let mut buffer: u32 = 0;
    let mut bits: u32 = 0;
    let mut padding = 0usize;
    for &byte in bytes {
        let value = match byte {
            b'A'..=b'Z' => u32::from(byte - b'A'),
            b'a'..=b'z' => u32::from(byte - b'a') + 26,
            b'0'..=b'9' => u32::from(byte - b'0') + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => {
                padding += 1;
                continue;
            }
            _ => return None,
        };
        if padding > 0 {
            return None;
        }
        buffer = (buffer << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            output.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    if padding > 2 || bits >= 6 || buffer != 0 {
        return None;
    }
    Some(output)
}

/// Parse a `parity.jsonl` payload; malformed lines are typed errors.
pub fn parse_parity_jsonl(bytes: &[u8]) -> Result<Vec<ParityRecord>> {
    #[derive(serde::Deserialize)]
    struct Raw {
        id: String,
        kind: String,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        query: Option<String>,
        #[serde(default)]
        passage: Option<String>,
        #[serde(default)]
        expected: Option<Vec<f32>>,
        #[serde(default)]
        expected_logit: Option<f32>,
        #[serde(default)]
        expected_terms: Option<Vec<(u32, f32)>>,
        #[serde(default)]
        expected_text: Option<String>,
        #[serde(default)]
        image_base64: Option<String>,
        #[serde(default)]
        format: Option<String>,
        #[serde(default)]
        width: Option<u32>,
        #[serde(default)]
        height: Option<u32>,
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| violation(ManifestViolation::ParityInvariant, "parity"))?;
    let mut records = Vec::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let raw: Raw = serde_json::from_str(line)
            .map_err(|_| violation(ManifestViolation::ParityInvariant, "parity"))?;
        let record = match raw.kind.as_str() {
            "query" | "passage" => {
                let workload = if raw.kind == "query" {
                    seeky_core::Workload::Query
                } else {
                    seeky_core::Workload::Indexing
                };
                ParityRecord::Text {
                    id: raw.id,
                    workload,
                    text: raw.text.unwrap_or_default(),
                    expected: raw.expected.unwrap_or_default(),
                }
            }
            "pair" => ParityRecord::Pair {
                id: raw.id,
                query: raw.query.unwrap_or_default(),
                passage: raw.passage.unwrap_or_default(),
                expected_logit: raw.expected_logit.unwrap_or_default(),
            },
            "sparse_query" | "sparse_passage" => ParityRecord::Sparse {
                id: raw.id,
                workload: if raw.kind == "sparse_query" {
                    seeky_core::Workload::Query
                } else {
                    seeky_core::Workload::Indexing
                },
                text: raw.text.unwrap_or_default(),
                expected_terms: raw.expected_terms.unwrap_or_default(),
            },
            "ocr_image" => ParityRecord::Ocr {
                id: raw.id,
                expected_text: raw.expected_text.unwrap_or_default(),
            },
            "image" => {
                let encoded = raw.image_base64.as_deref().ok_or_else(|| {
                    violation(ManifestViolation::ParityInvariant, "parity.image_base64")
                })?;
                let bytes = decode_base64(encoded).ok_or_else(|| {
                    violation(ManifestViolation::ParityInvariant, "parity.image_base64")
                })?;
                let format = raw.format.ok_or_else(|| {
                    violation(ManifestViolation::ParityInvariant, "parity.format")
                })?;
                ParityRecord::Image {
                    id: raw.id,
                    format,
                    bytes,
                    width: raw.width,
                    height: raw.height,
                    expected: raw.expected.unwrap_or_default(),
                }
            }
            _ => return Err(violation(ManifestViolation::ParityInvariant, "parity.kind")),
        };
        records.push(record);
    }
    if records.is_empty() {
        return Err(violation(ManifestViolation::EmptyList, "parity"));
    }
    Ok(records)
}

/// Cosine similarity of two equal-length vectors, or `None` if degenerate.
#[must_use]
pub fn cosine(left: &[f32], right: &[f32]) -> Option<f64> {
    if left.len() != right.len() || left.is_empty() {
        return None;
    }
    let mut dot = 0.0f64;
    let mut left_norm = 0.0f64;
    let mut right_norm = 0.0f64;
    for (a, b) in left.iter().zip(right) {
        let a = f64::from(*a);
        let b = f64::from(*b);
        dot += a * b;
        left_norm += a * a;
        right_norm += b * b;
    }
    if left_norm <= 0.0 || right_norm <= 0.0 {
        return None;
    }
    Some(dot / (left_norm.sqrt() * right_norm.sqrt()))
}

#[cfg(test)]
// SPEC-0005-R1, R2, R3, R4: fail-closed manifest loading.
mod tests {
    use super::*;
    use crate::test_support::{TestDir, base_manifest_json, write_artifact, write_model_dir};

    fn parse(value: &str) -> Result<ModelManifest> {
        parse_manifest(value.as_bytes())
    }

    // SPEC-0005-R1
    #[test]
    fn manifest_v1_valid_round_trip() {
        let manifest = parse(&base_manifest_json()).expect("valid manifest");
        assert_eq!(manifest.schema_version, 1);
        assert_eq!(manifest.role, ModelRole::Embedding);
        let json = serde_json::to_string(&manifest).expect("serialize");
        let reparsed = parse(&json).expect("reparse");
        assert_eq!(manifest, reparsed);
        let dir = TestDir::new("round-trip");
        assert!(validate_manifest(&manifest, dir.path()).is_ok());
    }

    // SPEC-0005-R1
    #[test]
    fn manifest_rejects_unknown_version_and_fields() {
        let wrong_version =
            base_manifest_json().replace("\"schema_version\": 1", "\"schema_version\": 2");
        assert!(matches!(
            parse(&wrong_version),
            Err(InferError::ManifestInvalid {
                reason: ManifestViolation::SchemaVersion,
                ..
            })
        ));
        let unknown_field = base_manifest_json()
            .replace("\"languages\":", "\"future_field\": 1,\n  \"languages\":");
        assert!(matches!(
            parse(&unknown_field),
            Err(InferError::ManifestInvalid { .. })
        ));
        // SPEC-0005-R35: a difference that two cosines cannot have.
        let no_difference = base_manifest_json().replace(
            "\"languages\":",
            "\"usual_cosine_range\": 0,\n  \"languages\":",
        );
        assert!(matches!(
            parse(&no_difference),
            Err(InferError::ManifestInvalid { .. })
        ));
        assert!(parse("{}").is_err());
        assert!(parse("not json").is_err());
    }

    // SPEC-0005-R1
    #[test]
    fn malformed_manifest_never_panics() {
        let mut corpus: Vec<Vec<u8>> = vec![
            Vec::new(),
            vec![0xff, 0xfe, 0x00],
            b"{".to_vec(),
            b"{\"schema_version\":1}".to_vec(),
            b"null".to_vec(),
            b"[]".to_vec(),
            "\u{0}".repeat(64).into_bytes(),
            format!("{{\"schema_version\":1,\"id\":\"{}\"}}", "a".repeat(4096)).into_bytes(),
        ];
        let mut state: u64 = 0x5eed_1234_5678_9abc;
        for _ in 0..256 {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let length = (state % 48) as usize + 1;
            let mut bytes = Vec::with_capacity(length);
            for _ in 0..length {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                bytes.push((state >> 33) as u8);
            }
            corpus.push(bytes);
        }
        for bytes in corpus {
            let _ = parse_manifest(&bytes);
        }
    }

    // SPEC-0005-R2
    #[test]
    fn manifest_rejects_path_traversal_and_absolute_paths() {
        for path in [
            "/etc/passwd",
            "../outside.onnx",
            "weights/../../outside.onnx",
            "weights\\model.onnx",
            "C:/models/model.onnx",
            "C:\\models\\model.onnx",
            "./model.onnx",
            "",
        ] {
            assert!(
                matches!(
                    validate_relative_path(path),
                    Err(InferError::InvalidAssetPath)
                ),
                "{path:?} must be rejected"
            );
        }
        assert!(validate_relative_path("weights/model.onnx").is_ok());
        assert!(validate_relative_path("tokenizer.json").is_ok());
    }

    // SPEC-0005-R2
    #[test]
    fn loader_refuses_symlink_escape() {
        let dir = TestDir::new("symlink");
        let model_dir = dir.path().join("model");
        std::fs::create_dir_all(&model_dir).unwrap();
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("escape.json"), b"{}").unwrap();
        let link = model_dir.join("weights");
        let linked = match symlink_dir(&outside, &link) {
            Ok(()) => true,
            // Windows without developer mode cannot create symlinks; the
            // traversal half below still proves the rule and the check itself
            // is exercised by every real load.
            Err(_) => false,
        };
        if linked {
            assert!(matches!(
                ensure_contained(&model_dir, "weights/escape.json"),
                Err(InferError::ManifestInvalid {
                    reason: ManifestViolation::PathEscape,
                    ..
                })
            ));
        }
        assert!(matches!(
            ensure_contained(&model_dir, "../outside/escape.json"),
            Err(InferError::InvalidAssetPath)
        ));
    }

    fn symlink_dir(target: &Path, link: &Path) -> std::io::Result<()> {
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(target, link)
        }
        #[cfg(windows)]
        {
            std::os::windows::fs::symlink_dir(target, link)
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = (target, link);
            Err(std::io::Error::from(std::io::ErrorKind::Unsupported))
        }
    }

    // SPEC-0005-R3
    #[test]
    fn manifest_rejects_forbidden_and_missing_licenses() {
        let dir = TestDir::new("licenses");
        for (spdx, status) in [
            ("GPL-3.0-only", "allowed"),
            ("AGPL-3.0", "allowed"),
            ("LGPL-2.1", "allowed"),
            ("CC-BY-NC-4.0", "allowed"),
            ("CC-BY-ND-4.0", "allowed"),
            ("CC-BY-SA-4.0", "allowed"),
            ("research-only", "allowed"),
            ("proprietary", "allowed"),
            ("Unlisted-1.0", "allowed"),
        ] {
            let json = base_manifest_json()
                .replace("\"spdx\": \"MIT\"", &format!("\"spdx\": \"{spdx}\""))
                .replace(
                    "\"status\": \"allowed\"",
                    &format!("\"status\": \"{status}\""),
                );
            let manifest = parse(&json).expect("structure parses");
            assert!(
                matches!(
                    check_license(&manifest.license, true),
                    Err(InferError::LicenseRejected { .. })
                ),
                "{spdx} must be rejected"
            );
            assert!(
                inspect_manifest(&write_model_dir(&dir, "forbidden", &json), true).is_err(),
                "inspection must fail closed for {spdx}"
            );
        }
        let missing = base_manifest_json().replace("\"spdx\": \"MIT\"", "\"spdx\": \"  \"");
        let manifest = parse(&missing).expect("structure parses");
        assert!(matches!(
            check_license(&manifest.license, true),
            Err(InferError::ManifestInvalid {
                reason: ManifestViolation::LicenseMissing,
                ..
            })
        ));
    }

    // SPEC-0005-R3
    #[test]
    fn review_required_license_needs_explicit_opt_in() {
        let dir = TestDir::new("review");
        let json = base_manifest_json()
            .replace("\"status\": \"allowed\"", "\"status\": \"review_required\"");
        let manifest = parse(&json).expect("structure parses");
        assert!(matches!(
            check_license(&manifest.license, false),
            Err(InferError::LicenseRejected { .. })
        ));
        assert!(check_license(&manifest.license, true).is_ok());
        assert!(inspect_manifest(&write_model_dir(&dir, "review", &json), false).is_err());
        assert!(inspect_manifest(&write_model_dir(&dir, "review2", &json), true).is_ok());
    }

    // SPEC-0005-R4
    #[test]
    fn loader_verifies_all_variant_and_external_data_hashes() {
        let dir = TestDir::new("hashes");
        let json = base_manifest_json();
        let model_dir = write_model_dir(&dir, "hashes", &json);
        let manifest = inspect_manifest(&model_dir, false).expect("inspect");
        let component = manifest.component("text").expect("text");
        let variant = &component.variants[0];
        verify_component_files(&manifest, component, variant).expect("verified");

        // External data length mismatch.
        let data = manifest.asset_path("text_fp32.onnx.data");
        let mut bytes = std::fs::read(&data).unwrap();
        bytes.push(0);
        std::fs::write(&data, &bytes).unwrap();
        assert!(matches!(
            verify_component_files(&manifest, component, variant),
            Err(InferError::ChecksumMismatch {
                kind: AssetKind::ExternalData
            })
        ));

        // Missing weights.
        std::fs::remove_file(manifest.asset_path("text_fp32.onnx")).unwrap();
        assert!(matches!(
            verify_component_files(&manifest, component, variant),
            Err(InferError::MissingAsset {
                kind: AssetKind::ModelWeights
            })
        ));
    }

    // SPEC-0005-R4
    #[test]
    fn corrupt_weight_or_tokenizer_hash_is_rejected() {
        let dir = TestDir::new("corrupt");
        let json = base_manifest_json();
        let model_dir = write_model_dir(&dir, "weights", &json);
        let manifest = inspect_manifest(&model_dir, false).expect("inspect");
        let component = manifest.component("text").expect("text");
        let variant = &component.variants[0];

        let weights = manifest.asset_path("text_fp32.onnx");
        let original = std::fs::read(&weights).unwrap();
        let mut corrupt = original.clone();
        corrupt[0] ^= 0xff;
        std::fs::write(&weights, &corrupt).unwrap();
        assert!(matches!(
            verify_component_files(&manifest, component, variant),
            Err(InferError::ChecksumMismatch {
                kind: AssetKind::ModelWeights
            })
        ));
        std::fs::write(&weights, &original).unwrap();

        let tokenizer = manifest.asset_path("tokenizer.json");
        let original = std::fs::read(&tokenizer).unwrap();
        std::fs::write(&tokenizer, b"{}").unwrap();
        assert!(matches!(
            verify_component_files(&manifest, component, variant),
            Err(InferError::ChecksumMismatch {
                kind: AssetKind::Tokenizer
            })
        ));
        std::fs::write(&tokenizer, &original).unwrap();
        verify_component_files(&manifest, component, variant).expect("verified again");
    }

    #[test]
    fn identifiers_rules_hold() {
        assert!(validate_identifier("embed/example-multilingual/v1", "id").is_ok());
        assert!(validate_identifier("a", "id").is_ok());
        for value in ["", "/leading", "a b", "a\\b", "..", "-leading", "a?b"] {
            assert!(validate_identifier(value, "id").is_err(), "{value:?}");
        }
    }

    // SPEC-0005-R7
    #[test]
    fn descriptor_is_path_independent() {
        fn built(manifest: &ValidatedManifest) -> ActiveModelDescriptor {
            let component = manifest.component("text").expect("text");
            component_descriptor(
                manifest.manifest(),
                component,
                &component.variants[0],
                ProviderKind::Cpu,
                &SessionConfig::default(),
                variant_digest(&component.variants[0]),
            )
            .expect("descriptor")
        }
        let first = TestDir::new("indep-a");
        let second = TestDir::new("indep-b");
        let json = base_manifest_json();
        let first_dir = write_model_dir(&first, "model", &json);
        let second_dir = write_model_dir(&second, "model", &json);
        let first_manifest = inspect_manifest(&first_dir, false).expect("first");
        let second_manifest = inspect_manifest(&second_dir, false).expect("second");
        let left = built(&first_manifest);
        let right = built(&second_manifest);
        assert_eq!(left, right, "same bytes, same descriptor");
        let debug = format!("{left:?}");
        assert!(!debug.contains(&first_dir.to_string_lossy().to_string()));
        assert!(!debug.contains(&second_dir.to_string_lossy().to_string()));
    }

    #[test]
    fn variant_digest_is_order_independent_and_path_free() {
        let dir = TestDir::new("digest");
        let json = base_manifest_json();
        let model_dir = write_model_dir(&dir, "digest", &json);
        let manifest = inspect_manifest(&model_dir, false).expect("inspect");
        let variant = &manifest.component("text").expect("text").variants[0];
        let digest = variant_digest(variant);
        assert_eq!(digest.len(), 64);
        let mut reversed = variant.clone();
        reversed.files.reverse();
        assert_eq!(variant_digest(&reversed), digest);
        // Two-file variants hash the sorted "<path>:<sha>" concatenation.
        let mut two = variant.clone();
        two.files.push(ArtifactFile {
            path: "text_fp32.onnx.data".into(),
            bytes: 10,
            sha256: "b".repeat(64),
        });
        assert_ne!(variant_digest(&two), digest);
    }

    #[test]
    fn parity_jsonl_rejects_garbage() {
        let records = parse_parity_jsonl(
            br#"{"id":"p0","kind":"query","text":"hello","expected":[0.1,0.2]}
{"id":"r0","kind":"pair","query":"q","passage":"p","expected_logit":0.5}"#,
        )
        .expect("parse");
        assert_eq!(records.len(), 2);
        assert!(parse_parity_jsonl(b"not json").is_err());
        assert!(parse_parity_jsonl(b"").is_err());
    }

    #[test]
    fn artifact_helpers_expose_wrong_bytes() {
        let dir = TestDir::new("artifact");
        let payload = b"hello".to_vec();
        let file = write_artifact(dir.path(), "a.bin", &payload);
        assert_eq!(file.bytes, 5);
        assert_eq!(file.sha256.len(), 64);
    }

    // SPEC-0005-R20
    #[test]
    fn multimodal_manifest_validates_text_and_vision_components() {
        let dir = TestDir::new("multimodal");
        let model_dir = crate::test_support::write_multimodal_model_dir(&dir, "model", true);
        let manifest = inspect_manifest(&model_dir, false).expect("multimodal manifest");
        assert_eq!(
            manifest.manifest().modalities,
            vec![Modality::Text, Modality::Image]
        );
        let text = manifest.component("text").expect("text");
        let vision = manifest.component("vision").expect("vision");
        assert_eq!(vision.modality, Modality::Image);
        assert!(vision.image_preprocessing.is_some());
        assert!(vision.tokenizer.is_none());
        assert!(text.tokenizer.is_some());
        assert_eq!(text.variants.len(), 1);
        assert_eq!(vision.variants.len(), 1);
        assert!(vision.parity.vectors_file.path.ends_with(".jsonl"));
        // Every embedding component inherits the manifest's space id (R20).
        for component in [text, vision] {
            let descriptor = component_descriptor(
                manifest.manifest(),
                component,
                &component.variants[0],
                ProviderKind::Cpu,
                &SessionConfig::default(),
                variant_digest(&component.variants[0]),
            )
            .expect("descriptor");
            assert_eq!(
                descriptor.space_id.as_deref(),
                Some("fixture-mini/2026.11.r1")
            );
            let recipe = descriptor.space_recipe(1).expect("recipe");
            assert_eq!(recipe.space_id, "fixture-mini/2026.11.r1");
        }
        assert_eq!(
            component_descriptor(
                manifest.manifest(),
                vision,
                &vision.variants[0],
                ProviderKind::Cpu,
                &SessionConfig::default(),
                variant_digest(&vision.variants[0]),
            )
            .expect("vision descriptor")
            .preprocessing,
            "img-exact2-rgb-rescale-nchw-v1"
        );
    }

    // SPEC-0005-R20
    #[test]
    fn image_modality_without_vision_component_is_rejected() {
        let dir = TestDir::new("no-vision");
        let mut value = crate::test_support::multimodal_manifest_value();
        value["components"]
            .as_array_mut()
            .expect("components")
            .truncate(1);
        let json = serde_json::to_string_pretty(&value).expect("json");
        let model_dir = crate::test_support::write_model_dir(&dir, "model", &json);
        assert!(matches!(
            inspect_manifest(&model_dir, false),
            Err(InferError::ManifestInvalid {
                reason: ManifestViolation::ModalityInvariant,
                ..
            })
        ));
    }
}
