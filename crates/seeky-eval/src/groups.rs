//! The groups of questions that gate Q2 reads (SPEC-0003-R45, ADR-0105).

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::dataset::{LanguageSlice, QueryCategory, QueryKind};
use crate::error::Result;
use crate::metrics::QueryContext;
use crate::stats::{Draws, PairedStatistic, QuestionValues, StatsOptions, paired_statistic};

/// The fewest distinct questions with which a group decides by itself.
pub const Q2_MIN_QUESTIONS: usize = 50;
/// The largest loss that gate Q2 accepts, in points of nDCG@10.
pub const Q2_MAX_LOSS_POINTS: f64 = 2.0;

/// Categories that ask for the same sort of evidence. `code_search` has no
/// family: it is measured apart from the documents (ADR-0024).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum CategoryFamily {
    /// The name of a file.
    Names,
    /// An exact value: an identifier, or a type, a date, a folder, a size.
    Exact,
    /// What a file says.
    Content,
}

impl CategoryFamily {
    const ALL: [Self; 3] = [Self::Names, Self::Exact, Self::Content];

    const fn of(category: QueryCategory) -> Option<Self> {
        match category {
            QueryCategory::FilenamePartial => Some(Self::Names),
            QueryCategory::ExactIdentifier | QueryCategory::MixedSemanticMetadata => {
                Some(Self::Exact)
            }
            QueryCategory::KnownItem
            | QueryCategory::Conceptual
            | QueryCategory::CrossLanguage
            | QueryCategory::NeedleInHaystack
            | QueryCategory::Exploratory => Some(Self::Content),
            QueryCategory::CodeSearch => None,
        }
    }
}

/// One group of questions.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum QuestionGroup {
    /// The whole set.
    All,
    /// One language slice.
    Language(LanguageSlice),
    /// One family of categories.
    Family(CategoryFamily),
    /// One category.
    Category(QueryCategory),
    /// One kind.
    Kind(QueryKind),
}

/// `all`, or the sort of group and its name: `category known_item`.
impl fmt::Display for QuestionGroup {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::All => formatter.write_str("all"),
            Self::Language(slice) => write!(formatter, "language {}", slice.as_str()),
            Self::Family(CategoryFamily::Names) => formatter.write_str("family names"),
            Self::Family(CategoryFamily::Exact) => formatter.write_str("family exact"),
            Self::Family(CategoryFamily::Content) => formatter.write_str("family content"),
            Self::Category(category) => write!(formatter, "category {}", category.as_str()),
            Self::Kind(kind) => write!(formatter, "kind {}", kind.as_str()),
        }
    }
}

impl QuestionGroup {
    fn holds(self, context: &QueryContext) -> bool {
        match self {
            Self::All => true,
            Self::Language(slice) => context.language_slice == slice,
            Self::Family(family) => CategoryFamily::of(context.category) == Some(family),
            Self::Category(category) => context.category == category,
            Self::Kind(kind) => context.kind == Some(kind),
        }
    }

    /// The group that decides when this one has too few questions.
    fn parent(self) -> Option<Self> {
        match self {
            Self::All => None,
            Self::Language(_) | Self::Family(_) => Some(Self::All),
            Self::Category(category) => {
                Some(CategoryFamily::of(category).map_or(Self::All, Self::Family))
            }
            Self::Kind(kind) => Some(Self::Category(kind.category())),
        }
    }
}

/// What gate Q2 reads in one group.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupReading {
    /// Enough questions, and no loss of more than 2.0 points.
    Holds,
    /// Enough questions, and a loss of more than 2.0 points.
    Fails,
    /// Too few questions: a larger group decides.
    Small,
    /// Too few questions, but a loss of more than 2.0 points with an interval
    /// below zero: a decision has to name it.
    SmallWithClearLoss,
}

/// The paired nDCG@10 of one group of questions.
#[derive(Clone, Debug)]
pub struct GroupComparison {
    /// The group.
    pub group: QuestionGroup,
    /// Its number of distinct questions.
    pub questions: usize,
    /// The paired difference over them.
    pub statistic: PairedStatistic,
    /// The larger group that decides for a small one; `None` for a group that
    /// decides by itself, and where the whole set is small as well.
    pub joined_with: Option<QuestionGroup>,
}

impl GroupComparison {
    /// What gate Q2 reads here.
    #[must_use]
    pub fn reading(&self) -> GroupReading {
        let loses = self.statistic.delta_points < -Q2_MAX_LOSS_POINTS;
        match (self.questions >= Q2_MIN_QUESTIONS, loses) {
            (true, true) => GroupReading::Fails,
            (true, false) => GroupReading::Holds,
            (false, true) if self.statistic.ci95_high < 0.0 => GroupReading::SmallWithClearLoss,
            (false, _) => GroupReading::Small,
        }
    }
}

/// Compare each group of questions, the largest sort of group first. A family
/// is there only where one of its categories is too small to decide.
pub(crate) fn compare_groups(
    questions: &[QuestionValues],
    draws: &Draws,
    options: &StatsOptions,
) -> Result<Vec<GroupComparison>> {
    let size = |group: QuestionGroup| {
        questions
            .iter()
            .filter(|question| group.holds(&question.context))
            .count()
    };
    let small = |questions: usize| (1..Q2_MIN_QUESTIONS).contains(&questions);
    let categories = QueryCategory::ALL.map(QuestionGroup::Category);
    let families = CategoryFamily::ALL
        .map(QuestionGroup::Family)
        .into_iter()
        .filter(|family| {
            categories.iter().any(|category| {
                category.parent() == Some(*family)
                    && small(size(*category))
                    && size(*family) > size(*category)
            })
        });
    let groups = [QuestionGroup::All]
        .into_iter()
        .chain(LanguageSlice::ALL.map(QuestionGroup::Language))
        .chain(families)
        .chain(categories)
        .chain(QueryKind::ALL.map(QuestionGroup::Kind))
        .filter(|group| size(*group) > 0);
    groups
        .map(|group| {
            let values: Vec<QuestionValues> = questions
                .iter()
                .filter(|question| group.holds(&question.context))
                .cloned()
                .collect();
            let joined_with = if small(values.len()) {
                std::iter::successors(group.parent(), |group| group.parent())
                    .find(|group| size(*group) >= Q2_MIN_QUESTIONS)
            } else {
                None
            };
            Ok(GroupComparison {
                group,
                questions: values.len(),
                statistic: paired_statistic(&values, draws, options, false)?,
                joined_with,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dataset::EvaluationConfiguration;

    /// `count` questions of one group; the difference of each is one of `losses`
    /// in turn, in points.
    fn some(
        count: usize,
        category: QueryCategory,
        slice: LanguageSlice,
        kind: Option<QueryKind>,
        differences: &[f64],
    ) -> Vec<QuestionValues> {
        (0..count)
            .map(|index| QuestionValues {
                question: format!("{}-{kind:?}-{index:03}", category.as_str()),
                baseline: 0.5,
                candidate: 0.5 + differences[index % differences.len()] / 100.0,
                context: QueryContext {
                    category,
                    language_slice: slice,
                    configuration: EvaluationConfiguration::Default,
                    kind,
                },
            })
            .collect()
    }

    fn read(questions: &[Vec<QuestionValues>]) -> Vec<GroupComparison> {
        let options = StatsOptions {
            seed: "fixed".to_owned(),
            resamples: 200,
            alpha: 0.05,
        };
        let questions = questions.concat();
        let draws = Draws::of(
            questions.iter().map(|question| &question.question),
            &options,
        );
        compare_groups(&questions, &draws, &options).unwrap()
    }

    fn row(groups: &[GroupComparison], group: QuestionGroup) -> (usize, GroupReading, String) {
        let row = groups
            .iter()
            .find(|row| row.group == group)
            .unwrap_or_else(|| panic!("no row for {group:?}"));
        (
            row.questions,
            row.reading(),
            row.joined_with
                .map_or_else(String::new, |parent| parent.to_string()),
        )
    }

    /// SPEC-0003-R45
    #[test]
    fn a_small_group_is_joined_with_its_parent() {
        use GroupReading::{Fails, Holds, Small, SmallWithClearLoss};
        use LanguageSlice::{En, Other, Pt};
        use QueryCategory::{
            CodeSearch, Conceptual, ExactIdentifier, FilenamePartial, KnownItem,
            MixedSemanticMetadata,
        };
        let groups = read(&[
            some(50, KnownItem, Pt, Some(QueryKind::Title), &[0.0]),
            some(10, KnownItem, Pt, Some(QueryKind::Folder), &[-30.0]),
            some(49, Conceptual, En, None, &[0.0]),
            some(20, ExactIdentifier, En, None, &[0.0]),
            some(31, MixedSemanticMetadata, En, None, &[0.0]),
            some(13, FilenamePartial, Pt, None, &[0.0]),
            some(15, CodeSearch, Other, None, &[0.0]),
        ]);
        let row = |group| row(&groups, group);
        // Enough questions: each one decides by itself.
        assert_eq!(row(QuestionGroup::All), (188, Holds, String::new()));
        assert_eq!(
            row(QuestionGroup::Kind(QueryKind::Title)),
            (50, Holds, String::new())
        );
        // The ten questions about folders lose 30 points each, so the category
        // loses 5: the parent decides, with the questions of the small group.
        assert_eq!(
            row(QuestionGroup::Kind(QueryKind::Folder)),
            (10, SmallWithClearLoss, "category known_item".to_owned())
        );
        assert_eq!(
            row(QuestionGroup::Category(KnownItem)),
            (60, Fails, String::new())
        );
        // Too small: a category goes to its family.
        assert_eq!(
            row(QuestionGroup::Category(Conceptual)),
            (49, Small, "family content".to_owned())
        );
        assert_eq!(
            row(QuestionGroup::Category(ExactIdentifier)),
            (20, Small, "family exact".to_owned())
        );
        assert_eq!(
            row(QuestionGroup::Family(CategoryFamily::Exact)),
            (51, Holds, String::new())
        );
        // These have no larger group but the whole set.
        for group in [
            QuestionGroup::Category(FilenamePartial),
            QuestionGroup::Category(CodeSearch),
            QuestionGroup::Language(Other),
        ] {
            assert_eq!(row(group).2, "all", "{group:?}");
            assert_eq!(row(group).1, Small, "{group:?}");
        }
        // A family with the questions of one category only says nothing new.
        let names = QuestionGroup::Family(CategoryFamily::Names);
        assert!(groups.iter().all(|row| row.group != names));

        // Where the whole set is small, nothing decides.
        let groups = read(&[some(40, KnownItem, Pt, None, &[-30.0])]);
        assert!(
            groups
                .iter()
                .all(|row| { row.joined_with.is_none() && row.reading() == SmallWithClearLoss })
        );
    }

    /// SPEC-0003-R45
    #[test]
    fn a_small_group_with_a_clear_loss_is_named() {
        use LanguageSlice::Pt;
        use QueryCategory::{Conceptual, ExactIdentifier, KnownItem};
        let groups = read(&[
            some(90, KnownItem, Pt, None, &[0.0]),
            // Every question loses three points.
            some(20, Conceptual, Pt, None, &[-3.0]),
            // The same loss on average, which could be chance.
            some(20, ExactIdentifier, Pt, None, &[-43.0, 37.0]),
        ]);
        let clear = row(&groups, QuestionGroup::Category(Conceptual));
        assert_eq!(clear.1, GroupReading::SmallWithClearLoss);
        let chance = groups
            .iter()
            .find(|row| row.group == QuestionGroup::Category(ExactIdentifier))
            .unwrap();
        assert!((chance.statistic.delta_points + 3.0).abs() < 1e-9);
        assert_eq!(chance.reading(), GroupReading::Small);
        // The whole set holds: these losses are named, and do not decide.
        assert_eq!(row(&groups, QuestionGroup::All).1, GroupReading::Holds);
    }
}
