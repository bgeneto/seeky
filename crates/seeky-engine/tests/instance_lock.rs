//! The instance lock and a second process (SPEC-0007-R13). These tests have a
//! program of their own: on Linux a process that is just being started holds
//! the open files of its parent for a moment, and with them the lock of any
//! other test that runs beside it.

mod common;

use common::{TestDir, lexical_engine};
use seeky_engine::Engine;
use seeky_engine::indexing::{InstanceLock, InstanceLockError};
use std::path::PathBuf;
use std::sync::Arc;

/// Set only in the child process `advisory_lock_is_released_on_shutdown_and_on_kill`
/// spawns: the data directory whose engine the child opens and then holds.
const LOCK_HOLDER_DATA_DIR: &str = "SEEKY_TEST_LOCK_HOLDER_DATA_DIR";
const LOCK_HELD: &str = "seeky-test-lock-held";

/// The child half of the kill test. In a normal run the variable is unset and
/// this test does nothing; in the child it opens the engine, reports that the
/// lock is held, and blocks on stdin until the parent kills it.
#[test]
fn lock_holder_child_process() -> common::TestResult {
    use std::io::Write;
    let Some(data_dir) = std::env::var_os(LOCK_HOLDER_DATA_DIR) else {
        return Ok(());
    };
    let config = seeky_engine::EngineConfig {
        data_dir: PathBuf::from(data_dir),
        resource_dir: None,
    };
    let engine = Engine::open_lexical_for_test(config, Arc::new(common::NoopEvents))?;
    let mut stdout = std::io::stdout();
    writeln!(stdout, "{LOCK_HELD}")?;
    stdout.flush()?;
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R13: the lock is released both when the session closes and when
// its process is killed without a shutdown, so the next open succeeds.
#[test]
fn advisory_lock_is_released_on_shutdown_and_on_kill() -> common::TestResult {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};

    let test_dir = TestDir::new("lock-kill")?;
    let data_dir = test_dir.join("data");
    lexical_engine(&test_dir, Arc::new(common::NoopEvents))?.shutdown()?;

    let mut child = Command::new(std::env::current_exe()?)
        .args(["--exact", "lock_holder_child_process", "--nocapture"])
        .env(LOCK_HOLDER_DATA_DIR, &data_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let stdout = child.stdout.take().ok_or("child stdout")?;
    // Reads until the child reports the lock; EOF (a child that failed to
    // open) ends the scan instead of hanging.
    let held = BufReader::new(stdout)
        .lines()
        .map_while(Result::ok)
        .any(|line| line.trim() == LOCK_HELD);
    if !held {
        let _ = child.kill();
        let _ = child.wait();
        return Err("the child process never held the lock".into());
    }
    let refused = InstanceLock::acquire(&data_dir);
    assert!(
        matches!(refused, Err(InstanceLockError::Held)),
        "the child holds the lock while it runs"
    );

    child.kill()?;
    child.wait()?;
    let after_kill = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    after_kill.shutdown()?;
    Ok(())
}
