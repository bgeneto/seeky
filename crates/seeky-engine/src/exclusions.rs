//! What the user excludes from the index (ADR-0101, SPEC-0007-R69).
//!
//! Patterns are globs over the path below an added folder. They are parsed
//! once per change of the list and matched without backtracking over more than
//! one wildcard, so no pattern can make a scan slow.

use crate::indexer::{is_ignored_name, relative_rel_path, relative_segments};
use seeky_core::Root;
use seeky_store::{ReadSnapshot, SavedList, Store, WriteCommand};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use unicode_normalization::{UnicodeNormalization, is_nfc};

/// The setting that holds the patterns, as a JSON array.
pub(crate) const PATTERNS_KEY: &str = "index.exclude_patterns";
/// `1` from the save of a list until its files have left the index, so that an
/// interrupted change is finished after the next open.
pub(crate) const SWEEP_KEY: &str = "index.exclusions_sweep_pending";

/// What is excluded below one added folder.
///
/// Every way into the index asks this one value, so a rule cannot be missing
/// in one of them.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct RootExclusions {
    patterns: Arc<PatternSet>,
    /// The segments of each excluded subfolder, as [`fold_folder`] gives them.
    subfolders: Vec<Vec<String>>,
    /// The added folder is a whole drive, whose temporary folder is left out
    /// (SPEC-0007-R71).
    whole_drive: bool,
    /// A saved list cannot be read, so nothing new is taken in and nothing is
    /// removed (SPEC-0007-R70).
    blocked: bool,
}

impl RootExclusions {
    /// Whether the entry, or a folder above it, is excluded. `rel_path` is
    /// below the added folder, with `/`.
    pub(crate) fn excludes(&self, rel_path: &str, is_dir: bool) -> bool {
        rel_path.split('/').any(is_ignored_name)
            || self.is_in_drive_temp(rel_path, is_dir)
            || self.user_excludes(rel_path, is_dir)
    }

    /// [`Self::excludes`] for a walk, which never enters an excluded folder:
    /// only the last name still has to pass the name rules.
    pub(crate) fn excludes_found(&self, rel_path: &str, is_dir: bool) -> bool {
        is_ignored_name(rel_path.rsplit('/').next().unwrap_or(rel_path))
            || self.is_in_drive_temp(rel_path, is_dir)
            || self.user_excludes(rel_path, is_dir)
    }

    /// [`Self::excludes`] for a path that the system reported.
    pub(crate) fn excludes_path(&self, root: &Path, path: &Path, is_dir: bool) -> bool {
        // A path outside the folder keeps its whole form and passes the name
        // rules only by itself.
        self.excludes(relative_rel_path(root, path).as_str(), is_dir)
    }

    /// Whether a list that cannot be read stops this folder.
    pub(crate) fn blocked(&self) -> bool {
        self.blocked
    }

    /// Programs write all day to a `Temp` or `tmp` folder directly on a drive.
    /// A deeper one, or a file of that name, may be the user's own.
    fn is_in_drive_temp(&self, rel_path: &str, is_dir: bool) -> bool {
        if !self.whole_drive {
            return false;
        }
        let (top, is_folder) = match rel_path.split_once('/') {
            Some((top, _)) => (top, true),
            None => (rel_path, is_dir),
        };
        is_folder
            && ["temp", "tmp"]
                .iter()
                .any(|name| top.eq_ignore_ascii_case(name))
    }

    fn user_excludes(&self, rel_path: &str, is_dir: bool) -> bool {
        self.is_below_subfolder(rel_path)
            || (!self.patterns.is_empty()
                && self
                    .patterns
                    .matches(&fold(rel_path).split('/').collect::<Vec<_>>(), is_dir))
    }

    fn is_below_subfolder(&self, rel_path: &str) -> bool {
        if self.subfolders.is_empty() {
            return false;
        }
        let path = fold_folder(rel_path);
        self.subfolders.iter().any(|subfolder| {
            let mut names = path.split('/');
            subfolder.iter().all(|name| names.next() == Some(name))
        })
    }
}

/// The exclusions of every added folder. Replaced as a whole, so one check
/// never sees half a change.
#[derive(Debug, Default)]
pub(crate) struct ExclusionSet {
    roots: HashMap<String, Arc<RootExclusions>>,
    /// For a folder that the set does not know: the patterns hold for it too.
    shared: Arc<RootExclusions>,
}

impl ExclusionSet {
    pub(crate) fn root(&self, root_id: &str) -> Arc<RootExclusions> {
        Arc::clone(self.roots.get(root_id).unwrap_or(&self.shared))
    }
}

/// The lists as they are saved.
#[derive(Clone, Debug)]
pub(crate) struct SavedExclusions {
    pub(crate) patterns: SavedList,
    pub(crate) roots: Vec<SavedRoot>,
}

#[derive(Clone, Debug)]
pub(crate) struct SavedRoot {
    pub(crate) root: Root,
    pub(crate) subfolders: SavedList,
}

impl SavedRoot {
    fn entries_mut(&mut self) -> Result<&mut Vec<String>, ChangeError> {
        match &mut self.subfolders {
            SavedList::Entries(entries) => Ok(entries),
            SavedList::Unreadable => Err(ChangeError::Unreadable),
        }
    }
}

/// Why a change cannot be looked at. A refusal is not one: it is an answer.
#[derive(Debug)]
pub(crate) enum ChangeError {
    /// No added folder has the id.
    UnknownFolder,
    /// The list to change cannot be read; it has to be started anew.
    Unreadable,
    /// The subfolder cannot be looked up on the disk.
    Io(std::io::Error),
    Store(seeky_store::StoreError),
}

impl From<seeky_store::StoreError> for ChangeError {
    fn from(error: seeky_store::StoreError) -> Self {
        Self::Store(error)
    }
}

/// The path of `picked` below `root`, or why it cannot be excluded there.
fn subfolder_of(
    root: &Path,
    picked: &Path,
) -> Result<Result<String, RefusedExclusion>, ChangeError> {
    let folder = std::fs::canonicalize(picked).map_err(ChangeError::Io)?;
    let reason = match relative_segments(root, &folder) {
        None => ExclusionRefusal::OutsideFolder,
        Some(names) if names.is_empty() => ExclusionRefusal::FolderItself,
        Some(names) => return Ok(Ok(names.join("/"))),
    };
    Ok(Err(RefusedExclusion {
        text: picked.to_string_lossy().into_owned(),
        reason,
    }))
}

/// Whether `new` lets something in that `old` kept out.
fn loosened(old: &SavedList, new: &SavedList) -> bool {
    match (old, new) {
        (SavedList::Unreadable, SavedList::Entries(_)) => true,
        (SavedList::Entries(old), SavedList::Entries(new)) => {
            old.iter().any(|entry| !new.contains(entry))
        }
        (_, SavedList::Unreadable) => false,
    }
}

impl SavedExclusions {
    pub(crate) fn read(snapshot: &ReadSnapshot) -> seeky_store::Result<Self> {
        let patterns = SavedList::from_saved(snapshot.get_setting(PATTERNS_KEY)?.as_deref());
        let mut lists: HashMap<String, SavedList> =
            snapshot.root_exclusions()?.into_iter().collect();
        let roots = snapshot
            .list_roots()?
            .into_iter()
            .map(|root| SavedRoot {
                subfolders: checked_subfolders(
                    lists
                        .remove(&root.id)
                        .unwrap_or(SavedList::Entries(Vec::new())),
                ),
                root,
            })
            .collect();
        Ok(Self {
            patterns: checked_patterns(patterns),
            roots,
        })
    }

    /// The lists for the interface.
    pub(crate) fn view(&self) -> Exclusions {
        let entries = |list: &SavedList| match list {
            SavedList::Entries(entries) => (entries.clone(), false),
            SavedList::Unreadable => (Vec::new(), true),
        };
        let (patterns, patterns_unreadable) = entries(&self.patterns);
        Exclusions {
            patterns,
            patterns_unreadable,
            folders: self
                .roots
                .iter()
                .map(|saved| {
                    let (subfolders, unreadable) = entries(&saved.subfolders);
                    FolderExclusions {
                        root_id: saved.root.id.clone(),
                        subfolders,
                        unreadable,
                    }
                })
                .collect(),
        }
    }

    /// These lists after `change`, or what is refused of it.
    pub(crate) fn changed(
        &self,
        change: &ExclusionChange,
    ) -> Result<Result<Self, Vec<RefusedExclusion>>, ChangeError> {
        let mut next = self.clone();
        match change {
            ExclusionChange::Patterns { patterns } => {
                let patterns = clean_patterns(patterns);
                if let Err(refused) = PatternSet::parse(&patterns) {
                    return Ok(Err(refused));
                }
                next.patterns = SavedList::Entries(patterns);
            }
            ExclusionChange::AddSubfolder { root_id, path } => {
                let saved = next.root_mut(root_id)?;
                let subfolder = match subfolder_of(Path::new(&saved.root.path), path)? {
                    Ok(subfolder) => subfolder,
                    Err(refused) => return Ok(Err(vec![refused])),
                };
                let subfolders = saved.entries_mut()?;
                if !subfolders
                    .iter()
                    .any(|known| fold_folder(known) == fold_folder(&subfolder))
                {
                    subfolders.push(subfolder);
                }
            }
            ExclusionChange::RemoveSubfolder { root_id, subfolder } => next
                .root_mut(root_id)?
                .entries_mut()?
                .retain(|known| known != subfolder),
            ExclusionChange::ClearSubfolders { root_id } => {
                next.root_mut(root_id)?.subfolders = SavedList::Entries(Vec::new());
            }
        }
        Ok(Ok(next))
    }

    /// Whether one of the lists cannot be read.
    pub(crate) fn is_unreadable(&self) -> bool {
        self.patterns == SavedList::Unreadable
            || self
                .roots
                .iter()
                .any(|saved| saved.subfolders == SavedList::Unreadable)
    }

    fn root_mut(&mut self, root_id: &str) -> Result<&mut SavedRoot, ChangeError> {
        self.roots
            .iter_mut()
            .find(|saved| saved.root.id == root_id)
            .ok_or(ChangeError::UnknownFolder)
    }

    /// The folders that `next` lets files into that these lists kept out: the
    /// disk has to be read again for them.
    pub(crate) fn loosened_in(&self, next: &Self) -> Vec<String> {
        let patterns = loosened(&self.patterns, &next.patterns);
        self.roots
            .iter()
            .zip(&next.roots)
            .filter(|(old, new)| patterns || loosened(&old.subfolders, &new.subfolders))
            .map(|(old, _)| old.root.id.clone())
            .collect()
    }

    /// The writes that turn these saved lists into `next`.
    pub(crate) fn writes(&self, next: &Self) -> Vec<WriteCommand> {
        let mut writes = Vec::new();
        if let SavedList::Entries(patterns) = &next.patterns
            && self.patterns != next.patterns
        {
            writes.push(WriteCommand::Settings(vec![(
                PATTERNS_KEY.to_owned(),
                SavedList::to_saved(patterns),
            )]));
        }
        for (old, new) in self.roots.iter().zip(&next.roots) {
            if let SavedList::Entries(subfolders) = &new.subfolders
                && old.subfolders != new.subfolders
            {
                writes.push(WriteCommand::SetRootExclusions {
                    id: new.root.id.clone(),
                    subfolders: subfolders.clone(),
                });
            }
        }
        writes
    }

    /// Count the indexed files that `next` takes out, from their stored paths.
    pub(crate) fn preview(
        &self,
        next: &Self,
        snapshot: &ReadSnapshot,
    ) -> seeky_store::Result<ExclusionPreview> {
        let (before, after) = (self.compile(), next.compile());
        let mut preview = ExclusionPreview::default();
        for saved in &next.roots {
            let (before, after) = (before.root(&saved.root.id), after.root(&saved.root.id));
            // Nothing leaves a folder whose other list still cannot be read.
            if before == after || after.blocked() {
                continue;
            }
            for path in snapshot.file_rel_paths(&saved.root.id)? {
                // What a blocked folder already leaves out was not removed yet.
                let was_out = !before.blocked() && before.excludes(&path, false);
                if was_out || !after.excludes(&path, false) {
                    continue;
                }
                preview.files += 1;
                if preview.examples.len() < MAX_EXAMPLES {
                    let mut example = PathBuf::from(&saved.root.path);
                    example.extend(path.split('/'));
                    preview.examples.push(example);
                }
            }
        }
        Ok(preview)
    }

    /// The rules that these lists make.
    pub(crate) fn compile(&self) -> ExclusionSet {
        let patterns = match &self.patterns {
            SavedList::Entries(texts) => PatternSet::parse(texts).ok(),
            SavedList::Unreadable => None,
        };
        let shared = RootExclusions {
            blocked: patterns.is_none(),
            patterns: Arc::new(patterns.unwrap_or_default()),
            subfolders: Vec::new(),
            whole_drive: false,
        };
        let roots = self
            .roots
            .iter()
            .map(|saved| {
                let mut rules = shared.clone();
                rules.whole_drive = Path::new(&saved.root.path).parent().is_none();
                match &saved.subfolders {
                    SavedList::Entries(paths) => {
                        rules.subfolders = paths
                            .iter()
                            .map(|path| fold_folder(path).split('/').map(str::to_owned).collect())
                            .collect();
                    }
                    SavedList::Unreadable => rules.blocked = true,
                }
                (saved.root.id.clone(), Arc::new(rules))
            })
            .collect();
        ExclusionSet {
            roots,
            shared: Arc::new(shared),
        }
    }
}

/// A saved list that breaks the rules says nothing about what the user wanted,
/// so it counts as unreadable.
fn checked_patterns(saved: SavedList) -> SavedList {
    match &saved {
        SavedList::Entries(texts) if PatternSet::parse(texts).is_err() => SavedList::Unreadable,
        _ => saved,
    }
}

fn checked_subfolders(saved: SavedList) -> SavedList {
    match &saved {
        SavedList::Entries(paths) if !paths.iter().all(|path| is_subfolder(path)) => {
            SavedList::Unreadable
        }
        _ => saved,
    }
}

/// Whether the text is the path of a folder below the added one. Outside
/// Windows a name may contain `\`.
fn is_subfolder(path: &str) -> bool {
    path.split('/')
        .all(|name| !matches!(name, "" | "." | "..") && !(cfg!(windows) && name.contains('\\')))
}

/// The form in which subfolders are compared: names that differ only in case
/// are one folder on Windows and macOS, and two on Linux.
fn fold_folder(path: &str) -> String {
    if cfg!(any(windows, target_os = "macos")) {
        fold(path)
    } else {
        path.to_owned()
    }
}

/// The set in force, shared by the scan, the watcher, and the lanes.
#[derive(Clone, Debug, Default)]
pub(crate) struct LiveExclusions {
    current: Arc<RwLock<Arc<ExclusionSet>>>,
    /// Keeps the saved lists and the set in force in one order.
    changing: Arc<Mutex<()>>,
}

impl LiveExclusions {
    pub(crate) fn current(&self) -> Arc<ExclusionSet> {
        Arc::clone(&self.current.read().unwrap_or_else(PoisonError::into_inner))
    }

    pub(crate) fn root(&self, root_id: &str) -> Arc<RootExclusions> {
        self.current().root(root_id)
    }

    /// Keep others from changing the lists or the set meanwhile.
    pub(crate) fn lock(&self) -> MutexGuard<'_, ()> {
        self.changing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Put the set in force; the caller holds [`Self::lock`].
    pub(crate) fn publish(&self, set: ExclusionSet) {
        *self.current.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(set);
    }

    /// Read the saved lists again, after a folder was added or removed.
    pub(crate) fn reload(&self, store: &Store) -> seeky_store::Result<SavedExclusions> {
        let _changing = self.lock();
        let saved = SavedExclusions::read(&store.read()?)?;
        self.publish(saved.compile());
        Ok(saved)
    }
}

/// The most patterns one list may have.
pub(crate) const MAX_PATTERNS: usize = 200;
/// The most characters one pattern may have.
pub(crate) const MAX_PATTERN_CHARS: usize = 256;

/// Why an exclusion is refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExclusionRefusal {
    /// The pattern has no letter and no digit, so it would exclude nearly
    /// everything.
    NoLetterOrDigit,
    /// The pattern has a `..` segment.
    ParentFolder,
    /// The pattern names a drive or a network path.
    Absolute,
    /// The pattern is longer than 256 characters.
    TooLong,
    /// The list has more than 200 patterns.
    TooMany,
    /// The subfolder is not inside the added folder.
    OutsideFolder,
    /// The subfolder is the added folder itself.
    FolderItself,
}

/// The exclusions as they are saved, for the interface.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Exclusions {
    /// The patterns for all folders, one per line of the setting.
    pub patterns: Vec<String>,
    /// The saved patterns cannot be read; `patterns` is empty then.
    pub patterns_unreadable: bool,
    /// Every added folder, with or without excluded subfolders.
    pub folders: Vec<FolderExclusions>,
}

/// The excluded subfolders of one added folder.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct FolderExclusions {
    /// The added folder.
    pub root_id: String,
    /// Paths below it, with `/`.
    pub subfolders: Vec<String>,
    /// The saved list cannot be read; `subfolders` is empty then.
    pub unreadable: bool,
}

/// One change of the exclusions.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ExclusionChange {
    /// Replace the patterns for all folders.
    Patterns {
        /// One pattern per entry; empty lines and spaces around are dropped.
        patterns: Vec<String>,
    },
    /// Exclude a subfolder.
    AddSubfolder {
        /// The added folder.
        root_id: String,
        /// The absolute path of the subfolder, as the folder picker gives it.
        path: PathBuf,
    },
    /// Take a subfolder back.
    RemoveSubfolder {
        /// The added folder.
        root_id: String,
        /// The entry as [`FolderExclusions::subfolders`] has it.
        subfolder: String,
    },
    /// Start a new, empty list for a folder, such as one that is unreadable.
    ClearSubfolders {
        /// The added folder.
        root_id: String,
    },
}

/// What a change would do (SPEC-0007-R70).
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
pub struct ExclusionPreview {
    /// How many indexed files would leave the index.
    pub files: usize,
    /// The first of them, as absolute paths; at most ten.
    pub examples: Vec<PathBuf>,
    /// What is refused; nothing of the change can be saved then.
    pub refused: Vec<RefusedExclusion>,
}

/// The outcome of a change.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ExclusionsSaved {
    /// What was refused; empty when the change is saved.
    pub refused: Vec<RefusedExclusion>,
    /// The lists as they are now.
    pub exclusions: Exclusions,
}

/// The most paths that [`ExclusionPreview::examples`] has.
const MAX_EXAMPLES: usize = 10;

/// One refused exclusion and its reason.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct RefusedExclusion {
    /// The text as the user gave it, without surrounding spaces.
    pub text: String,
    /// Why it is refused.
    pub reason: ExclusionRefusal,
}

/// One path segment of a pattern, in folded form.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Segment {
    Literal(String),
    /// Holds at least one `*` or `?`.
    Wild(String),
}

impl Segment {
    fn matches(&self, name: &str) -> bool {
        match self {
            Self::Literal(literal) => literal == name,
            Self::Wild(glob) => glob_matches(glob, name),
        }
    }
}

/// A pattern that is more than one plain name.
#[derive(Clone, Debug, Eq, PartialEq)]
struct PathPattern {
    /// The first group starts at the added folder.
    anchored: bool,
    /// Only a folder matches, with everything in it.
    folders_only: bool,
    /// Runs of segments; any number of path segments lies between two runs.
    groups: Vec<Vec<Segment>>,
}

impl PathPattern {
    /// Whether the pattern matches the entry or a folder above it.
    ///
    /// Every group takes its first possible place, which leaves the most room
    /// for the next one. The end is therefore the earliest possible, and an
    /// end before the entry itself is a folder above it.
    fn matches(&self, path: &[&str], is_dir: bool) -> bool {
        let mut next = 0;
        for (index, group) in self.groups.iter().enumerate() {
            let fits = |start: usize| {
                path.get(start..start + group.len()).is_some_and(|names| {
                    group
                        .iter()
                        .zip(names)
                        .all(|(segment, name)| segment.matches(name))
                })
            };
            let start = if index == 0 && self.anchored {
                fits(0).then_some(0)
            } else {
                (next..path.len()).find(|start| fits(*start))
            };
            let Some(start) = start else {
                return false;
            };
            next = start + group.len();
        }
        next < path.len() || !self.folders_only || is_dir
    }
}

/// The parsed list of patterns.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct PatternSet {
    /// Plain names, looked up instead of compared one by one.
    names: HashSet<String>,
    /// Plain names that only match a folder.
    folder_names: HashSet<String>,
    paths: Vec<PathPattern>,
}

impl PatternSet {
    /// Parse a list; every refused pattern is reported.
    pub(crate) fn parse(patterns: &[String]) -> Result<Self, Vec<RefusedExclusion>> {
        let mut set = Self::default();
        let mut refused = Vec::new();
        for (index, text) in clean_patterns(patterns).iter().enumerate() {
            let parsed = if index < MAX_PATTERNS {
                parse_pattern(text)
            } else {
                Err(ExclusionRefusal::TooMany)
            };
            match parsed {
                Ok(pattern) => set.add(pattern),
                Err(reason) => {
                    refused.push(RefusedExclusion {
                        text: text.clone(),
                        reason,
                    });
                    if reason == ExclusionRefusal::TooMany {
                        break;
                    }
                }
            }
        }
        if refused.is_empty() {
            Ok(set)
        } else {
            Err(refused)
        }
    }

    fn add(&mut self, pattern: PathPattern) {
        if !pattern.anchored
            && let [group] = pattern.groups.as_slice()
            && let [Segment::Literal(name)] = group.as_slice()
        {
            if pattern.folders_only {
                self.folder_names.insert(name.clone());
            } else {
                self.names.insert(name.clone());
            }
            return;
        }
        self.paths.push(pattern);
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.names.is_empty() && self.folder_names.is_empty() && self.paths.is_empty()
    }

    /// Whether a pattern matches the entry or a folder above it. `path` holds
    /// the folded segments below the added folder.
    pub(crate) fn matches(&self, path: &[&str], is_dir: bool) -> bool {
        let folders = if is_dir {
            path
        } else {
            &path[..path.len().saturating_sub(1)]
        };
        (!self.names.is_empty() && path.iter().any(|name| self.names.contains(*name)))
            || (!self.folder_names.is_empty()
                && folders.iter().any(|name| self.folder_names.contains(*name)))
            || self
                .paths
                .iter()
                .any(|pattern| pattern.matches(path, is_dir))
    }
}

/// The list without surrounding spaces, empty lines, and repeated lines.
pub(crate) fn clean_patterns(patterns: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    patterns
        .iter()
        .map(|pattern| pattern.trim())
        .filter(|pattern| !pattern.is_empty() && seen.insert(*pattern))
        .map(str::to_owned)
        .collect()
}

/// The form in which paths and patterns are compared.
pub(crate) fn fold(text: &str) -> String {
    if text.is_ascii() {
        text.to_ascii_lowercase()
    } else {
        let lower = if is_nfc(text) {
            text.to_lowercase()
        } else {
            text.nfc().collect::<String>().to_lowercase()
        };
        // A capital sigma becomes one or the other by its place in the word,
        // which differs between a pattern and the name that it is for.
        lower.replace('ς', "σ")
    }
}

fn parse_pattern(text: &str) -> Result<PathPattern, ExclusionRefusal> {
    if text.chars().count() > MAX_PATTERN_CHARS {
        return Err(ExclusionRefusal::TooLong);
    }
    let folded = fold(text).replace('\\', "/");
    let bytes = folded.as_bytes();
    if folded.starts_with("//")
        || (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
    {
        return Err(ExclusionRefusal::Absolute);
    }
    let mut names: Vec<&str> = folded
        .split('/')
        .filter(|name| !matches!(*name, "" | "."))
        .collect();
    if names.contains(&"..") {
        return Err(ExclusionRefusal::ParentFolder);
    }
    if !folded.chars().any(char::is_alphanumeric) {
        return Err(ExclusionRefusal::NoLetterOrDigit);
    }
    let mut anchored = folded.starts_with('/');
    let mut folders_only = folded.ends_with('/');
    // `name/*` and `name/**` are the content of the folder.
    if names.last() == Some(&"**") || (names.last() == Some(&"*") && !folders_only) {
        names.pop();
        folders_only = true;
    }
    // `*/name` and `**/name` are the name at any depth.
    if names.first() == Some(&"**") || (names.first() == Some(&"*") && !anchored) {
        names.remove(0);
        anchored = false;
    }
    let groups = names
        .split(|name| *name == "**")
        .filter(|group| !group.is_empty())
        .map(|group| {
            group
                .iter()
                .map(|name| {
                    if name.contains(['*', '?']) {
                        Segment::Wild((*name).to_owned())
                    } else {
                        Segment::Literal((*name).to_owned())
                    }
                })
                .collect()
        })
        .collect();
    Ok(PathPattern {
        anchored,
        folders_only,
        groups,
    })
}

/// Match one segment. Only the last `*` is ever tried again, so the cost is at
/// most the product of the two lengths.
fn glob_matches(glob: &str, name: &str) -> bool {
    let (mut glob, mut name) = (glob, name);
    let mut retry: Option<(&str, &str)> = None;
    loop {
        if let Some(rest) = glob.strip_prefix('*') {
            if rest.is_empty() {
                return true;
            }
            retry = Some((rest, name));
            glob = rest;
            continue;
        }
        let (mut wanted, mut found) = (glob.chars(), name.chars());
        match (wanted.next(), found.next()) {
            (None, None) => return true,
            (Some(want), Some(have)) if want == '?' || want == have => {
                glob = wanted.as_str();
                name = found.as_str();
            }
            _ => {
                let Some((after, from)) = retry else {
                    return false;
                };
                let mut rest = from.chars();
                if rest.next().is_none() {
                    return false;
                }
                retry = Some((after, rest.as_str()));
                glob = after;
                name = rest.as_str();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn parse(patterns: &[&str]) -> Result<PatternSet, Vec<RefusedExclusion>> {
        let patterns: Vec<String> = patterns.iter().map(|text| (*text).to_owned()).collect();
        PatternSet::parse(&patterns)
    }

    fn excludes(set: &PatternSet, path: &str, is_dir: bool) -> bool {
        let path = fold(path);
        set.matches(&path.split('/').collect::<Vec<_>>(), is_dir)
    }

    fn matches(pattern: &str, path: &str, is_dir: bool) -> bool {
        excludes(&parse(&[pattern]).expect("a valid pattern"), path, is_dir)
    }

    // SPEC-0007-R69: one block per row of the table in the plan.
    #[test]
    fn each_documented_pattern_matches_as_documented() {
        // (pattern, excluded files, files that stay)
        let rows: &[(&str, &[&str], &[&str])] = &[
            (
                "thumbs.db",
                &["thumbs.db", "a/b/thumbs.db", "a/thumbs.db/inside.txt"],
                &["thumbs.db.txt", "my thumbs.db"],
            ),
            (
                ".venv",
                &[".venv", ".venv/lib/a.py", "p/.venv/a.py"],
                &["venv2/a.py", ".venv2/a.py"],
            ),
            (
                ".venv/",
                &[".venv/lib/a.py", "p/.venv/a.py"],
                &[".venv", "p/.venv"],
            ),
            (
                "*draft*",
                &["draft.txt", "a/my draft 2.txt", "a/old drafts/x.txt"],
                &["dra/ft.txt"],
            ),
            (
                "*/thumbs.db",
                &["thumbs.db", "a/thumbs.db", "a/b/thumbs.db"],
                &["a/thumbs.dbx"],
            ),
            (
                "*/.kilo/*",
                &[".kilo/a.md", "p/.kilo/rules/a.md"],
                &[".kilo", "p/kilo/a.md"],
            ),
            (
                "/Temp/",
                &["Temp/a.txt", "Temp/b/c.txt"],
                &["Temp", "a/Temp/b.txt", "Temporary/a.txt"],
            ),
            (
                "docs/old/",
                &["docs/old/a.txt", "p/docs/old/b/c.txt"],
                &["docs/a.txt", "docs/x/old/a.txt", "p/docs/old"],
            ),
            // The rules under the table.
            ("**/notes", &["notes", "a/notes/b.txt"], &["a/notes2"]),
            ("cache/**", &["a/cache/b/c.txt"], &["a/cache"]),
            ("a/**/z.txt", &["a/z.txt", "x/a/b/c/z.txt"], &["b/z.txt"]),
            ("/a/*/c", &["a/b/c", "a/b/c/d.txt"], &["a/c", "x/a/b/c"]),
            ("a/*.txt", &["x/a/1.txt"], &["a/b/1.txt", "a/1.md"]),
            (
                "file?.md",
                &["file1.md", "a/fileé.md"],
                &["file.md", "file12.md"],
            ),
        ];
        for (pattern, excluded, kept) in rows {
            for path in *excluded {
                assert!(matches(pattern, path, false), "{pattern} excludes {path}");
            }
            for path in *kept {
                assert!(!matches(pattern, path, false), "{pattern} keeps {path}");
            }
        }
        // A folder pattern matches the folder itself, so a walk skips it.
        for (pattern, folder) in [
            (".venv/", "p/.venv"),
            ("*/.kilo/*", ".kilo"),
            ("/Temp/", "Temp"),
            ("docs/old/", "docs/old"),
        ] {
            assert!(matches(pattern, folder, true), "{pattern} skips {folder}");
        }
    }

    // SPEC-0007-R69
    #[test]
    fn separators_and_case_do_not_matter() {
        assert!(matches("DOCS\\Old\\", "docs/OLD/a.txt", false));
        assert!(matches("\\temp\\", "TEMP/a.txt", false));
        assert!(matches("*ΟΔΟΣ*", "ΟΔΟΣ.txt", false));
        assert!(matches("ORÇAMENTO*", "a/Orçamento 2026.xlsx", false));
        // The same name in composed and decomposed form.
        assert!(matches("orc\u{327}amento.txt", "or\u{e7}amento.txt", false));
        let spaced = parse(&["  thumbs.db  ", "", "   ", "thumbs.db"]).expect("valid");
        assert_eq!(spaced, parse(&["thumbs.db"]).expect("valid"));
        assert!(parse(&["", "  "]).expect("valid").is_empty());
        assert!(matches(".//docs/./old//", "docs/old/a.txt", false));
    }

    // SPEC-0007-R69
    #[test]
    fn patterns_that_exclude_everything_are_refused() {
        use ExclusionRefusal::{Absolute, NoLetterOrDigit, ParentFolder, TooLong, TooMany};
        let long = "a".repeat(MAX_PATTERN_CHARS + 1);
        for (text, reason) in [
            ("*", NoLetterOrDigit),
            ("*.*", NoLetterOrDigit),
            ("/", NoLetterOrDigit),
            ("**/*", NoLetterOrDigit),
            ("?", NoLetterOrDigit),
            ("../secret", ParentFolder),
            ("a\\..\\b", ParentFolder),
            ("C:\\Temp", Absolute),
            ("d:/x", Absolute),
            ("\\\\server\\share", Absolute),
            (long.as_str(), TooLong),
        ] {
            assert_eq!(
                parse(&["fine", text]),
                Err(vec![RefusedExclusion {
                    text: text.to_owned(),
                    reason
                }]),
                "{text}"
            );
        }
        assert!(parse(&[&"é".repeat(MAX_PATTERN_CHARS)]).is_ok());

        let many: Vec<String> = (0..=MAX_PATTERNS).map(|n| format!("name{n}")).collect();
        assert!(PatternSet::parse(&many[..MAX_PATTERNS]).is_ok());
        let refused = PatternSet::parse(&many).expect_err("one too many");
        assert_eq!(refused.len(), 1);
        assert_eq!(refused[0].reason, TooMany);
    }

    fn rules(patterns: SavedList, subfolders: SavedList) -> RootExclusions {
        let root = Root {
            id: "root".to_owned(),
            path: "C:/docs".to_owned(),
            watch_enabled: true,
            documents: 0,
        };
        let saved = SavedExclusions {
            patterns: checked_patterns(patterns),
            roots: vec![SavedRoot {
                root,
                subfolders: checked_subfolders(subfolders),
            }],
        };
        RootExclusions::clone(&saved.compile().root("root"))
    }

    fn list(texts: &[&str]) -> SavedList {
        SavedList::Entries(texts.iter().map(|text| (*text).to_owned()).collect())
    }

    // SPEC-0007-R69
    #[test]
    fn a_subfolder_is_a_literal_path() {
        let rules = rules(list(&[]), list(&["old", "a/b*", "Notes"]));
        for excluded in ["old", "old/x.txt", "a/b*/x.txt", "Notes/deep/x.txt"] {
            assert!(rules.excludes(excluded, false), "{excluded}");
            assert!(rules.excludes_found(excluded, false), "{excluded}");
        }
        for kept in ["older/x.txt", "old.txt", "x/old/y.txt", "a/bc/x.txt", "a"] {
            assert!(!rules.excludes(kept, false), "{kept}");
        }
        let ignores_case = cfg!(any(windows, target_os = "macos"));
        assert_eq!(rules.excludes("notes/x.txt", false), ignores_case);
        // The fixed rules still hold.
        assert!(rules.excludes("kept/.git/config", false));
    }

    // SPEC-0007-R70: a list that breaks the rules says nothing.
    #[test]
    fn a_list_that_breaks_the_rules_blocks_its_folder() {
        for subfolders in [&[""][..], &["a//b"], &["/a"], &["../x"], &["a", "."]] {
            assert!(
                rules(list(&[]), list(subfolders)).blocked(),
                "{subfolders:?}"
            );
        }
        assert!(rules(list(&["*"]), list(&[])).blocked());
        assert!(rules(SavedList::Unreadable, list(&[])).blocked());
        assert!(!rules(list(&["*.tmp"]), list(&["a/b"])).blocked());
    }

    // SPEC-0007-R71
    #[test]
    fn only_a_temp_folder_at_a_drive_root_is_excluded() {
        let rules_of = |path: &str| {
            let root = Root {
                id: "root".to_owned(),
                path: path.to_owned(),
                watch_enabled: true,
                documents: 0,
            };
            let saved = SavedExclusions {
                patterns: list(&[]),
                roots: vec![SavedRoot {
                    root,
                    subfolders: list(&[]),
                }],
            };
            saved.compile().root("root")
        };
        let drives: &[&str] = if cfg!(windows) {
            &["D:\\", "\\\\?\\D:\\"]
        } else {
            &["/"]
        };
        for drive in drives {
            let rules = rules_of(drive);
            for path in ["Temp/a.txt", "tmp/b/c.txt", "TEMP/a.txt"] {
                assert!(rules.excludes(path, false), "{drive} {path}");
                assert!(rules.excludes_found(path, false), "{drive} {path}");
            }
            assert!(rules.excludes("Temp", true) && rules.excludes_found("tmp", true));
            for path in [
                "Temp",
                "tmp",
                "docs/Temp/a.txt",
                "Temporary/a.txt",
                "tmp.txt",
            ] {
                assert!(!rules.excludes(path, false), "{drive} {path}");
            }
        }
        // The folder of that name that the user added, and one inside a folder.
        let folders: &[&str] = if cfg!(windows) {
            &["D:\\Temp", "\\\\?\\D:\\docs"]
        } else {
            &["/tmp", "/home"]
        };
        for folder in folders {
            assert!(!rules_of(folder).excludes("Temp/a.txt", false), "{folder}");
        }
    }

    // Two wildcards that both fit in many places do not multiply the cost.
    #[test]
    fn a_hostile_pattern_ends_quickly() {
        let glob = format!("{}b", "a*".repeat(120));
        assert!(!glob_matches(&glob, &"a".repeat(4_000)));
    }

    proptest! {
        // SPEC-0007-R69
        #[test]
        fn matching_never_panics(
            patterns in proptest::collection::vec("\\PC{0,24}|[a-c*?/\\\\. é]{0,16}", 0..8),
            path in "[a-c./ é€]{0,24}|\\PC{0,24}",
            is_dir: bool,
        ) {
            if let Ok(set) = PatternSet::parse(&patterns) {
                let _ = excludes(&set, &path, is_dir);
            }
        }

        // SPEC-0007-R69
        #[test]
        fn a_folder_match_covers_everything_below(
            pattern in "/?[ab*?]{1,3}(/([ab?*]{1,3}|\\*\\*)){0,3}/?",
            folder in "[ab]{1,3}(/[ab]{1,3}){0,4}",
            below in "[abc]{1,3}(/[abc]{1,3}){0,3}",
            is_dir: bool,
        ) {
            if let Ok(set) = parse(&[&pattern])
                && excludes(&set, &folder, true)
            {
                let path = format!("{folder}/{below}");
                prop_assert!(excludes(&set, &path, is_dir), "{pattern} {path}");
            }
        }

        // The matcher agrees with the plain recursive definition of a glob.
        #[test]
        fn one_segment_matches_like_its_definition(
            glob in "[ab*?é]{0,7}",
            name in "[abé€]{0,9}",
        ) {
            fn slow(glob: &[char], name: &[char]) -> bool {
                match glob.split_first() {
                    None => name.is_empty(),
                    Some(('*', rest)) => (0..=name.len()).any(|skip| slow(rest, &name[skip..])),
                    Some((want, rest)) => name.split_first().is_some_and(|(have, tail)| {
                        (*want == '?' || want == have) && slow(rest, tail)
                    }),
                }
            }
            let (g, n): (Vec<char>, Vec<char>) = (glob.chars().collect(), name.chars().collect());
            prop_assert_eq!(glob_matches(&glob, &name), slow(&g, &n));
        }
    }

    /// `cargo test --release -p seeky-engine --lib exclusion_matching_microbenchmark -- --ignored --nocapture`
    #[test]
    #[ignore = "release microbenchmark; run explicitly with --release --ignored"]
    #[allow(clippy::print_stdout)]
    fn exclusion_matching_microbenchmark() {
        const PATHS: usize = 100_000;
        let paths: Vec<String> = (0..PATHS)
            .map(|n| {
                format!(
                    "Projects/Client {}/2026/Reports/Quarterly report {n}.docx",
                    n % 97
                )
            })
            .collect();
        let plain: Vec<String> = (0..MAX_PATTERNS).map(|n| format!("name{n}.db")).collect();
        let wild: Vec<String> = (0..MAX_PATTERNS)
            .map(|n| match n % 4 {
                0 => format!("*draft{n}*"),
                1 => format!("*/folder{n}/*"),
                2 => format!("/top{n}/"),
                _ => format!("a{n}/b{n}/"),
            })
            .collect();
        for (label, patterns) in [
            ("none", Vec::new()),
            ("200 names", plain),
            ("200 mixed", wild),
        ] {
            let set = PatternSet::parse(&patterns).expect("valid");
            let started = std::time::Instant::now();
            let mut excluded = 0_usize;
            for path in &paths {
                excluded += usize::from(!set.is_empty() && excludes(&set, path, false));
            }
            let each = started.elapsed().as_nanos() / PATHS as u128;
            println!("{label}: {each} ns per path, {excluded} excluded");
        }
    }
}
