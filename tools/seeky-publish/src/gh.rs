//! The GitHub draft-release [`ReleaseStore`] used by the publish workflow
//! (SPEC-0013-R5, R32, ADR-0042).
//!
//! Uploads and downloads go through the `gh` CLI that GitHub-hosted runners
//! already provide. The job's own `GITHUB_TOKEN`/`GH_TOKEN` authenticates it;
//! this crate never reads, logs, or writes a credential. `gh release upload`
//! is called without `--clobber`, so an existing asset name is never replaced.

use std::path::PathBuf;
use std::process::Command;

use crate::store::{ReleaseStore, StoreError, is_contained_name};

/// The notes the draft release is created with.
const DRAFT_NOTES: &str = "Pinned Seeky model assets. The manifest is compiled into the app.";

/// A draft release in a GitHub repository, written through `gh`.
#[derive(Debug, Clone)]
pub struct GhReleaseStore {
    repo: Option<String>,
    workspace: PathBuf,
}

impl GhReleaseStore {
    /// A store for `repo` (`owner/name`), or for the current checkout when
    /// `None`.
    #[must_use]
    pub fn new(repo: Option<String>) -> Self {
        Self {
            repo,
            workspace: std::env::temp_dir().join(format!("seeky-publish-{}", std::process::id())),
        }
    }

    /// Use `workspace` for downloaded and staged files.
    #[must_use]
    pub fn with_workspace(mut self, workspace: impl Into<PathBuf>) -> Self {
        self.workspace = workspace.into();
        self
    }

    fn repo_args(&self) -> Vec<String> {
        self.repo
            .as_ref()
            .map(|repo| vec!["--repo".to_owned(), repo.clone()])
            .unwrap_or_default()
    }

    fn run(&self, args: &[String]) -> Result<std::process::Output, StoreError> {
        Command::new("gh")
            .args(args)
            .output()
            .map_err(|_| StoreError::Io)
    }
}

/// The arguments that create the draft release `tag`.
///
/// The `--draft` flag is the contract: publishing a release is a maintainer
/// action (SPEC-0013-R32), so the automation never creates a published one.
#[must_use]
pub fn draft_create_args(tag: &str) -> Vec<String> {
    vec![
        "release".to_owned(),
        "create".to_owned(),
        tag.to_owned(),
        "--draft".to_owned(),
        "--title".to_owned(),
        tag.to_owned(),
        "--notes".to_owned(),
        DRAFT_NOTES.to_owned(),
    ]
}

impl ReleaseStore for GhReleaseStore {
    fn ensure_draft(&self, tag: &str) -> Result<(), StoreError> {
        if !is_contained_name(tag) {
            return Err(StoreError::InvalidKey);
        }
        let mut view = vec![
            "release".to_owned(),
            "view".to_owned(),
            tag.to_owned(),
            "--json".to_owned(),
            "isDraft".to_owned(),
        ];
        view.extend(self.repo_args());
        let output = self.run(&view)?;
        if output.status.success() {
            // Reuse an existing draft; refuse a published release outright.
            let text = String::from_utf8_lossy(&output.stdout);
            return if text.contains("\"isDraft\":true") {
                Ok(())
            } else {
                Err(StoreError::NotDraft)
            };
        }
        let mut create = draft_create_args(tag);
        create.extend(self.repo_args());
        if self.run(&create)?.status.success() {
            Ok(())
        } else {
            Err(StoreError::Io)
        }
    }

    fn get(&self, tag: &str, name: &str) -> Result<Option<Vec<u8>>, StoreError> {
        if !is_contained_name(tag) || !is_contained_name(name) {
            return Err(StoreError::InvalidKey);
        }
        std::fs::create_dir_all(&self.workspace).map_err(|_| StoreError::Io)?;
        let path = self.workspace.join(name);
        let _ = std::fs::remove_file(&path);
        let mut args = vec![
            "release".to_owned(),
            "download".to_owned(),
            tag.to_owned(),
            "--pattern".to_owned(),
            name.to_owned(),
            "--dir".to_owned(),
            self.workspace.to_string_lossy().into_owned(),
        ];
        args.extend(self.repo_args());
        let output = self.run(&args)?;
        if !output.status.success() {
            return Ok(None);
        }
        match std::fs::read(&path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(StoreError::Io),
        }
    }

    fn upload_new(&self, tag: &str, name: &str, bytes: &[u8]) -> Result<(), StoreError> {
        if !is_contained_name(tag) || !is_contained_name(name) {
            return Err(StoreError::InvalidKey);
        }
        std::fs::create_dir_all(&self.workspace).map_err(|_| StoreError::Io)?;
        let path = self.workspace.join(name);
        std::fs::write(&path, bytes).map_err(|_| StoreError::Io)?;
        let mut args = vec![
            "release".to_owned(),
            "upload".to_owned(),
            tag.to_owned(),
            path.to_string_lossy().into_owned(),
        ];
        args.extend(self.repo_args());
        let output = self.run(&args)?;
        if output.status.success() {
            let _ = std::fs::remove_file(&path);
            return Ok(());
        }
        let message = String::from_utf8_lossy(&output.stderr).to_ascii_lowercase();
        if message.contains("already exists") {
            Err(StoreError::KeyExists)
        } else {
            Err(StoreError::Io)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-0013-R32: the automation creates a draft, never a published release.
    #[test]
    fn publish_job_creates_a_draft_release() {
        let args = draft_create_args("assets-stable-2026.12.01");
        assert!(args.contains(&"--draft".to_owned()));
        assert!(args.contains(&"assets-stable-2026.12.01".to_owned()));
        assert!(!args.contains(&"--latest".to_owned()));
    }
}
