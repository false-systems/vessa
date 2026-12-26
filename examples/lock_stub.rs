//! Test helper for the lock choreography in `tests/digest.rs`
//! (`collect_lock_takeover`). AGENTS.md rules this repository Rust only, so
//! the stub `git` that holds a collect inside its critical section is this
//! program, not a generated shell script with polling and arithmetic.
//!
//! Spawned as `git` on a collect's whole PATH (a symlink to this binary),
//! with `VESSA_LOCK_STUB_WHO` and `VESSA_LOCK_STUB_ROOT` set by the test: it
//! marks its entry into the critical section, waits bounded for its release
//! file, marks its leave, and answers like git in no repository. The wait's
//! iteration bound — not a liveness probe — is the safety net against a dead
//! test harness: the `Collects` guard writes every release file on any normal
//! or panic exit, and a harness killed outright leaves each stub waiting at
//! most the bound before it exits on its own.

use std::path::PathBuf;
use std::time::Duration;

fn main() {
    let who = std::env::var("VESSA_LOCK_STUB_WHO").expect("VESSA_LOCK_STUB_WHO");
    let root = PathBuf::from(std::env::var("VESSA_LOCK_STUB_ROOT").expect("VESSA_LOCK_STUB_ROOT"));
    let marker = |kind: &str| root.join(format!("{kind}-{who}"));
    std::fs::write(marker("entered"), b"x").expect("entered marker");
    for _ in 0..6000 {
        if marker("go").exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    std::fs::write(marker("left"), b"x").expect("left marker");
    eprintln!("fatal: not a git repository (or any of the parent directories): .git");
    std::process::exit(128);
}
