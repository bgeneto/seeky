//! Execution providers through the whole engine: what an accelerator cannot do is done on the
//! CPU, and another provider changes nothing that a person sees (SPEC-0012-R7, R12).

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::model::{ACCELERATORS, Accelerators, Model, TOPICS};
use common::{NoopEvents, TestDir, TestResult, config};
use seeky_core::{ProviderKind, ProviderPolicy, SearchMode, Workload};
use seeky_engine::{
    Engine, SearchOptions, SearchPoll, SearchRequest, SearchResponse, SearchSessionOptions,
};
use std::error::Error;
use std::fmt::Debug;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How often a text names each topic.
type Mixture = [usize; TOPICS.len()];

const DEADLINE: Duration = Duration::from_secs(60);

/// The index keeps 16 bits for each number of a vector (SPEC-0006-R43). Files that are equal for
/// it have another order in each index (SPEC-0002 §9.5.2).
const EQUALLY_NEAR: f64 = 0.001;

fn open(dir: &TestDir, model: &Model) -> Result<Engine, Box<dyn Error>> {
    let engine =
        Engine::open_with_stand_ins_for_test(config(dir), Arc::new(NoopEvents), model.stand_ins())?;
    Ok(engine)
}

/// Writes the files and waits until all of them have vectors.
fn index(engine: &Engine, dir: &TestDir, files: &[(String, Mixture)]) -> TestResult {
    let folder = dir.join("folder");
    std::fs::create_dir_all(&folder)?;
    for (name, mixture) in files {
        std::fs::write(folder.join(name), words(mixture, 1))?;
    }
    engine.index_path(&folder)?;
    let until = Instant::now() + DEADLINE;
    while !vectors_are_complete(engine) {
        assert!(
            Instant::now() < until,
            "{:?}",
            engine.index_control().status()
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    Ok(())
}

fn vectors_are_complete(engine: &Engine) -> bool {
    let status = engine.index_control().status();
    let text = status.coverage.iter().find(|coverage| coverage.active);
    text.is_some_and(|text| text.files_total > 0 && text.files_complete == text.files_total)
        && status
            .lanes
            .iter()
            .all(|lane| lane.pending + lane.in_flight == 0)
}

/// One file for each topic.
fn four_files() -> Vec<(String, Mixture)> {
    let mixture = |topic| std::array::from_fn(|other| usize::from(other == topic));
    (0..TOPICS.len())
        .map(|topic| (format!("file-{topic}.txt"), mixture(topic)))
        .collect()
}

/// Files hold the second word of a topic and questions the first one, so that only the model
/// can bring them together.
fn words(mixture: &Mixture, word: usize) -> String {
    let topics = TOPICS.iter().zip(mixture);
    topics
        .map(|(topic, count)| format!("{} ", topic[word]).repeat(*count))
        .collect()
}

fn names(found: &SearchResponse) -> Vec<String> {
    assert!(found.semantic_used, "the search went on without the model");
    let names = found
        .hits
        .iter()
        .map(|hit| Path::new(&hit.path).file_name().unwrap());
    names
        .map(|name| name.to_string_lossy().into_owned())
        .collect()
}

/// The best file by both ways to search. `number` makes the question new: a session keeps the
/// vectors of old ones, and the way that is asked first changes with it.
fn best(engine: &Engine, mixture: &Mixture, number: usize) -> Result<[String; 2], Box<dyn Error>> {
    let request = SearchRequest {
        query: format!("{}q{number}", words(mixture, 0)),
        limit: Some(5),
        utc_offset_minutes: None,
        typing: false,
    };
    let by_session = || -> Result<String, Box<dyn Error>> {
        let session = engine.start_search(&request, &SearchSessionOptions::default())?;
        let mut last = None;
        let until = Instant::now() + DEADLINE;
        loop {
            assert!(Instant::now() < until, "the search did not end");
            match session.next_timeout(Duration::from_millis(50)) {
                SearchPoll::Update(update) => last = Some(update.response),
                SearchPoll::Timeout => {}
                SearchPoll::Finished(_) => break,
            }
        }
        Ok(names(&last.ok_or("the search gave no answer")?)[0].clone())
    };
    let by_call =
        || -> Result<String, Box<dyn Error>> { Ok(names(&engine.search(&request)?)[0].clone()) };
    if number.is_multiple_of(2) {
        Ok([by_session()?, by_call()?])
    } else {
        Ok([by_call()?, by_session()?])
    }
}

/// The provider of the searches and the one of the indexing.
fn providers(engine: &Engine) -> [Option<ProviderKind>; 2] {
    let routing = engine.component_routing();
    [0, 1].map(|role| routing[role].provider.map(|provider| provider.kind))
}

/// When an accelerator meets what goes wrong with it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Moment {
    Load,
    Search,
    Indexing,
}

// SPEC-0012-R7
#[test]
fn search_succeeds_when_every_accelerator_fails() -> TestResult {
    let cases = [
        (Accelerators::DoNotLoad, Moment::Load),
        (Accelerators::GiveOtherVectors, Moment::Load),
        (Accelerators::Fail, Moment::Load),
        (Accelerators::Fail, Moment::Search),
        (Accelerators::Fail, Moment::Indexing),
    ];
    for (failure, moment) in cases {
        let dir = TestDir::new("providers-fail")?;
        let model = Model::new(&dir)?;
        let engine = open(&dir, &model)?;
        index(&engine, &dir, &four_files())?;
        for (number, provider) in ACCELERATORS.into_iter().enumerate() {
            let case = format!("{provider:?}, {failure:?} at {moment:?}");
            let at_load = moment == Moment::Load;
            model.accelerators(if at_load { failure } else { Accelerators::Work });
            engine.set_provider_policy(ProviderPolicy::Explicit(provider))?;
            assert_eq!(model.failed(provider), at_load, "{case}");
            model.accelerators(failure);

            let new_file = (format!("new-{number}.txt"), [2 + number, 1, 0, 0]);
            if moment == Moment::Indexing {
                index(&engine, &dir, std::slice::from_ref(&new_file))?;
                assert!(model.failed(provider), "{case}");
            }
            for (name, mixture) in four_files() {
                assert_eq!(best(&engine, &mixture, number)?, [&*name; 2], "{case}");
            }
            assert!(model.failed(provider), "{case}");
            index(&engine, &dir, std::slice::from_ref(&new_file))?;
            assert_eq!(
                best(&engine, &new_file.1, number)?,
                [&*new_file.0; 2],
                "{case}"
            );
        }
        engine.shutdown()?;
    }
    Ok(())
}

// SPEC-0012-R12
#[test]
fn provider_change_does_not_change_space_recipe() -> TestResult {
    let dir = TestDir::new("providers-recipe")?;
    let model = Model::new(&dir)?;
    let engine = open(&dir, &model)?;
    index(&engine, &dir, &four_files())?;
    let before = identity(&engine)?;
    for (number, provider) in ACCELERATORS.into_iter().enumerate() {
        engine.set_provider_policy(ProviderPolicy::Explicit(provider))?;
        assert_eq!(best(&engine, &[0, 0, 1, 0], number)?, ["file-2.txt"; 2]);
        // A text that Seeky knows would keep its vector.
        let new_file = (format!("new-{number}.txt"), [2 + number, 1, 0, 0]);
        index(&engine, &dir, &[new_file])?;
        assert_eq!(providers(&engine), [Some(provider); 2]);
        // Only the new file was given to the model.
        assert_eq!(model.texts(provider, Workload::Indexing), 1, "{provider:?}");
        assert_eq!(identity(&engine)?, before, "{provider:?}");
    }
    engine.shutdown()?;

    let last = ProviderKind::WebGpu;
    let engine = open(&dir, &model)?;
    index(&engine, &dir, &[])?;
    assert_eq!(
        best(&engine, &[0, 0, 1, 0], ACCELERATORS.len())?,
        ["file-2.txt"; 2]
    );
    assert_eq!(providers(&engine), [Some(last); 2]);
    assert_eq!(model.texts(last, Workload::Indexing), 1);
    assert_eq!(identity(&engine)?, before);
    engine.shutdown()?;
    Ok(())
}

/// The model and the index: all that a change of provider has to keep.
fn identity(engine: &Engine) -> Result<impl PartialEq + Debug + use<>, Box<dyn Error>> {
    let models = engine.component_routing().into_iter();
    let models: Vec<_> = models
        .map(|part| (part.model_id, part.variant_id))
        .collect();
    let channels = engine
        .generation_status_for_test()?
        .into_iter()
        .map(|channel| {
            let parts = channel.components.into_iter();
            let parts: Vec<_> = parts.map(|part| (part.build_key, part.state)).collect();
            (
                channel.active,
                channel.building,
                channel.active_recipe_key,
                parts,
            )
        });
    Ok((models, channels.collect::<Vec<_>>()))
}

// SPEC-0012-R12
#[test]
fn provider_change_keeps_ranked_output_within_parity_tolerance() -> TestResult {
    let files = many_files();
    let mut answers = Vec::new();
    for accelerators in [
        None,
        Some(Accelerators::Work),
        Some(Accelerators::GiveOtherVectors),
    ] {
        let dir = TestDir::new("providers-ranks")?;
        let model = Model::new(&dir)?;
        let engine = open(&dir, &model)?;
        // The provider changes when half of the files have their vectors.
        let (first, second) = files.split_at(files.len() / 2);
        index(&engine, &dir, first)?;
        if let Some(accelerators) = accelerators {
            model.accelerators(accelerators);
            engine.set_provider_policy(ProviderPolicy::Explicit(ProviderKind::WebGpu))?;
        }
        index(&engine, &dir, second)?;
        answers.push(ranked(&engine, &files)?);
        let used = accelerators == Some(Accelerators::Work);
        let texts = model.texts(ProviderKind::WebGpu, Workload::Indexing);
        assert_eq!(texts, if used { second.len() } else { 0 });
        engine.shutdown()?;
    }
    let [cpu, accelerated, refused] = answers.try_into().unwrap();
    for (cpu, accelerated) in cpu.iter().zip(&accelerated) {
        assert_eq!((cpu.len(), accelerated.len()), (100, 100));
        assert!(cpu.is_sorted_by(|nearer, farther| nearer + EQUALLY_NEAR >= *farther));
        let last = cpu[99] - EQUALLY_NEAR;
        let near = accelerated.iter().filter(|file| **file >= last).count();
        // `min_neighbor_recall_at_100` of the manifest.
        assert!(near >= 98, "{near} of 100");
    }
    // An accelerator outside the tolerance has no part in the output.
    for (cpu, refused) in cpu.iter().flatten().zip(refused.iter().flatten()) {
        assert!(
            (cpu - refused).abs() <= EQUALLY_NEAR,
            "{refused}, not {cpu}"
        );
    }
    Ok(())
}

/// Every mixture of up to three words for each topic, once for each direction.
fn many_files() -> Vec<(String, Mixture)> {
    let mixtures =
        (1..256_usize).map(|number| [0, 1, 2, 3].map(|topic| (number >> (2 * topic)) % 4));
    let shorter = |mixture: &Mixture| {
        [2, 3]
            .iter()
            .any(|by| mixture.iter().all(|count| count % by == 0))
    };
    let mixtures = mixtures.filter(|mixture| !shorter(mixture)).enumerate();
    mixtures
        .map(|(number, mixture)| (format!("file-{number}.txt"), mixture))
        .collect()
}

/// How near the first hundred files are to some questions.
fn ranked(engine: &Engine, files: &[(String, Mixture)]) -> Result<Vec<Vec<f64>>, Box<dyn Error>> {
    let options = SearchOptions {
        mode: SearchMode::Evaluation,
        ..SearchOptions::default()
    };
    let questions = [
        [1, 0, 0, 0],
        [1, 2, 0, 0],
        [1, 1, 3, 0],
        [5, 1, 1, 2],
        [1, 1, 1, 1],
    ];
    let answers = questions.iter().map(|question| {
        let request = SearchRequest {
            query: words(question, 0),
            limit: Some(100),
            utc_offset_minutes: None,
            typing: false,
        };
        let answer = names(&engine.search_with(&request, &options)?.response);
        let mixtures = answer.iter().map(|name| {
            let file = files.iter().find(|(file, _)| file == name);
            &file.expect("a file of this index").1
        });
        Ok(mixtures
            .map(|mixture| nearness(question, mixture))
            .collect())
    });
    answers.collect()
}

/// The cosine, from whole numbers.
fn nearness(question: &Mixture, file: &Mixture) -> f64 {
    let product = |a: &Mixture, b: &Mixture| -> usize { a.iter().zip(b).map(|(a, b)| a * b).sum() };
    let lengths = product(question, question) * product(file, file);
    product(question, file) as f64 / (lengths as f64).sqrt()
}
