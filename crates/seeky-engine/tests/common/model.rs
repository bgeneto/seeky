//! A small text model for tests without hardware: a folder that the real loader accepts, and
//! sessions that place a text by the topics of its words.

use super::{TestDir, artifact, write_manifest_fixture};
use seeky_core::{InferError, ProviderKind, Workload};
use seeky_engine::{MakeRegistry, StandIns};
use seeky_infer::ModelRegistry;
use seeky_infer::made_up::MadeUpSession;
use serde_json::json;
use std::error::Error;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Two words for each topic. A search for one of them finds the other only by meaning.
pub const TOPICS: [[&str; 2]; 4] = [
    ["invoice", "fatura"],
    ["garden", "jardim"],
    ["journey", "viagem"],
    ["weather", "clima"],
];

pub const ACCELERATORS: [ProviderKind; 5] = [
    ProviderKind::OpenVino,
    ProviderKind::Qnn,
    ProviderKind::VitisAi,
    ProviderKind::CoreMl,
    ProviderKind::WebGpu,
];

/// What the accelerators do. The CPU always works.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Accelerators {
    /// They compute with fewer digits than the CPU, as some devices do.
    Work,
    DoNotLoad,
    GiveOtherVectors,
    /// They fail when they are asked for vectors.
    Fail,
}

struct State {
    accelerators: Accelerators,
    /// Who computed the vectors of how many texts.
    texts: Vec<(ProviderKind, Workload, usize)>,
    /// Which accelerators did something wrong.
    faults: Vec<ProviderKind>,
}

pub struct Model {
    dir: PathBuf,
    state: Arc<Mutex<State>>,
}

impl Model {
    pub fn new(test_dir: &TestDir) -> Result<Self, Box<dyn Error>> {
        let dir = write_manifest_fixture(test_dir)?;
        let mut words =
            serde_json::Map::from_iter([("[UNK]".into(), json!(0)), ("[PAD]".into(), json!(1))]);
        for (topic, pair) in TOPICS.iter().enumerate() {
            for (index, word) in pair.iter().enumerate() {
                words.insert((*word).into(), json!(2 + topic + index * TOPICS.len()));
            }
        }
        let tokenizer = json!({
            "version": "1.0",
            "normalizer": {"type": "Lowercase"},
            "pre_tokenizer": {"type": "Whitespace"},
            "model": {"type": "WordLevel", "vocab": words, "unk_token": "[UNK]"}
        });
        std::fs::write(dir.join("tokenizer.json"), tokenizer.to_string())?;
        let parity = [
            ("query", "invoice garden garden"),
            ("passage", "viagem clima clima clima"),
        ];
        let parity = parity.map(|(kind, text)| {
            let ids: Vec<i64> = text
                .split(' ')
                .map(|word| words[word].as_i64().unwrap())
                .collect();
            json!({"id": kind, "kind": kind, "text": text, "expected": vector(&ids)}).to_string()
        });
        std::fs::write(dir.join("parity_text.jsonl"), parity.join("\n"))?;

        let mut manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join("model.json"))?)?;
        let component = &mut manifest["components"][0];
        component["tokenizer"]["files"][0] = artifact(&dir, "tokenizer.json");
        component["parity"]["vectors_file"] = artifact(&dir, "parity_text.jsonl");
        // One variant for all, as in the models that Seeky ships.
        component["variants"][0]["providers"] =
            json!(["cpu", "openvino", "qnn", "vitisai", "coreml", "webgpu"]);
        std::fs::write(dir.join("model.json"), manifest.to_string())?;
        let state = State {
            accelerators: Accelerators::Work,
            texts: Vec::new(),
            faults: Vec::new(),
        };
        Ok(Self {
            dir,
            state: Arc::new(Mutex::new(state)),
        })
    }

    pub fn accelerators(&self, accelerators: Accelerators) {
        self.state.lock().unwrap().accelerators = accelerators;
    }

    /// For how many texts of this kind of work the provider computed a vector.
    pub fn texts(&self, provider: ProviderKind, workload: Workload) -> usize {
        let state = self.state.lock().unwrap();
        let texts = state.texts.iter();
        texts
            .filter(|(by, work, _)| (*by, *work) == (provider, workload))
            .map(|(_, _, count)| count)
            .sum()
    }

    pub fn failed(&self, provider: ProviderKind) -> bool {
        self.state.lock().unwrap().faults.contains(&provider)
    }

    pub fn stand_ins(&self) -> StandIns {
        let state = Arc::clone(&self.state);
        let cache = self.dir.with_extension("cache");
        let make: MakeRegistry = Box::new(move |events| {
            let state = Arc::clone(&state);
            let sessions = move |provider, workload| session(&state, provider, workload);
            ModelRegistry::with_made_up_sessions(cache.clone(), events, Arc::new(sessions))
        });
        StandIns {
            models: Some((self.dir.clone(), make)),
            ..StandIns::default()
        }
    }
}

fn session(
    state: &Arc<Mutex<State>>,
    provider: ProviderKind,
    workload: Workload,
) -> Result<MadeUpSession, InferError> {
    let accelerated = provider != ProviderKind::Cpu;
    let mut now = state.lock().unwrap();
    if accelerated && now.accelerators == Accelerators::DoNotLoad {
        now.faults.push(provider);
        return Err(InferError::ProviderUnavailable { provider });
    }
    drop(now);
    let state = Arc::clone(state);
    Ok(Box::new(move |texts| {
        let mut state = state.lock().unwrap();
        let mut vectors: Vec<Vec<f32>> = texts.iter().map(|ids| vector(ids)).collect();
        if accelerated {
            match state.accelerators {
                Accelerators::Work | Accelerators::DoNotLoad => {
                    let values = vectors.iter_mut().flatten();
                    values.for_each(|value| *value = (*value * 64.0).round() / 64.0);
                }
                Accelerators::GiveOtherVectors => {
                    state.faults.push(provider);
                    vectors.iter_mut().for_each(|vector| vector.rotate_right(1));
                }
                Accelerators::Fail => {
                    state.faults.push(provider);
                    return Err(InferError::Runtime { provider, code: 1 });
                }
            }
        }
        state.texts.push((provider, workload, texts.len()));
        Ok(vectors)
    }))
}

/// How often each topic appears, with length 1. A text without a topic is near none of them.
fn vector(ids: &[i64]) -> Vec<f32> {
    let mut counts = [0.0_f32; TOPICS.len()];
    for id in ids.iter().filter_map(|id| usize::try_from(id - 2).ok()) {
        counts[id % TOPICS.len()] += 1.0;
    }
    if counts.iter().all(|count| *count == 0.0) {
        counts = [1.0; TOPICS.len()];
    }
    let length = counts.iter().map(|count| count * count).sum::<f32>().sqrt();
    counts.iter().map(|count| count / length).collect()
}
