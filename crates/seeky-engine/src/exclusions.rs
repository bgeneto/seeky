//! What the user excludes from the index (ADR-0101, SPEC-0007-R69).
//!
//! Patterns are globs over the path below an added folder. They are parsed
//! once per change of the list and matched without backtracking over more than
//! one wildcard, so no pattern can make a scan slow.

#![cfg_attr(
    not(test),
    expect(dead_code, reason = "used from step S2.2 of the plan")
)]

use crate::indexer::{is_ignored_name, relative_rel_path};
use serde::Serialize;
use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, PoisonError, RwLock};
use unicode_normalization::{UnicodeNormalization, is_nfc};

/// What is excluded below one added folder.
///
/// Every way into the index asks this one value, so a rule cannot be missing
/// in one of them.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct RootExclusions {}

impl RootExclusions {
    /// Whether the entry, or a folder above it, is excluded. `rel_path` is
    /// below the added folder, with `/`.
    pub(crate) fn excludes(&self, rel_path: &str, is_dir: bool) -> bool {
        let _ = is_dir;
        rel_path.split('/').any(is_ignored_name)
    }

    /// [`Self::excludes`] for a walk, which never enters an excluded folder:
    /// only the last name still has to pass the name rules.
    pub(crate) fn excludes_found(&self, rel_path: &str, is_dir: bool) -> bool {
        let _ = is_dir;
        is_ignored_name(rel_path.rsplit('/').next().unwrap_or(rel_path))
    }

    /// [`Self::excludes`] for a path that the system reported.
    pub(crate) fn excludes_path(&self, root: &Path, path: &Path, is_dir: bool) -> bool {
        // A path outside the folder keeps its whole form and passes the name
        // rules only by itself.
        self.excludes(relative_rel_path(root, path).as_str(), is_dir)
    }
}

/// The exclusions of every added folder. Replaced as a whole, so one check
/// never sees half a change.
#[derive(Debug, Default)]
pub(crate) struct ExclusionSet {
    /// For a folder with nothing of its own.
    shared: Arc<RootExclusions>,
}

impl ExclusionSet {
    pub(crate) fn root(&self, root_id: &str) -> Arc<RootExclusions> {
        let _ = root_id;
        Arc::clone(&self.shared)
    }
}

/// The set in force, shared by the scan, the watcher, and the lanes.
#[derive(Clone, Debug, Default)]
pub(crate) struct LiveExclusions(Arc<RwLock<Arc<ExclusionSet>>>);

impl LiveExclusions {
    pub(crate) fn current(&self) -> Arc<ExclusionSet> {
        Arc::clone(&self.0.read().unwrap_or_else(PoisonError::into_inner))
    }

    pub(crate) fn root(&self, root_id: &str) -> Arc<RootExclusions> {
        self.current().root(root_id)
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
}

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
    } else if is_nfc(text) {
        text.to_lowercase()
    } else {
        text.nfc().collect::<String>().to_lowercase()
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
