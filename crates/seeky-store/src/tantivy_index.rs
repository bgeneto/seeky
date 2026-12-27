//! Tantivy lexical challenger for the WP-2.7 bake-off, behind the
//! off-by-default `lexical-challenger` feature.
//!
//! Tantivy is an external backend: it owns a directory of segment files instead
//! of a table inside the SQLite source of truth, so the store's generation
//! marker, checksum manifest, and idempotent outbox replay (SPEC-0006-R17)
//! govern it once it is adopted. This module implements the read and writer
//! traits of SPEC-0006 section 4.4 and nothing else: it is not registered in
//! [`crate::IndexBackends`], so no default path can reach it (ADR-0020 leaves
//! the choice to an accepted ADR).
//!
//! The analyzer pipeline is the per-language one the FTS5 tokenizers cannot
//! express: simple tokenizer, lowercase, ASCII folding, then the language
//! stopword list and Snowball stemmer. A query is the forms of its concepts
//! and its function words (ADR-0109), each analyzed with the same pipeline. A
//! form of several tokens needs all of them, since the index stores no
//! positions. No start of a word is searched.

use crate::analyzer::{AnalyzerLanguage, LexicalAnalyzer};
use seeky_core::{
    BackendDescriptor, ChangeSeq, FileSet, IndexError, IndexKind, LexicalAnswer, LexicalIndex,
    LexicalIndexWriter, LexicalQuery, PassageChange, PassageId, Scored, UnitFilter,
};
use std::path::{Path, PathBuf};
use tantivy::collector::TopDocs;
use tantivy::query::{BooleanQuery, BoostQuery, Occur, Query, TermQuery, TermSetQuery};
use tantivy::schema::{
    Field, IndexRecordOption, NumericOptions, Schema, TextFieldIndexing, TextOptions, Value as _,
};
use tantivy::tokenizer::{
    AsciiFoldingFilter, Language, LowerCaser, RemoveLongFilter, SimpleTokenizer, Stemmer,
    StopWordFilter, TextAnalyzer,
};
use tantivy::{Index, IndexReader, ReloadPolicy, TantivyDocument, Term, doc};

/// Backend name a Tantivy instance records.
const BACKEND: &str = "tantivy";
/// Registered tokenizer name of this index (schema field option).
const TOKENIZER: &str = "seeky-lexical";
/// Bytes of writer memory per instance; one writer batch fits comfortably.
const WRITER_BUDGET: usize = 64 * 1024 * 1024;
/// Candidates fetched beyond `limit` so equal scores can be ordered by id.
const OVERFETCH: usize = 64;
/// Name of the side file that records `applied_through`.
const APPLIED_FILE: &str = "applied_through";

/// The mapped fields of one challenger index.
#[derive(Clone, Copy)]
struct Fields {
    text: Field,
    passage: Field,
    file: Field,
}

/// A read handle on one Tantivy lexical instance.
///
/// The reader uses [`ReloadPolicy::Manual`], so a committed batch is visible
/// only after [`Self::reload`]: search never observes a partially applied
/// write, and the writer actor decides when a snapshot moves forward.
pub struct TantivyLexicalIndex {
    reader: IndexReader,
    fields: Fields,
    descriptor: BackendDescriptor,
    analyzer: LexicalAnalyzer,
    tokenizer: TextAnalyzer,
    directory: PathBuf,
}

impl TantivyLexicalIndex {
    /// Open an existing instance directory.
    ///
    /// # Errors
    ///
    /// [`IndexError`] when the directory is not a Tantivy index or the analyzer
    /// has no Tantivy pipeline.
    pub fn open(
        dir: &Path,
        analyzer: LexicalAnalyzer,
        build_key: impl Into<String>,
    ) -> Result<Self, IndexError> {
        let index = Index::open_in_dir(dir).map_err(|error| backend_error(&error))?;
        let fields = fields_of(&index.schema())?;
        let tokenizer = tokenizer(analyzer)?;
        index.tokenizers().register(TOKENIZER, tokenizer.clone());
        let reader = index
            .reader_builder()
            .reload_policy(ReloadPolicy::Manual)
            .try_into()
            .map_err(|error| backend_error(&error))?;
        Ok(Self {
            reader,
            fields,
            descriptor: descriptor(build_key.into()),
            analyzer,
            tokenizer,
            directory: dir.to_path_buf(),
        })
    }

    /// Re-read the last commit (the writer's `commit` is the barrier).
    ///
    /// # Errors
    ///
    /// [`IndexError::Io`] when the segments cannot be re-read.
    pub fn reload(&self) -> Result<(), IndexError> {
        self.reader.reload().map_err(|error| backend_error(&error))
    }

    /// The analyzer this instance was built with.
    #[must_use]
    pub fn analyzer(&self) -> LexicalAnalyzer {
        self.analyzer
    }

    /// Byte size of the instance's files, for the disk column of a report.
    #[must_use]
    pub fn disk_bytes(&self) -> u64 {
        directory_bytes(&self.directory)
    }

    /// The analyzed terms of one text, for analyzer ablation tests.
    #[must_use]
    pub fn analyze(&self, text: &str) -> Vec<String> {
        analyze(&self.tokenizer, text)
    }

    /// The clause of one form: the term, or all the terms of a form of several
    /// tokens. A form that the pipeline drops (a stopword, an over-long token)
    /// constrains nothing.
    fn form_clause(&self, form: &str) -> Option<Box<dyn Query>> {
        let mut terms: Vec<Box<dyn Query>> = analyze(&self.tokenizer, form)
            .iter()
            .map(|token| {
                let term = Term::from_field_text(self.fields.text, token);
                Box::new(TermQuery::new(term, IndexRecordOption::WithFreqs)) as Box<dyn Query>
            })
            .collect();
        if terms.len() > 1 {
            let all = terms.into_iter().map(|term| (Occur::Must, term)).collect();
            return Some(Box::new(BooleanQuery::new(all)));
        }
        terms.pop()
    }

    fn text_query(&self, query: &LexicalQuery) -> Option<Box<dyn Query>> {
        let clauses: Vec<(Occur, Box<dyn Query>)> = query
            .concepts
            .iter()
            .flat_map(|concept| &concept.forms)
            .chain(&query.function_words)
            .filter_map(|form| self.form_clause(form))
            .map(|clause| (Occur::Should, clause))
            .collect();
        (!clauses.is_empty()).then(|| Box::new(BooleanQuery::new(clauses)) as Box<dyn Query>)
    }

    /// The allowed-file set as one term-set clause (push-down, R22).
    fn filter_query(files: Option<&FileSet>, field: Field) -> Option<Box<dyn Query>> {
        let files = files?;
        if files.is_empty() {
            return None;
        }
        let terms: Vec<Term> = files
            .ids()
            .iter()
            .map(|file| Term::from_field_u64(field, u64_of(file.0)))
            .collect();
        Some(Box::new(TermSetQuery::new(terms)))
    }
}

impl LexicalIndex for TantivyLexicalIndex {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.descriptor
    }

    fn search(
        &self,
        query: &LexicalQuery,
        filter: UnitFilter<'_>,
        limit: usize,
    ) -> Result<LexicalAnswer, IndexError> {
        // Tantivy has its own fixed constants (SPEC-0010-R34).
        if !query.bm25.validate()?.is_default() {
            return Err(IndexError::Backend {
                backend: BACKEND,
                code: 1,
            });
        }
        let none = || LexicalAnswer {
            passages: Vec::new(),
            by_start: vec![false; query.concepts.len()],
            evidence: None,
        };
        if limit == 0 {
            return Ok(none());
        }
        let files = match filter {
            UnitFilter::All => None,
            UnitFilter::Files(files) => Some(files),
        };
        if files.is_some_and(FileSet::is_empty) {
            return Ok(none());
        }
        let Some(text) = self.text_query(query) else {
            return Ok(none());
        };
        let mut clauses: Vec<(Occur, Box<dyn Query>)> = vec![(Occur::Must, text)];
        if let Some(filter) = Self::filter_query(files, self.fields.file) {
            // A zero boost keeps the filter from entering the BM25 score, so a
            // filtered query ranks exactly like the unfiltered one restricted
            // to the allowed files (the R22 shape).
            clauses.push((Occur::Must, Box::new(BoostQuery::new(filter, 0.0))));
        }
        let combined = BooleanQuery::new(clauses);
        let searcher = self.reader.searcher();
        let fetch = limit
            .saturating_add(OVERFETCH)
            .min(usize::try_from(searcher.num_docs()).unwrap_or(limit))
            .max(1);
        let docs = searcher
            .search(&combined, &TopDocs::with_limit(fetch).order_by_score())
            .map_err(|error| backend_error(&error))?;
        let mut hits = Vec::with_capacity(docs.len());
        for (score, address) in docs {
            let document = searcher
                .doc::<TantivyDocument>(address)
                .map_err(|error| backend_error(&error))?;
            let Some(id) = document
                .get_first(self.fields.passage)
                .and_then(|value| value.as_u64())
            else {
                return Err(IndexError::Corrupt {
                    kind: IndexKind::Lexical,
                });
            };
            if !score.is_finite() {
                return Err(IndexError::Corrupt {
                    kind: IndexKind::Lexical,
                });
            }
            hits.push(Scored {
                unit: PassageId(i64::try_from(id).unwrap_or(i64::MAX)),
                score,
            });
        }
        hits.sort_by(|left, right| {
            right
                .score
                .total_cmp(&left.score)
                .then_with(|| left.unit.cmp(&right.unit))
        });
        hits.truncate(limit);
        Ok(LexicalAnswer {
            passages: hits,
            ..none()
        })
    }
}

/// The write handle of one Tantivy lexical instance.
pub struct TantivyLexicalBuilder {
    writer: tantivy::IndexWriter,
    fields: Fields,
    schema: Schema,
    analyzer: LexicalAnalyzer,
    tokenizer: TextAnalyzer,
    directory: PathBuf,
    applied: ChangeSeq,
}

impl TantivyLexicalBuilder {
    /// Create or open the instance directory and make it writable.
    ///
    /// # Errors
    ///
    /// [`IndexError`] when the directory cannot hold an index, the analyzer has
    /// no Tantivy pipeline, or a foreign index uses another schema.
    pub fn open(dir: &Path, analyzer: LexicalAnalyzer) -> Result<Self, IndexError> {
        let schema = schema();
        std::fs::create_dir_all(dir).map_err(|error| IndexError::Io(error.kind()))?;
        let index = if dir.join("meta.json").is_file() {
            let index = Index::open_in_dir(dir).map_err(|error| backend_error(&error))?;
            if index.schema() != schema {
                return Err(IndexError::Corrupt {
                    kind: IndexKind::Lexical,
                });
            }
            index
        } else {
            Index::create_in_dir(dir, schema.clone()).map_err(|error| backend_error(&error))?
        };
        let tokenizer = tokenizer(analyzer)?;
        index.tokenizers().register(TOKENIZER, tokenizer.clone());
        let writer = index
            .writer(WRITER_BUDGET)
            .map_err(|error| backend_error(&error))?;
        let fields = fields_of(&schema)?;
        let applied = read_applied(dir)?;
        Ok(Self {
            writer,
            fields,
            schema,
            analyzer,
            tokenizer,
            directory: dir.to_path_buf(),
            applied,
        })
    }

    /// The analyzer this builder applies.
    #[must_use]
    pub fn analyzer(&self) -> LexicalAnalyzer {
        self.analyzer
    }

    /// The schema this instance writes.
    #[must_use]
    pub fn schema(&self) -> &Schema {
        &self.schema
    }

    /// Byte size of the instance's files, for the disk column of a report.
    #[must_use]
    pub fn disk_bytes(&self) -> u64 {
        directory_bytes(&self.directory)
    }

    /// The analyzed terms of one text, for analyzer ablation tests.
    #[must_use]
    pub fn analyze(&self, text: &str) -> Vec<String> {
        analyze(&self.tokenizer, text)
    }
}

impl LexicalIndexWriter for TantivyLexicalBuilder {
    fn apply(&mut self, changes: &[PassageChange<'_>]) -> Result<(), IndexError> {
        let (passage_field, file_field, text_field) =
            (self.fields.passage, self.fields.file, self.fields.text);
        for change in changes {
            match change {
                PassageChange::Upsert { id, file, text } => {
                    self.writer
                        .delete_term(Term::from_field_u64(passage_field, u64_of(id.0)));
                    let document = doc!(
                        passage_field => u64_of(id.0),
                        file_field => u64_of(file.0),
                        text_field => *text,
                    );
                    self.writer
                        .add_document(document)
                        .map_err(|error| backend_error(&error))?;
                }
                PassageChange::Delete { id } => {
                    self.writer
                        .delete_term(Term::from_field_u64(passage_field, u64_of(id.0)));
                }
            }
        }
        Ok(())
    }

    /// Make the applied changes durable and record `applied_through`.
    ///
    /// The commit is the barrier: the side file is written after it, so a
    /// crash can leave `applied_through` behind the segments (an idempotent
    /// replay) but never ahead of them (SPEC-0006-R17).
    ///
    /// # Errors
    ///
    /// [`IndexError`] when the commit or the side file fails.
    fn commit(&mut self, through: ChangeSeq) -> Result<(), IndexError> {
        self.writer
            .commit()
            .map_err(|error| backend_error(&error))?;
        write_applied(&self.directory, through)?;
        self.applied = through;
        Ok(())
    }

    fn applied_through(&self) -> ChangeSeq {
        self.applied
    }
}

impl std::fmt::Debug for TantivyLexicalBuilder {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TantivyLexicalBuilder")
            .field("directory", &"<data-dir>")
            .field("applied", &self.applied)
            .finish()
    }
}

fn u64_of(id: i64) -> u64 {
    u64::try_from(id).unwrap_or(0)
}

/// The schema of every challenger instance.
fn schema() -> Schema {
    let mut builder = Schema::builder();
    builder.add_u64_field(
        "passage_id",
        NumericOptions::default().set_stored().set_fast(),
    );
    builder.add_u64_field(
        "file_id",
        NumericOptions::default().set_indexed().set_fast(),
    );
    builder.add_text_field(
        "text",
        TextOptions::default()
            .set_indexing_options(
                TextFieldIndexing::default()
                    .set_tokenizer(TOKENIZER)
                    .set_index_option(IndexRecordOption::WithFreqs),
            )
            .set_stored(),
    );
    builder.build()
}

fn fields_of(schema: &Schema) -> Result<Fields, IndexError> {
    let corrupt = || IndexError::Corrupt {
        kind: IndexKind::Lexical,
    };
    Ok(Fields {
        text: schema.get_field("text").map_err(|_| corrupt())?,
        passage: schema.get_field("passage_id").map_err(|_| corrupt())?,
        file: schema.get_field("file_id").map_err(|_| corrupt())?,
    })
}

/// The Tantivy pipeline of one analyzer variant.
fn tokenizer(analyzer: LexicalAnalyzer) -> Result<TextAnalyzer, IndexError> {
    let LexicalAnalyzer::Tantivy {
        language,
        stemming,
        stopwords,
    } = analyzer
    else {
        return Err(IndexError::Backend {
            backend: BACKEND,
            code: 1,
        });
    };
    let language = match language {
        AnalyzerLanguage::En => Language::English,
        AnalyzerLanguage::Pt => Language::Portuguese,
    };
    let mut builder = TextAnalyzer::builder(SimpleTokenizer::default())
        .filter(RemoveLongFilter::limit(40))
        .filter(LowerCaser)
        .filter_dynamic(AsciiFoldingFilter);
    if stopwords {
        let filter = StopWordFilter::new(language).ok_or(IndexError::Backend {
            backend: BACKEND,
            code: 2,
        })?;
        builder = builder.filter_dynamic(filter);
    }
    if stemming {
        builder = builder.filter_dynamic(Stemmer::new(language));
    }
    Ok(builder.build())
}

/// Run the pipeline over `text` and return its tokens.
fn analyze(tokenizer: &TextAnalyzer, text: &str) -> Vec<String> {
    let mut tokenizer = tokenizer.clone();
    let mut stream = tokenizer.token_stream(text);
    let mut terms = Vec::new();
    while stream.advance() {
        terms.push(stream.token().text.clone());
    }
    terms
}

fn descriptor(build_key: String) -> BackendDescriptor {
    BackendDescriptor {
        kind: IndexKind::Lexical,
        backend: BACKEND,
        backend_version: 1,
        build_key,
        // The allowed-file set is a term query inside the search, applied
        // before the candidate cap (SPEC-0006-R22).
        supports_pushdown: true,
    }
}

fn backend_error(error: &tantivy::TantivyError) -> IndexError {
    match error {
        tantivy::TantivyError::IoError(error) => IndexError::Io(error.kind()),
        tantivy::TantivyError::SystemError(_)
        | tantivy::TantivyError::DataCorruption(_)
        | tantivy::TantivyError::SchemaError(_) => IndexError::Corrupt {
            kind: IndexKind::Lexical,
        },
        _ => IndexError::Backend {
            backend: BACKEND,
            code: 3,
        },
    }
}

fn read_applied(dir: &Path) -> Result<ChangeSeq, IndexError> {
    match std::fs::read_to_string(dir.join(APPLIED_FILE)) {
        Ok(text) => Ok(ChangeSeq(text.trim().parse().unwrap_or(0))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(ChangeSeq(0)),
        Err(error) => Err(IndexError::Io(error.kind())),
    }
}

fn write_applied(dir: &Path, through: ChangeSeq) -> Result<(), IndexError> {
    let temporary = dir.join(format!("{APPLIED_FILE}.tmp"));
    let final_path = dir.join(APPLIED_FILE);
    std::fs::write(&temporary, through.0.to_string())
        .map_err(|error| IndexError::Io(error.kind()))?;
    std::fs::rename(&temporary, &final_path).map_err(|error| IndexError::Io(error.kind()))
}

/// Bytes of every regular file under `dir`.
fn directory_bytes(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0;
    for entry in entries.flatten() {
        match entry.metadata() {
            Ok(metadata) if metadata.is_dir() => total += directory_bytes(&entry.path()),
            Ok(metadata) => total += metadata.len(),
            Err(_) => {}
        }
    }
    total
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    fn tantivy_analyzer(
        language: AnalyzerLanguage,
        stemming: bool,
        stopwords: bool,
    ) -> LexicalAnalyzer {
        LexicalAnalyzer::Tantivy {
            language,
            stemming,
            stopwords,
        }
    }

    #[test]
    fn only_tantivy_analyzers_build_a_pipeline() {
        assert!(
            tokenizer(LexicalAnalyzer::Fts5Trigram {
                remove_diacritics: 1,
                case_sensitive: false,
            })
            .is_err()
        );
        assert!(tokenizer(tantivy_analyzer(AnalyzerLanguage::Pt, true, true)).is_ok());
        assert!(tokenizer(tantivy_analyzer(AnalyzerLanguage::En, false, false)).is_ok());
    }

    #[test]
    fn the_pipeline_folds_case_accents_and_stems_per_language() {
        let pt = tokenizer(tantivy_analyzer(AnalyzerLanguage::Pt, true, true)).unwrap();
        // Accent folded by ASCII folding, then Portuguese Snowball stemming.
        assert_eq!(analyze(&pt, "Relatórios"), vec!["relatori"]);
        let en = tokenizer(tantivy_analyzer(AnalyzerLanguage::En, true, true)).unwrap();
        // Inflections of one word share a stem.
        assert_eq!(analyze(&en, "Renewal"), analyze(&en, "renewals"));
        assert_eq!(analyze(&en, "Renewals"), analyze(&en, "renewals"));
        // Stopwords are removed when the filter is on, kept when it is off.
        assert!(analyze(&en, "the").is_empty());
        let plain = tokenizer(tantivy_analyzer(AnalyzerLanguage::En, false, false)).unwrap();
        assert_eq!(analyze(&plain, "the"), vec!["the"]);
    }
}
