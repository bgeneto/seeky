//! A typed query finds what its words say (ADR-0109, SPEC-0010-R70, R78 to
//! R83): the analyzer reads it, and the full text of a real index answers.
//!
//! Hardware-free: synthetic files and real SQLite FTS5.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{NoopEvents, TestDir, TestResult, lexical_engine};
use seeky_core::{
    Bm25Parameters, FileId, IdentifierContext, LexicalQuery, QueryConfig, UnitFilter,
};
use seeky_search::{QueryEnvironment, analyze_typing};
use seeky_store::{Store, StoreConfig, VolumeDiskSpace};
use std::error::Error;
use std::path::Path;
use std::sync::Arc;

/// An index of text files.
struct Corpus {
    store: Store,
    _dir: TestDir,
}

impl Corpus {
    fn new(name: &str, files: &[(&str, &str)]) -> Result<Self, Box<dyn Error>> {
        let dir = TestDir::new(name)?;
        let corpus = dir.join("corpus");
        std::fs::create_dir_all(&corpus)?;
        for (file, text) in files {
            std::fs::write(corpus.join(file), text)?;
        }
        let engine = lexical_engine(&dir, Arc::new(NoopEvents))?;
        engine.index_path(&corpus)?;
        engine.shutdown()?;
        let data = dir.join("data");
        let store = Store::open(
            StoreConfig::new(data.clone()),
            Arc::new(VolumeDiskSpace::new(data)),
        )?;
        Ok(Self { store, _dir: dir })
    }

    /// The names of the files whose text the full text finds, sorted.
    fn search(
        &self,
        query: &str,
        typing: bool,
        context: IdentifierContext,
    ) -> Result<Vec<String>, Box<dyn Error>> {
        let extensions = ["txt", "pdf", "rs"].map(String::from);
        let environment = QueryEnvironment {
            extensions: &extensions,
            ..QueryEnvironment::default()
        };
        let analysis = analyze_typing(query, &QueryConfig::default(), &environment, typing);
        let query = LexicalQuery {
            concepts: analysis.concepts,
            function_words: analysis.function_words,
            context,
            bm25: Bm25Parameters::FTS5_DEFAULT,
            codes_first: false,
            every_word: false,
        };
        let snapshot = self.store.read()?;
        let index = snapshot.lexical()?.ok_or("no lexical index")?;
        let answer = index.search(&query, UnitFilter::All, 50)?;
        let ids: Vec<_> = answer.passages.iter().map(|hit| hit.unit).collect();
        let files: Vec<FileId> = snapshot
            .hydrate_passages(&ids)?
            .units
            .iter()
            .map(|passage| passage.file_id)
            .collect();
        let mut names: Vec<String> = seeky_core::Hydration::hydrate_files(&snapshot, &files)?
            .into_iter()
            .filter_map(|context| {
                let name = Path::new(&context.path).file_name()?;
                Some(name.to_string_lossy().into_owned())
            })
            .collect();
        names.sort();
        names.dedup();
        Ok(names)
    }

    /// The files found after Enter.
    fn entered(&self, query: &str) -> Result<Vec<String>, Box<dyn Error>> {
        self.search(query, false, IdentifierContext::Scored)
    }

    /// The files found while the last word is being typed.
    fn typed(&self, query: &str) -> Result<Vec<String>, Box<dyn Error>> {
        self.search(query, true, IdentifierContext::Scored)
    }
}

// SPEC-0010-R82
#[test]
fn half_a_word_still_finds_after_enter() -> TestResult {
    let corpus = Corpus::new(
        "words-half",
        &[
            ("a.txt", "manutenção do elevador"),
            ("b.txt", "recibo de aluguel"),
        ],
    )?;
    assert_eq!(corpus.entered("manuten")?, ["a.txt"]);
    assert_eq!(corpus.entered("elev")?, ["a.txt"]);
    Ok(())
}

// SPEC-0010-R82: a language without forms here.
#[test]
fn a_word_without_forms_keeps_its_prefix_search() -> TestResult {
    let corpus = Corpus::new(
        "words-third",
        &[
            ("a.txt", "die Rechnung liegt bei"),
            ("b.txt", "alle Rechnungen sind bezahlt"),
        ],
    )?;
    assert_eq!(corpus.entered("Rechnung")?, ["a.txt", "b.txt"]);
    Ok(())
}

// SPEC-0010-R82
#[test]
fn the_word_being_typed_is_searched_by_its_start() -> TestResult {
    let corpus = Corpus::new(
        "words-typed",
        &[
            ("a.txt", "contrato de aluguel"),
            ("b.txt", "contratos vigentes"),
            ("c.txt", "a contratante assina"),
            ("d.txt", "peça XT-6578 em estoque"),
        ],
    )?;
    // The index has the word and another form of it: after Enter, no start.
    assert_eq!(corpus.entered("contrato")?, ["a.txt", "b.txt"]);
    assert_eq!(corpus.typed("contrat")?, ["a.txt", "b.txt", "c.txt"]);
    // A code only while it is typed, at the end of each of its forms.
    assert_eq!(corpus.typed("xt-657")?, ["d.txt"]);
    assert_eq!(corpus.typed("XT657")?, ["d.txt"]);
    assert!(corpus.entered("xt-657")?.is_empty());
    Ok(())
}

// SPEC-0010-R79
#[test]
fn quotes_stay_exact() -> TestResult {
    let corpus = Corpus::new(
        "words-quoted",
        &[
            ("a.txt", "contrato de aluguel"),
            ("b.txt", "contratos vigentes"),
            ("c.txt", "a contratante assina"),
        ],
    )?;
    assert_eq!(corpus.entered("\"contrato\"")?, ["a.txt"]);
    assert_eq!(corpus.typed("\"contrato\"")?, ["a.txt"]);
    assert_eq!(corpus.entered("\"contratos\"")?, ["b.txt"]);
    Ok(())
}

// SPEC-0010-R83
#[test]
fn a_code_is_found_in_every_spelling() -> TestResult {
    let corpus = Corpus::new(
        "words-codes",
        &[
            ("hyphen.txt", "peça XT-6578 em estoque"),
            ("glued.txt", "peça XT6578 vendida"),
            ("spaced.txt", "peça XT 6578 devolvida"),
            ("other.txt", "peça XT 9999 e o número 6578"),
            ("uuid.txt", "id 123e4567-e89b-12d3-a456-426614174000 ativo"),
            ("version.txt", "atualizado para v2.3.1 ontem"),
            ("later.txt", "atualizado para v2.3.10 hoje"),
            ("mail.txt", "escreva para Ana.Silva@example.com"),
            ("name.txt", "Ana Silva assinou"),
            ("path.txt", "veja src/store/reader.rs antes"),
            ("reader.txt", "the reader of the store"),
        ],
    )?;
    let every = ["glued.txt", "hyphen.txt", "spaced.txt"];
    assert_eq!(corpus.entered("XT-6578")?, every);
    assert_eq!(corpus.entered("XT6578")?, every);
    assert_eq!(corpus.entered("xt_6578")?, every);
    assert_eq!(
        corpus.entered("123E4567-E89B-12D3-A456-426614174000")?,
        ["uuid.txt"]
    );
    assert_eq!(corpus.entered("v2.3.1")?, ["version.txt"]);
    assert_eq!(corpus.entered("ana.silva@example.com")?, ["mail.txt"]);
    assert_eq!(corpus.entered("src/store/reader.rs")?, ["path.txt"]);
    assert_eq!(corpus.entered(r"src\store\reader.rs")?, ["path.txt"]);
    Ok(())
}

// SPEC-0010-R80
#[test]
fn a_glued_word_still_finds_itself_in_the_text() -> TestResult {
    let corpus = Corpus::new(
        "words-glued",
        &[
            ("glued.txt", "arquivo notafiscal123 emitido"),
            ("spaced.txt", "a nota fiscal chegou"),
            // With the plurals in the index no start of a word is searched.
            ("plural.txt", "notas fiscais arquivadas"),
            ("other.txt", "recibo simples"),
        ],
    )?;
    assert_eq!(
        corpus.entered("NotaFiscal123")?,
        ["glued.txt", "plural.txt", "spaced.txt"]
    );
    Ok(())
}

// SPEC-0010-R63, R81
#[test]
fn a_function_word_counts_only_as_a_whole_word() -> TestResult {
    let corpus = Corpus::new(
        "words-function",
        &[
            ("whole.txt", "de manhã cedo"),
            ("longer.txt", "detalhes e devolução"),
            ("content.txt", "contrato assinado"),
        ],
    )?;
    let both = ["content.txt", "whole.txt"];
    assert_eq!(corpus.entered("de contrato")?, both);
    // Also while it is the word being typed.
    assert_eq!(corpus.typed("contrato de")?, both);
    Ok(())
}

// SPEC-0010-R70: `Required` is a knob for variants. A document needs one of the
// words and the whole identifier; the default needs only the identifier.
#[test]
fn required_identifier_context_needs_every_part() -> TestResult {
    let corpus = Corpus::new(
        "words-required",
        &[
            ("both.txt", "nota FR-2024-1242"),
            ("code.txt", "FR-2024-1242 avulso"),
            ("word.txt", "nota fiscal sem código"),
            ("part.txt", "nota FR 2024"),
        ],
    )?;
    let query = "nota fiscal FR-2024-1242";
    assert_eq!(
        corpus.search(query, false, IdentifierContext::Required)?,
        ["both.txt"]
    );
    for context in [IdentifierContext::Scored, IdentifierContext::Dropped] {
        assert_eq!(
            corpus.search(query, false, context)?,
            ["both.txt", "code.txt"],
            "{context:?}"
        );
    }
    assert_eq!(
        seeky_core::RankingConfig::default()
            .query
            .identifier_context,
        IdentifierContext::Scored
    );
    Ok(())
}

// SPEC-0010-R15, R70: in `Dropped` and `Scored`, a foreign or unmatched context
// word never filters out an exact identifier match, while `Required` asks for
// it.
#[test]
fn identifier_query_with_unmatched_context_word_keeps_exact_identifier_match() -> TestResult {
    let corpus = Corpus::new(
        "words-foreign",
        &[
            ("code.txt", "registro FR-2024-1242"),
            ("word.txt", "αριθμός 2024"),
        ],
    )?;
    let query = "αριθμός FR-2024-1242";
    for context in [IdentifierContext::Scored, IdentifierContext::Dropped] {
        assert_eq!(
            corpus.search(query, false, context)?,
            ["code.txt"],
            "{context:?}"
        );
    }
    assert!(
        corpus
            .search(query, false, IdentifierContext::Required)?
            .is_empty()
    );
    Ok(())
}
