//! `idle`: what an engine without work costs, how long a new file waits, and a
//! long run that looks for work the lanes were not told about
//! (plan 2026-12-23-event-driven-lanes).

use crate::artifact::ArtifactDir;
use crate::engine::EngineAdapter;
use crate::{Failure, Result, environment, parse_flags, perf};
use seeky_engine::indexing::LaneWakes;
use seeky_engine::{Engine, GovernorMode, SearchOptions, SearchRequest};
use seeky_eval::SystemInfo;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const DEFAULT_SECONDS: u64 = 600;
const DEFAULT_SAMPLES: u64 = 30;
const START_FILES: u64 = 200;
/// The timed tasks of a first idle minute do not belong to a steady state.
const SETTLE: Duration = Duration::from_secs(10);
const LIMIT: Duration = Duration::from_secs(120);

#[derive(Serialize)]
struct LaneReport {
    lane: &'static str,
    #[serde(flatten)]
    wakes: Wakes,
}

#[derive(Serialize)]
struct Wakes {
    announced: u64,
    deadline: u64,
    safety: u64,
    missed: u64,
}

#[derive(Serialize)]
struct IdleReport {
    schema_version: u32,
    /// The search of the long run (SPEC-0003-R43).
    system: SystemInfo,
    semantic: bool,
    files: u64,
    idle_seconds: f64,
    /// Processor time of the whole process, `None` where it cannot be read.
    idle_cpu_ms: Option<u64>,
    idle_wakes_per_second: f64,
    idle_lanes: Vec<LaneReport>,
    /// From the end of the write to the committed file, milliseconds, sorted.
    new_file_ms: Vec<f64>,
    /// The same to the last vector; empty without a model.
    new_file_semantic_ms: Vec<f64>,
    shutdown_ms: f64,
    soak_seconds: u64,
    soak_steps: u64,
    soak_lanes: Vec<LaneReport>,
}

pub(crate) fn command(args: &[String]) -> Result<()> {
    let parsed = parse_flags(
        args,
        &[
            "--config",
            "--data-dir",
            "--output",
            "--seconds",
            "--samples",
            "--soak-seconds",
        ],
    )?;
    let number = |flag: &str, default: u64| -> Result<u64> {
        parsed.value(flag).map_or(Ok(default), |value| {
            value
                .parse()
                .map_err(|_| Failure::usage(format!("{flag} must be an integer")))
        })
    };
    let seconds = number("--seconds", DEFAULT_SECONDS)?;
    let samples = number("--samples", DEFAULT_SAMPLES)?;
    let soak_seconds = number("--soak-seconds", 0)?;
    let config = environment::load_run_config(Path::new(parsed.required("--config")?))?;
    let base = PathBuf::from(parsed.required("--data-dir")?);
    if crate::engine::is_nonempty(&base)? {
        return Err(Failure::usage("--data-dir must be empty"));
    }
    let folder = base.join("folder");
    std::fs::create_dir_all(&folder).map_err(io)?;
    for index in 0..START_FILES {
        write(&folder, &format!("start-{index}.txt"), index)?;
    }

    let adapter = EngineAdapter::open(&base.join("data"), &config)?;
    let engine = adapter.engine();
    engine.add_root(&folder).map_err(engine_error)?;
    engine.index_path(&folder).map_err(engine_error)?;
    settled(engine)?;
    // This command makes its own index, so it names its own readers.
    let system = adapter
        .measured_system(&config, None, adapter.readers())?
        .info;
    if seconds > 0 {
        std::thread::sleep(SETTLE);
    }

    let before = engine.lane_wakes();
    let cpu = perf::platform::process_cpu_ms();
    let started = Instant::now();
    println!("idle: measuring process {}", std::process::id());
    std::thread::sleep(Duration::from_secs(seconds));
    let idle_seconds = started.elapsed().as_secs_f64();
    let idle_cpu_ms = cpu
        .zip(perf::platform::process_cpu_ms())
        .map(|(a, b)| b - a);
    let idle_lanes = lanes(before, engine.lane_wakes());
    let total: u64 = idle_lanes
        .iter()
        .map(|lane| lane.wakes.announced + lane.wakes.deadline + lane.wakes.safety)
        .sum();

    let (new_file_ms, new_file_semantic_ms) = delays(engine, &folder, samples, config.semantic)?;

    let before = engine.lane_wakes();
    let soak_steps = soak(&adapter, &folder, Duration::from_secs(soak_seconds))?;
    let soak_lanes = lanes(before, engine.lane_wakes());

    let files = files(engine);
    let started = Instant::now();
    adapter.shutdown()?;
    let shutdown_ms = started.elapsed().as_secs_f64() * 1_000.0;

    let report = IdleReport {
        schema_version: 1,
        system,
        semantic: config.semantic,
        files,
        idle_seconds,
        idle_cpu_ms,
        idle_wakes_per_second: total as f64 / idle_seconds,
        idle_lanes,
        new_file_ms,
        new_file_semantic_ms,
        shutdown_ms,
        soak_seconds,
        soak_steps,
        soak_lanes,
    };
    let artifacts = ArtifactDir::new(Path::new(parsed.required("--output")?))?;
    artifacts.write_json("idle.json", &report)?;
    artifacts.commit()?;
    println!(
        "idle: {:.2} lane wake-ups/s, {:?} ms CPU in {:.0} s",
        report.idle_wakes_per_second, report.idle_cpu_ms, report.idle_seconds
    );
    Ok(())
}

#[allow(clippy::needless_pass_by_value)] // passed to `map_err`
fn io(error: std::io::Error) -> Failure {
    Failure::engine(format!("the test folder could not be used: {error}"))
}

fn engine_error(error: impl std::fmt::Display) -> Failure {
    Failure::engine(error.to_string())
}

fn write(folder: &Path, name: &str, seed: u64) -> Result<()> {
    let text = format!(
        "note {seed} about the maintenance contract\n\
         reference number {} of the archive\n",
        seed.wrapping_mul(0x9e37_79b9_7f4a_7c15)
    );
    std::fs::write(folder.join(name), text).map_err(io)
}

fn lanes(before: [LaneWakes; 3], after: [LaneWakes; 3]) -> Vec<LaneReport> {
    ["fast", "semantic"]
        .into_iter()
        .zip(before.iter().zip(&after))
        .map(|(lane, (before, after))| LaneReport {
            lane,
            wakes: Wakes {
                announced: after.announced - before.announced,
                deadline: after.deadline - before.deadline,
                safety: after.safety - before.safety,
                missed: after.missed - before.missed,
            },
        })
        .collect()
}

/// Indexed and embedded files of the text channel. It reads the status, which
/// wakes no lane; a search would.
fn coverage(engine: &Engine) -> (u64, u64) {
    let status = engine.index_control().status();
    status
        .coverage
        .first()
        .map_or((0, 0), |text| (text.files_total, text.files_complete))
}

fn files(engine: &Engine) -> u64 {
    coverage(engine).0
}

fn wait(what: &str, mut done: impl FnMut() -> bool) -> Result<()> {
    let started = Instant::now();
    while !done() {
        if started.elapsed() > LIMIT {
            return Err(Failure::engine(format!("no result in time: {what}")));
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    Ok(())
}

fn settled(engine: &Engine) -> Result<()> {
    wait("the queue did not drain", || {
        let status = engine.index_control().status();
        status.queued_since_ms.is_none()
            && status
                .lanes
                .iter()
                .all(|lane| lane.pending == 0 && lane.in_flight == 0)
    })
}

fn delays(
    engine: &Engine,
    folder: &Path,
    samples: u64,
    semantic: bool,
) -> Result<(Vec<f64>, Vec<f64>)> {
    let (mut text, mut vectors) = (Vec::new(), Vec::new());
    for sample in 0..samples {
        // Different places in a poll interval, and long enough for the lanes to
        // be asleep again.
        std::thread::sleep(Duration::from_millis(1_500 + sample * 37 % 1_000));
        let (before, embedded) = coverage(engine);
        write(folder, &format!("new-{sample}.txt"), 10_000 + sample)?;
        let started = Instant::now();
        wait("a new file", || files(engine) > before)?;
        text.push(started.elapsed().as_secs_f64() * 1_000.0);
        if semantic {
            wait("the vectors of a new file", || {
                coverage(engine).1 > embedded
            })?;
            vectors.push(started.elapsed().as_secs_f64() * 1_000.0);
        }
    }
    text.sort_by(f64::total_cmp);
    vectors.sort_by(f64::total_cmp);
    Ok((text, vectors))
}

/// Changes, searches, pauses, and files that cannot be read for a moment, with
/// quiet times between them. Every step ends with a drained queue.
fn soak(adapter: &EngineAdapter, folder: &Path, length: Duration) -> Result<u64> {
    let engine = adapter.engine();
    let started = Instant::now();
    let mut random = 0x2545_f491_4f6c_dd1d_u64;
    let mut step = 0_u64;
    while started.elapsed() < length {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        let name = format!("soak-{}.txt", random >> 8 & 63);
        match random % 6 {
            0 | 1 => write(folder, &name, 100_000 + step)?,
            2 => {
                let _ = std::fs::remove_file(folder.join(&name));
            }
            3 => {
                let _ = std::fs::rename(folder.join(&name), folder.join(format!("moved-{name}")));
            }
            4 => {
                let request = SearchRequest {
                    query: "maintenance contract".into(),
                    limit: Some(10),
                    utc_offset_minutes: None,
                    typing: false,
                };
                adapter.final_list(&request, SearchOptions::default())?;
            }
            _ => {
                let control = engine.index_control();
                control
                    .set_mode(GovernorMode::Paused)
                    .map_err(engine_error)?;
                write(folder, &name, 100_000 + step)?;
                std::thread::sleep(Duration::from_millis(random >> 16 & 2_047));
                control
                    .set_mode(GovernorMode::Default)
                    .map_err(engine_error)?;
            }
        }
        if step.is_multiple_of(11) {
            unreadable_for_a_moment(folder, step)?;
        }
        // The watcher batches changes before the queue sees them.
        std::thread::sleep(Duration::from_secs(1));
        settled(engine)?;
        step += 1;
        let left = length.saturating_sub(started.elapsed());
        std::thread::sleep(Duration::from_millis(random >> 24 & 16_383).min(left));
    }
    Ok(step)
}

/// A file that another program holds, which the fast lane has to try again.
fn unreadable_for_a_moment(folder: &Path, step: u64) -> Result<()> {
    let name = format!("held-{step}.txt");
    write(folder, &name, 200_000 + step)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(folder.join(&name));
        std::thread::sleep(Duration::from_secs(3));
        drop(held);
    }
    Ok(())
}
