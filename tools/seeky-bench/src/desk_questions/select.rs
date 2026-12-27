//! Which candidates there are, which of them become questions, and how long
//! each question is.

use super::census::{self, Census, Language};
use super::kinds::{Draft, View};
use super::words::{self, mix};
use super::{DeskFile, DeskQuestion, FileKind, query_words};
use seeky_eval::QueryKind;
use sha2::{Digest, Sha256};
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};

/// Questions of one family, over all kinds.
const PER_FAMILY: u8 = 3;
/// A name that more families than this have (`index`, `README`) points to none
/// of them.
const MOST_FAMILIES_OF_A_NAME: usize = 10;
/// The share of the questions with 1, 2, 3, 4, and 5 or more words
/// (SPEC-0004 §5.4), in percent.
const LENGTHS: [usize; 5] = [9, 23, 25, 23, 20];
/// Portuguese and English get at least this share each, in percent.
const LEAST_LANGUAGE_SHARE: usize = 30;

/// A way to make questions. The two halves of `quotes_and_minus` and of
/// `other_languages` are apart.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
enum Way {
    Name,
    NoText,
    NameAndDetail,
    Title,
    TitleAndDetail,
    Folder,
    Copies,
    Content,
    Scan,
    OtherTitle,
    OtherText,
    NumberSwapped,
    FunctionWords,
    Data,
    Quotes,
    Minus,
    CodeNumber,
    TypedFilter,
}

impl Way {
    const ALL: [Self; 18] = [
        Self::Name,
        Self::NoText,
        Self::NameAndDetail,
        Self::Title,
        Self::TitleAndDetail,
        Self::Folder,
        Self::Copies,
        Self::Content,
        Self::Scan,
        Self::OtherTitle,
        Self::OtherText,
        Self::NumberSwapped,
        Self::FunctionWords,
        Self::Data,
        Self::Quotes,
        Self::Minus,
        Self::CodeNumber,
        Self::TypedFilter,
    ];

    const fn kind(self) -> QueryKind {
        match self {
            Self::Name => QueryKind::Name,
            Self::NoText => QueryKind::NoText,
            Self::NameAndDetail => QueryKind::NameAndDetail,
            Self::Title => QueryKind::Title,
            Self::TitleAndDetail => QueryKind::TitleAndDetail,
            Self::Folder => QueryKind::Folder,
            Self::Copies => QueryKind::Copies,
            Self::Content => QueryKind::Content,
            Self::Scan => QueryKind::Scan,
            Self::OtherTitle | Self::OtherText => QueryKind::OtherLanguages,
            Self::NumberSwapped => QueryKind::NumberSwapped,
            Self::FunctionWords => QueryKind::FunctionWords,
            Self::Data => QueryKind::Data,
            Self::Quotes | Self::Minus => QueryKind::QuotesAndMinus,
            Self::CodeNumber => QueryKind::CodeNumber,
            Self::TypedFilter => QueryKind::TypedFilter,
        }
    }

    /// Whether the file can be the target of this way, as far as that costs
    /// nothing to see.
    fn suits(self, view: &View<'_, '_>) -> bool {
        let file = view.file;
        let words = view.language.has_known_words();
        match self {
            Self::NoText => !view.has_text(),
            Self::CodeNumber | Self::Copies | Self::Folder => true,
            Self::Name => view.has_text(),
            Self::NameAndDetail | Self::Title | Self::TitleAndDetail | Self::Content => words,
            Self::NumberSwapped | Self::FunctionWords | Self::TypedFilter => words,
            Self::Quotes | Self::Minus => {
                let half = mix(view.seed ^ file.family) >> 32 & 1;
                words && (half == 0) == (self == Self::Quotes)
            }
            Self::Scan => words && file.recognized,
            Self::OtherTitle | Self::OtherText => matches!(view.language, Language::Other(_)),
            Self::Data => words && file.kind == FileKind::Data,
        }
    }

    fn draft(self, view: &View<'_, '_>) -> Option<Draft> {
        match self {
            Self::Name => view.name(),
            Self::NoText => view.no_text(),
            Self::NameAndDetail => view.name_and_detail(),
            Self::Title | Self::OtherTitle => view.title(),
            Self::TitleAndDetail => view.title_and_detail(),
            Self::Folder => view.folder(),
            Self::Copies => view.copies(),
            Self::Content => view.content_words(),
            Self::Scan => view.scan(),
            Self::OtherText => view.other_language(),
            Self::NumberSwapped => view.number_swapped(),
            Self::FunctionWords => view.function_words(),
            Self::Data => view.data(),
            Self::Quotes => view.quotes(),
            Self::Minus => view.minus(),
            Self::CodeNumber => view.code_number(),
            Self::TypedFilter => view.typed_filter(),
        }
    }
}

/// One file as the target of one way, with its wordings.
pub(super) struct Candidate {
    pub(super) number: u32,
    language: Language,
    pub(super) extension: Box<str>,
    family: u64,
    /// The families of the targets, sorted: their files are no rivals.
    pub(super) own: Vec<u64>,
    targets: Vec<u32>,
    pub(super) draft: Draft,
}

impl Candidate {
    /// Words to look for in all files: no file is the target.
    pub(super) fn sought(draft: Draft) -> Self {
        Self {
            number: u32::MAX,
            language: Language::Unknown,
            extension: "".into(),
            family: 0,
            own: Vec::new(),
            targets: Vec::new(),
            draft,
        }
    }

    fn new(census: &Census, view: &View<'_, '_>, draft: Draft) -> Self {
        let file = view.file;
        let mut own = vec![file.family];
        if draft.by_stem
            && let Some(numbers) = census.stems.get(&words::key(file.stem))
        {
            own.extend(
                numbers
                    .iter()
                    .filter_map(|n| Some(census.files.get(n)?.family)),
            );
            own.sort_unstable();
            own.dedup();
        }
        let targets = if draft.rule == super::kinds::Rule::File {
            vec![file.number]
        } else {
            let filtered = draft.rule == super::kinds::Rule::Extension;
            let mut targets: Vec<u32> = own
                .iter()
                .filter_map(|family| census.families.get(family))
                .flatten()
                .copied()
                .filter(|number| {
                    !filtered
                        || census
                            .files
                            .get(number)
                            .is_some_and(|facts| &*facts.extension == file.extension)
                })
                .collect();
            targets.sort_unstable();
            targets
        };
        Self {
            number: file.number,
            language: view.language,
            extension: file.extension.into(),
            family: file.family,
            own,
            targets,
            draft,
        }
    }
}

/// The candidates that come first in the seeded order of each way and language,
/// more than are asked for, since the check drops some.
pub(super) struct Pools<'a> {
    seed: &'a str,
    pub(super) seed_key: u64,
    most: usize,
    /// (rank of the family, family) to the candidate.
    pools: BTreeMap<(Way, Language), BTreeMap<(u64, u64), Candidate>>,
}

/// The place of a family in the order of a kind: SHA-256 of seed, kind, and
/// family.
pub(super) fn rank(seed: &str, kind: &str, family: u64) -> u64 {
    let mut hash = Sha256::new();
    for part in [b"SEEKY-DESK1".as_slice(), seed.as_bytes(), kind.as_bytes()] {
        hash.update(part);
        hash.update([0]);
    }
    hash.update(family.to_string());
    hash.finalize()
        .iter()
        .take(8)
        .fold(0, |rank, byte| rank << 8 | u64::from(*byte))
}

impl<'a> Pools<'a> {
    pub(super) fn new(per_kind: usize, seed: &'a str) -> Self {
        Self {
            seed,
            seed_key: rank(seed, "choices", 0),
            most: per_kind.saturating_mul(4).saturating_add(16),
            pools: BTreeMap::new(),
        }
    }

    pub(super) fn offer(&mut self, census: &Census, file: &DeskFile<'_>) {
        if !file.may_be_asked_about {
            return;
        }
        let view = View::new(file, census, self.seed_key);
        for way in Way::ALL {
            if !way.suits(&view) {
                continue;
            }
            let pool = self.pools.entry((way, view.language)).or_default();
            let at = (
                rank(self.seed, way.kind().as_str(), file.family),
                file.family,
            );
            // Of the copies of a family, the one with the smallest number: the
            // order of the files must not choose.
            let wanted = match pool.get(&at) {
                Some(seen) => file.number < seen.number,
                None => {
                    pool.len() < self.most
                        || pool.last_key_value().is_some_and(|(last, _)| at < *last)
                }
            };
            if wanted
                && let Some(draft) = way.draft(&view)
                && let candidate = Candidate::new(census, &view, draft)
                && candidate.own.len() <= MOST_FAMILIES_OF_A_NAME
            {
                pool.insert(at, candidate);
                if pool.len() > self.most {
                    pool.pop_last();
                }
            }
        }
    }

    /// All candidates, and the pool of each of them.
    pub(super) fn into_candidates(self) -> (Vec<Candidate>, Vec<Origin>) {
        self.pools
            .into_iter()
            .flat_map(|((way, language), pool)| {
                pool.into_iter().map(move |((rank, _), candidate)| {
                    let origin = Origin {
                        way,
                        language,
                        rank,
                    };
                    (candidate, origin)
                })
            })
            .unzip()
    }
}

#[derive(Clone, Copy)]
pub(super) struct Origin {
    way: Way,
    language: Language,
    rank: u64,
}

/// What is taken so far.
#[derive(Default)]
struct Taken {
    families: HashMap<u64, u8>,
    texts: HashSet<String>,
    chosen: Vec<usize>,
    /// A kind is filled in several rounds, which see a candidate again.
    used: HashSet<usize>,
}

impl Taken {
    /// Take candidates, in their order, until `wanted` of them are added.
    fn fill(
        &mut self,
        candidates: &mut [Candidate],
        from: impl IntoIterator<Item = usize>,
        wanted: usize,
    ) -> usize {
        let mut added = 0;
        for at in from {
            if added == wanted {
                break;
            }
            let candidate = &mut candidates[at];
            if self.used.contains(&at) || self.families.get(&candidate.family) >= Some(&PER_FAMILY)
            {
                continue;
            }
            // Every question is distinct: a wording that another one has is
            // dropped, and so is a candidate without another wording.
            for variant in &mut candidate.draft.variants {
                variant.alive &= !self.texts.contains(&variant.text);
            }
            let live = candidate.draft.variants.iter().filter(|v| v.alive);
            if live.clone().next().is_none() {
                continue;
            }
            self.texts.extend(live.map(|v| v.text.clone()));
            *self.families.entry(candidate.family).or_default() += 1;
            self.used.insert(at);
            self.chosen.push(at);
            added += 1;
        }
        added
    }
}

/// The number of questions that each language of a kind should have:
/// Portuguese, English, and no known language.
fn quotas(census: &Census, wanted: usize) -> [(Language, usize); 3] {
    let both = census.portuguese + census.english;
    let all = both + census.unknown;
    let least = (wanted * LEAST_LANGUAGE_SHARE + 50) / 100;
    // Files without a language have their share, but not the part that is
    // kept for Portuguese and English.
    let unknown = (wanted * census.unknown + all / 2)
        .checked_div(all)
        .unwrap_or(0)
        .min(wanted.saturating_sub(2 * least));
    let known = wanted - unknown;
    let portuguese = (known * census.portuguese + both / 2)
        .checked_div(both)
        .unwrap_or(known / 2)
        .clamp(least, known.saturating_sub(least).max(least));
    [
        (Language::Portuguese, portuguese),
        (Language::English, known - portuguese),
        (Language::Unknown, unknown),
    ]
}

/// The languages that a question can be in by its words.
const AT_HOME: [&str; 5] = ["pt", "en", "es", "fr", "de"];

/// The language in which the words of a question are at home: the one whose
/// families have them most. `None` when no family of one of these has a word
/// that the count of common words knows.
fn home_language(census: &Census, text: &str) -> Option<&'static str> {
    let mut best = (0.0, None);
    for tag in AT_HOME {
        let language = census::language_group(Some(tag));
        let sum: f64 = text
            .split_whitespace()
            .filter(|typed| !typed.starts_with("ext:"))
            .flat_map(words::words)
            .map(|word| census.share(words::key(word), language))
            .sum();
        if sum > best.0 {
            best = (sum, Some(tag));
        }
    }
    best.1
}

/// The questions: at most `per_kind` of each kind, the scarce kinds first.
pub(super) fn select(
    census: &Census,
    mut candidates: Vec<Candidate>,
    origins: &[Origin],
    per_kind: usize,
) -> Vec<DeskQuestion> {
    // The candidates with a wording left, in their order.
    let mut alive: BTreeMap<QueryKind, Vec<usize>> = BTreeMap::new();
    for (at, candidate) in candidates.iter().enumerate() {
        if candidate.draft.variants.iter().any(|v| v.alive) {
            alive.entry(origins[at].way.kind()).or_default().push(at);
        }
    }
    let mut kinds: Vec<(QueryKind, Vec<usize>)> = alive.into_iter().collect();
    for (_, list) in &mut kinds {
        list.sort_by_key(|at| (origins[*at].rank, candidates[*at].number, origins[*at].way));
    }
    kinds.sort_by_key(|(kind, list)| (list.len(), *kind));

    let mut taken = Taken::default();
    for (kind, list) in &kinds {
        let before = taken.chosen.len();
        let ways = match kind {
            QueryKind::QuotesAndMinus => Some([Way::Quotes, Way::Minus]),
            QueryKind::OtherLanguages => Some([Way::OtherTitle, Way::OtherText]),
            _ => None,
        };
        let halves: Vec<(Option<Way>, usize)> = match ways {
            Some([first, second]) => vec![
                (Some(first), per_kind.div_ceil(2)),
                (Some(second), per_kind / 2),
            ],
            None => vec![(None, per_kind)],
        };
        for (way, wanted) in halves {
            let of_way = |at: &usize| way.is_none_or(|way| origins[*at].way == way);
            let mut added = 0;
            for (language, quota) in quotas(census, wanted) {
                let from = list
                    .iter()
                    .copied()
                    .filter(|at| of_way(at) && origins[*at].language == language);
                added += taken.fill(&mut candidates, from, quota);
            }
            // A language without enough candidates leaves its places open.
            let rest = list.iter().copied().filter(|at| of_way(at));
            taken.fill(&mut candidates, rest, wanted - added);
        }
        let added = taken.chosen.len() - before;
        taken.fill(&mut candidates, list.iter().copied(), per_kind - added);
    }

    let lengths = lengths(&candidates, origins, &taken.chosen);
    let majority = if census.portuguese >= census.english {
        "pt"
    } else {
        "en"
    };
    let mut questions: Vec<(QueryKind, u64, DeskQuestion)> = taken
        .chosen
        .iter()
        .zip(lengths)
        .filter_map(|(&at, length)| {
            let candidate = &candidates[at];
            let origin = origins[at];
            let variant = candidate
                .draft
                .variants
                .iter()
                .find(|v| v.alive && bucket(&v.text) == length)?;
            let kind = origin.way.kind();
            let of_file = match candidate.language {
                Language::Portuguese => "pt",
                Language::English => "en",
                Language::Other(tag) | Language::Foreign(tag) => tag,
                Language::Unknown => majority,
            };
            // Words of a passage are of the language of the file. A name or a
            // folder may be in another one.
            let language = if variant.passage.is_some() && candidate.language != Language::Unknown {
                of_file
            } else {
                home_language(census, &variant.text).unwrap_or(of_file)
            };
            let question = DeskQuestion {
                kind,
                text: variant.text.clone(),
                language,
                answer: kind.answer(),
                targets: candidate.targets.clone(),
                evidence: variant.passage.map(|passage| (candidate.number, passage)),
            };
            Some((kind, origin.rank, question))
        })
        .collect();
    questions.sort_by_key(|(kind, rank, question)| (*kind, *rank, question.targets.clone()));
    questions
        .into_iter()
        .map(|(.., question)| question)
        .collect()
}

/// The length class of a question: 0 for one word, 4 for five or more.
fn bucket(text: &str) -> usize {
    query_words(text).clamp(1, 5) - 1
}

/// Choose the length of each question so that the whole comes near the lengths
/// of real use.
fn lengths(candidates: &[Candidate], origins: &[Origin], chosen: &[usize]) -> Vec<usize> {
    let options: Vec<[bool; 5]> = chosen
        .iter()
        .map(|&at| {
            let mut options = [false; 5];
            for variant in candidates[at].draft.variants.iter().filter(|v| v.alive) {
                options[bucket(&variant.text)] = true;
            }
            options
        })
        .collect();
    let mut missing: [isize; 5] = LENGTHS.map(|share| ((chosen.len() * share + 50) / 100) as isize);
    let mut length: Vec<Option<usize>> = vec![None; chosen.len()];
    let mut take = |at: usize, class: usize, missing: &mut [isize; 5]| {
        length[at] = Some(class);
        missing[class] -= 1;
    };
    let mut free: Vec<usize> = Vec::new();
    // First the questions that have one length only.
    for (at, classes) in options.iter().enumerate() {
        let mut only = (0..5).filter(|class| classes[*class]);
        match (only.next(), only.next()) {
            (Some(class), None) => take(at, class, &mut missing),
            _ => free.push(at),
        }
    }
    // Then the lengths that are hardest to get, each from the questions with
    // the fewest other choices.
    free.sort_by_key(|&at| {
        let choices = options[at].iter().filter(|c| **c).count();
        (choices, origins[chosen[at]].rank)
    });
    let mut classes: Vec<usize> = (0..5).collect();
    let supply = |class: usize| free.iter().filter(|at| options[**at][class]).count();
    classes.sort_by_cached_key(|&class| {
        let wanted = missing[class].max(0) as usize;
        (Reverse(wanted * 1_000 / supply(class).max(1)), class)
    });
    let mut done = vec![false; chosen.len()];
    for class in classes {
        for &at in &free {
            if missing[class] <= 0 {
                break;
            }
            if !done[at] && options[at][class] {
                done[at] = true;
                take(at, class, &mut missing);
            }
        }
    }
    for &at in &free {
        if !done[at] {
            let class = (0..5)
                .filter(|class| options[at][*class])
                .max_by_key(|class| (missing[*class], Reverse(*class)));
            if let Some(class) = class {
                take(at, class, &mut missing);
            }
        }
    }
    length.into_iter().map(Option::unwrap_or_default).collect()
}
