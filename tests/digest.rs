//! `vessa collect` and `vessa digest`: the snapshot, and what happened
//! since the person last looked.

use std::path::PathBuf;
use std::process::{Command, Output};

fn now() -> chrono::DateTime<chrono::Utc> {
    chrono::DateTime::from_timestamp(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64,
        0,
    )
    .unwrap()
}

fn temp(name: &str) -> PathBuf {
    // A counter apart from the clock: two tests that make a folder in the
    // same nanosecond must not share it.
    static CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let call = CALLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    std::env::temp_dir().join(format!(
        "vessa-digest-test-{}-{}-{call}-{name}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}

/// `vessa` as a person's shell runs it: no agent marker set, so a digest
/// may move its cursor.
fn vessa(args: &[&str], state: &std::path::Path, input: &str) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_vessa"));
    command
        .args(args)
        .arg("--input")
        .arg(input)
        .env("XDG_STATE_HOME", state)
        .env_remove("HOME");
    for marker in [
        "TOIMIJA_SESSION",
        "TOIMIJA_RUN",
        "CLAUDECODE",
        "CLAUDE_CODE_ENTRYPOINT",
        "CLAUDE_CODE_SESSION_ID",
        "CODEX_THREAD_ID",
        "CODEX_SESSION_ID",
        "CODEX_CI",
        "CODEX_SANDBOX",
        "CODEX_SANDBOX_NETWORK_DISABLED",
        "CODEX_MANAGED_BY_NPM",
        "PI_SESSION_ID",
        "PI_CODING_AGENT",
        "OPENCODE",
        "OPENCODE_SESSION_ID",
        "AI_AGENT",
    ] {
        command.env_remove(marker);
    }
    command.output().unwrap()
}

/// A Claude-shaped transcript: one session, started `hours_ago`, one usage
/// record a minute after its start, recording input and output only.
fn transcript(dir: &std::path::Path, id: &str, hours_ago: i64, input: u64, output: u64) -> PathBuf {
    transcript_usage(
        dir,
        id,
        hours_ago,
        serde_json::json!({"input_tokens": input, "output_tokens": output}),
    )
}

/// The same, with the usage record as given.
fn transcript_usage(
    dir: &std::path::Path,
    id: &str,
    hours_ago: i64,
    usage: serde_json::Value,
) -> PathBuf {
    let start = now().timestamp() - hours_ago * 3_600;
    let at = chrono::DateTime::from_timestamp(start, 0)
        .unwrap()
        .to_rfc3339();
    let later = chrono::DateTime::from_timestamp(start + 60, 0)
        .unwrap()
        .to_rfc3339();
    let user = serde_json::json!({
        "type": "user", "uuid": format!("u-{id}"), "sessionId": id,
        "cwd": format!("/work/{id}"), "timestamp": at,
        "message": {"role": "user", "content": "hi"}
    });
    let assistant = serde_json::json!({
        "type": "assistant", "uuid": format!("a-{id}"), "requestId": format!("r-{id}"), "sessionId": id,
        "timestamp": later,
        "message": {
            "id": format!("m-{id}"), "role": "assistant", "model": "demo-model",
            "content": [{"type": "text", "text": "done"}],
            "usage": usage
        }
    });
    let file = dir.join(format!("{id}.jsonl"));
    std::fs::write(&file, format!("{user}\n{assistant}\n")).unwrap();
    file
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

#[test]
fn collect_writes_the_snapshot_and_digest_reads_it() {
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    transcript(&given, "fresh", 1, 1_400_000, 302_000);
    // Three days old: kept in the snapshot, outside a first digest's day.
    transcript(&given, "older", 72, 900, 100);

    let out = vessa(&["collect"], &state, given.to_str().unwrap());
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        stdout(&out).starts_with("vessa: collected 2 sessions"),
        "{}",
        stdout(&out)
    );
    let snapshot: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(state.join("vessa/collected.json")).unwrap())
            .unwrap();
    assert_eq!(snapshot["schema"], "vessa-collected.v4");
    assert_eq!(snapshot["sessions"].as_array().unwrap().len(), 2);
    assert_eq!(snapshot["unplaced"], 0);
    for session in snapshot["sessions"].as_array().unwrap() {
        assert!(session["last_at"].is_string());
        assert!(!session
            .as_object()
            .unwrap()
            .keys()
            .any(|key| key.contains("tokens")));
    }

    // A first digest: the last day only, so the older session waits.
    let out = vessa(&["digest", "--no-collect"], &state, given.to_str().unwrap());
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let said = stdout(&out);
    assert!(said.contains("fresh"), "{said}");
    assert!(!said.contains("older"), "{said}");
    assert!(said.contains("by agent: claude: 1 session"), "{said}");
    // A piped stdout is not a person at a terminal: no cursor moves.
    assert!(!state.join("vessa/digest.json").exists());

    // Asked with --since, the whole week answers, and nothing moves.
    let out = vessa(
        &["digest", "--no-collect", "--since", "7d"],
        &state,
        given.to_str().unwrap(),
    );
    let said = stdout(&out);
    assert!(said.contains("older"), "{said}");
    assert!(!state.join("vessa/digest.json").exists());
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}

#[test]
fn a_digest_uses_timestamps_even_without_measurement() {
    let state = temp("clock");
    let given = temp("no-counts");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    transcript_usage(&given, "recent", 1, serde_json::Value::Null);
    let out = vessa(&["collect"], &state, given.to_str().unwrap());
    assert!(out.status.success(), "{out:?}");
    let out = vessa(
        &["digest", "--no-collect", "--json"],
        &state,
        given.to_str().unwrap(),
    );
    assert!(out.status.success(), "{out:?}");
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["by_agent"][0]["sessions"], 1);
    assert!(!report.to_string().contains("_tokens"));
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}

#[test]
fn a_digest_reads_its_window_from_its_cursor() {
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    transcript(&given, "fresh", 1, 1_400_000, 302_000);
    transcript(&given, "older", 72, 900, 100);
    vessa(&["collect"], &state, given.to_str().unwrap());
    // A cursor from three days ago: the older session is in the window.
    std::fs::write(
        state.join("vessa/digest.json"),
        serde_json::to_string_pretty(&serde_json::json!({
            "schema": "vessa-digest-cursor.v1",
            "at": chrono::DateTime::from_timestamp(now().timestamp() - 96 * 3_600, 0)
                .unwrap()
                .to_rfc3339(),
            "shown_at": "2001-01-01T00:00:00+00:00"
        }))
        .unwrap(),
    )
    .unwrap();
    let out = vessa(
        &["digest", "--no-collect", "--json"],
        &state,
        given.to_str().unwrap(),
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let record: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(record["schema"], "vessa-digest.v2");
    assert_eq!(record["sessions"].as_array().unwrap().len(), 2);
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}

#[test]
fn a_stale_snapshot_is_collected_by_the_digest_itself() {
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    transcript(&given, "fresh", 0, 1_400_000, 302_000);
    // A snapshot from an hour ago that holds nothing.
    std::fs::create_dir_all(state.join("vessa")).unwrap();
    std::fs::write(
        state.join("vessa/collected.json"),
        serde_json::to_string(&serde_json::json!({
            "schema": "vessa-collected.v4",
            "at": chrono::DateTime::from_timestamp(now().timestamp() - 3_600, 0)
                .unwrap()
                .to_rfc3339(),
            "sessions": [],
            "unplaced": 0,
            "warnings": []
        }))
        .unwrap(),
    )
    .unwrap();
    let out = vessa(&["digest"], &state, given.to_str().unwrap());
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let said = stdout(&out);
    assert!(said.contains("fresh"), "{said}");
    // The digest's collect refreshed the snapshot.
    let snapshot: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(state.join("vessa/collected.json")).unwrap())
            .unwrap();
    let ids: Vec<&str> = snapshot["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|session| session["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        vec!["fresh"],
        "the snapshot holds exactly the given sessions"
    );
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}

/// A snapshot an hour old, as this vessa writes them, holding nothing.
fn an_hour_old_snapshot(state: &std::path::Path) -> String {
    let an_hour_ago = chrono::DateTime::from_timestamp(now().timestamp() - 3_600, 0)
        .unwrap()
        .to_rfc3339();
    std::fs::create_dir_all(state.join("vessa")).unwrap();
    std::fs::write(
        state.join("vessa/collected.json"),
        serde_json::to_string(&serde_json::json!({
            "schema": "vessa-collected.v4", "at": an_hour_ago,
            "sessions": [], "unplaced": 0, "warnings": [], "waiting": 0,
            "now": {"owners": [], "pull_requests": [], "more": false,
                    "total": null, "warning": null}
        }))
        .unwrap(),
    )
    .unwrap();
    an_hour_ago
}

/// A git for one test, in a folder of its own: it waits `seconds`, then
/// says the folder is in no repository. A collect that asks it is slow.
#[cfg(unix)]
fn slow_git(seconds: f64) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let bin = temp("slow-git");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(
        bin.join("git"),
        format!(
            "#!/bin/sh\n/bin/sleep {seconds}\necho 'fatal: not a git repository (or any of the parent directories): .git' >&2\nexit 128\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(bin.join("git"), std::fs::Permissions::from_mode(0o755)).unwrap();
    bin
}

/// Wait until no collect holds the lock in `state`, so a test does not
/// remove a folder a collect still writes in. Under D-18 the rendezvous file
/// may remain after its owner exits, so presence is not ownership: probe the
/// native lock on an open descriptor instead.
#[cfg(unix)]
fn until_no_collect(state: &std::path::Path) {
    let path = state.join("vessa/collect.lock");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(40);
    loop {
        match std::fs::File::options().read(true).write(true).open(&path) {
            Ok(file) => match file.try_lock() {
                Ok(()) => return,
                Err(std::fs::TryLockError::WouldBlock) => {}
                Err(std::fs::TryLockError::Error(error)) => {
                    panic!("cannot probe {}: {error}", path.display())
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
            Err(error) => panic!("cannot open {}: {error}", path.display()),
        }
        assert!(
            std::time::Instant::now() < deadline,
            "a collect still holds {}",
            path.display()
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// A digest that shows an old snapshot while its collect goes on says so in
/// its JSON too, with the snapshot's age: before, only the text said it,
/// and a program reading `--json` took an hour-old snapshot as current.
#[cfg(unix)]
#[test]
fn the_json_says_a_collect_is_still_running_and_how_old_the_snapshot_is() {
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    // A session in a folder that exists: the collect asks git of it, and
    // this git takes longer than a digest waits.
    session_in(&given, "slow", &given);
    let an_hour_ago = an_hour_old_snapshot(&state);
    let bin = slow_git(12.0);
    let out = vessa_with(&bin, &["digest", "--json"], &state, given.to_str().unwrap());
    // A refresh still running is no failure: the snapshot's own gaps
    // (none) decide the exit.
    assert_eq!(out.status.code(), Some(0));
    let record: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(record["collected_at"], an_hour_ago.as_str());
    assert_eq!(record["collect_pending"], true, "{record}");
    assert_eq!(
        record["collect_unfinished"], "a collect goes on in the background",
        "{record}"
    );
    let age = record["snapshot_age_seconds"].as_i64().unwrap();
    assert!((3_600..3_700).contains(&age), "{age}");
    until_no_collect(&state);
    // As it is, asked with --no-collect: nothing pending, and its age.
    let out = vessa(
        &["digest", "--no-collect", "--json"],
        &state,
        given.to_str().unwrap(),
    );
    let record: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(record["collect_pending"], false, "{record}");
    assert!(record["collect_unfinished"].is_null(), "{record}");
    assert!(
        record["snapshot_age_seconds"].as_i64().is_some(),
        "{record}"
    );
    for dir in [state, given, bin] {
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// A collect the digest started that ends without a snapshot (here a live
/// OS-lock holder makes the refresh end busy) is not one still running: the
/// digest stops waiting, says so, and its JSON says nothing is pending.
#[cfg(unix)]
#[test]
fn a_collect_that_ended_without_a_snapshot_is_not_pending() {
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    transcript(&given, "fresh", 0, 10, 10);
    an_hour_old_snapshot(&state);
    // Hold the native lock, rather than merely creating an unlocked file:
    // under D-18 the latter is a dead holder and is recoverable immediately.
    let held = std::fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(state.join("vessa/collect.lock"))
        .unwrap();
    held.try_lock().unwrap();
    let started = std::time::Instant::now();
    let out = vessa(&["digest", "--json"], &state, given.to_str().unwrap());
    // A refresh that failed is a gap, whatever the old snapshot holds.
    assert_eq!(out.status.code(), Some(4));
    let record: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(record["collect_pending"], false, "{record}");
    assert!(
        record["collect_unfinished"]
            .as_str()
            .is_some_and(|why| why.contains("ended without a new snapshot")),
        "{record}"
    );
    assert!(
        started.elapsed() < std::time::Duration::from_secs(8),
        "no need to wait for a collect that ended"
    );
    let out = vessa(&["digest"], &state, given.to_str().unwrap());
    assert_eq!(out.status.code(), Some(4));
    let said = stdout(&out);
    assert!(
        said.contains("the collect this digest started ended without a new snapshot"),
        "{said}"
    );
    assert!(said.contains("not all read: no fresh snapshot"), "{said}");
    assert!(!said.contains("goes on in the background"), "{said}");
    drop(held);
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}

/// The snapshot's age is taken when the digest shows it, not before its
/// collect: a snapshot whose collect began after the digest read the clock
/// is not from the future. Each try starts the digest just before a second
/// begins, so the collect it starts reads the clock in the next one.
#[test]
fn a_fresh_snapshots_age_is_never_negative() {
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    transcript(&given, "fresh", 0, 10, 10);
    for _ in 0..6 {
        an_hour_old_snapshot(&state);
        let into_second = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .subsec_millis();
        std::thread::sleep(std::time::Duration::from_millis(u64::from(
            (1_990 - into_second) % 1_000,
        )));
        let out = vessa(&["digest", "--json"], &state, given.to_str().unwrap());
        let record: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(record["collect_pending"], false, "{record}");
        let age = record["snapshot_age_seconds"].as_i64().unwrap();
        assert!(
            (0..5).contains(&age),
            "age {age}: {}",
            record["collected_at"]
        );
        until_no_collect(&state);
    }
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}

/// A snapshot an older vessa wrote is not shown as this one's: its counts
/// followed other rules (what waits was zero when it could not be read,
/// the proof was a local branch's). The digest collects instead, or, told
/// not to, says nothing was collected.
#[test]
fn an_older_snapshot_is_not_shown_as_current() {
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(state.join("vessa")).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    std::fs::write(
        state.join("vessa/collected.json"),
        serde_json::to_string(&serde_json::json!({
            "schema": "vessa-collected.v1", "at": now().to_rfc3339(),
            "sessions": [], "unplaced": 0, "warnings": [], "waiting": 0,
            "repos": [{"name": "widget", "root": "/work/widget", "proof": "proven",
                       "ahead": 0, "behind": 22, "warning": null}]
        }))
        .unwrap(),
    )
    .unwrap();
    let out = vessa(
        &["digest", "--no-collect", "--json"],
        &state,
        given.to_str().unwrap(),
    );
    assert_eq!(out.status.code(), Some(4));
    let record: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(record["collected"], false, "{record}");
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}

#[test]
fn nothing_collected_yet_is_said_and_nothing_is_invented() {
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    let out = vessa(&["digest", "--no-collect"], &state, given.to_str().unwrap());
    assert_eq!(out.status.code(), Some(4));
    assert!(
        stdout(&out).contains("nothing was collected yet"),
        "{}",
        stdout(&out)
    );
    let out = vessa(
        &["digest", "--no-collect", "--json"],
        &state,
        given.to_str().unwrap(),
    );
    assert_eq!(out.status.code(), Some(4));
    let record: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(record["collected"], false);
    assert_eq!(record["collect_pending"], false, "{record}");
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}

#[cfg(unix)]
#[test]
fn one_collect_at_a_time_and_a_dead_holders_lock_is_recovered() {
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    transcript(&given, "fresh", 0, 10, 10);
    std::fs::create_dir_all(state.join("vessa")).unwrap();
    let stale = state.join("vessa/collect.lock");
    // A real descriptor holds the OS lock now.  Age its mtime deliberately:
    // D-18 forbids using that age to take a live holder's lock over.
    let held = std::fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&stale)
        .unwrap();
    held.try_lock().unwrap();
    held.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(11 * 60))
        .unwrap();
    let out = vessa(&["collect"], &state, given.to_str().unwrap());
    assert_eq!(out.status.code(), Some(75));
    assert!(
        stdout(&out).is_empty()
            && String::from_utf8_lossy(&out.stderr).contains("a collect is running already"),
        "{} / {}",
        stdout(&out),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!state.join("vessa/collected.json").exists());
    // Closing the descriptor is the same lock-release event as process
    // death. The remaining unlocked file is recovered, not trusted as a
    // live owner. It may remain as a rendezvous: ownership is the OS lock,
    // and no owner unlinks a path that a successor may have replaced.
    drop(held);
    let out = vessa(&["collect"], &state, given.to_str().unwrap());
    assert_eq!(out.status.code(), Some(0));
    assert!(state.join("vessa/collected.json").exists());
    let recovered = std::fs::File::options()
        .read(true)
        .write(true)
        .open(&stale)
        .unwrap();
    recovered.try_lock().unwrap();
    drop(recovered);
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}

#[test]
fn what_cannot_be_read_is_counted_never_hidden() {
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    transcript(&given, "fresh", 0, 10, 10);
    // A session no record places in time, and a source that is not there.
    std::fs::write(
        given.join("unplaced.jsonl"),
        concat!(
            "{\"type\":\"user\",\"uuid\":\"u9\",\"sessionId\":\"s-none\",\"cwd\":\"/work/x\",",
            "\"message\":{\"role\":\"user\",\"content\":\"hi\"}}\n"
        ),
    )
    .unwrap();
    let missing = given.join("missing.jsonl");
    let mut command = Command::new(env!("CARGO_BIN_EXE_vessa"));
    command
        .args(["collect", "--input", given.to_str().unwrap()])
        .arg("--input")
        .arg(missing.to_str().unwrap())
        .env("XDG_STATE_HOME", &state)
        .env_remove("HOME");
    for marker in [
        "PI_SESSION_ID",
        "CLAUDECODE",
        "CODEX_SESSION_ID",
        "AI_AGENT",
    ] {
        command.env_remove(marker);
    }
    let out = command.output().unwrap();
    assert_eq!(out.status.code(), Some(4));
    let out = vessa(
        &["digest", "--no-collect", "--json"],
        &state,
        given.to_str().unwrap(),
    );
    assert_eq!(out.status.code(), Some(4));
    let record: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(record["unplaced"], 1);
    assert_eq!(record["warnings"].as_array().unwrap().len(), 1);
    let out = vessa(&["digest", "--no-collect"], &state, given.to_str().unwrap());
    assert!(stdout(&out).contains("not all read:"), "{}", stdout(&out));
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}

#[test]
fn the_digest_names_the_work_and_what_waits() {
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    transcript(&given, "fresh", 0, 1_400_000, 302_000);
    // A git repository the session ran in: sykli says its main is proven.
    let repo = temp("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git_init(&repo);
    commit_base(&repo);
    let cwd = repo.display().to_string();
    let at = chrono::DateTime::from_timestamp(now().timestamp(), 0)
        .unwrap()
        .to_rfc3339();
    let user = serde_json::json!({
        "type": "user", "uuid": "u-r", "sessionId": "in-a-repo",
        "cwd": cwd, "timestamp": at,
        "message": {"role": "user", "content": "hi"}
    });
    // With its usage recorded: a session without any is read only in part,
    // and this test is about the work, not about gaps.
    let assistant = serde_json::json!({
        "type": "assistant", "uuid": "a-r", "requestId": "r-r", "sessionId": "in-a-repo",
        "timestamp": at,
        "message": {
            "id": "m-r", "role": "assistant", "model": "demo-model",
            "content": [{"type": "text", "text": "done"}],
            "usage": {"input_tokens": 1, "output_tokens": 1}
        }
    });
    std::fs::write(given.join("repo.jsonl"), format!("{user}\n{assistant}\n")).unwrap();
    // The sykli of the test: origin's main passed.
    let fake = temp("bin");
    std::fs::create_dir_all(&fake).unwrap();
    fake_sykli(&fake);
    // Three proposals wait for the person.
    std::fs::create_dir_all(state.join("ohjaa/proposals/mine")).unwrap();
    for name in ["a.md", "b.md", "c.md"] {
        std::fs::write(state.join("ohjaa/proposals/mine").join(name), "x").unwrap();
    }

    let path = std::env::var_os("PATH").unwrap();
    let run = |args: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_vessa"));
        command
            .args(args)
            .arg("--input")
            .arg(given.to_str().unwrap())
            .env("XDG_STATE_HOME", &state)
            .env("PATH", {
                let mut paths = std::env::split_paths(&path).collect::<Vec<_>>();
                paths.insert(0, fake.clone());
                std::env::join_paths(paths).unwrap()
            })
            .env_remove("HOME");
        for marker in [
            "TOIMIJA_SESSION",
            "TOIMIJA_RUN",
            "CLAUDECODE",
            "CLAUDE_CODE_ENTRYPOINT",
            "CLAUDE_CODE_SESSION_ID",
            "CODEX_THREAD_ID",
            "CODEX_SESSION_ID",
            "CODEX_CI",
            "CODEX_SANDBOX",
            "CODEX_SANDBOX_NETWORK_DISABLED",
            "CODEX_MANAGED_BY_NPM",
            "PI_SESSION_ID",
            "PI_CODING_AGENT",
            "OPENCODE",
            "OPENCODE_SESSION_ID",
            "AI_AGENT",
        ] {
            command.env_remove(marker);
        }
        command.output().unwrap()
    };

    let out = run(&["collect"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = run(&["digest", "--no-collect"]);
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        said.contains(&format!(
            "{}  origin/main 973f6a7 proven",
            repo.file_name().unwrap().to_string_lossy()
        )),
        "the digest must name the repository and its proof: {said}"
    );
    assert!(
        said.contains("waiting for you: 3 proposal files in ohjaa"),
        "the digest must count what waits: {said}"
    );
    // The line carries what waits, from the fresh snapshot.
    let out = run(&["line", "--always"]);
    let line = String::from_utf8_lossy(&out.stdout);
    assert!(
        line.contains("3 waiting for you (vessa digest)"),
        "the line must carry what waits: {line}"
    );
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
    std::fs::remove_dir_all(repo).unwrap();
    std::fs::remove_dir_all(fake).unwrap();
}

/// What waits is counted as `ohjaa review --list` lists it: the `.md` files
/// directly in ohjaa's proposals folders for `mine` and `machine`, and in
/// each repository's folder under `repo`. Before, every file below the
/// proposals folder counted, `.DS_Store` and a half-written `.tmp` too, and
/// a folder that could not be read counted as none waiting.
#[test]
fn proposals_are_counted_as_ohjaa_lists_them() {
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    transcript_usage(
        &given,
        "fresh",
        0,
        serde_json::json!({"input_tokens": 1, "output_tokens": 1,
            "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0}),
    );
    let proposals = state.join("ohjaa/proposals");
    for (folder, files) in [
        ("mine", &["a.md", ".DS_Store", "b.md.tmp", "notes.txt"][..]),
        ("mine/older", &["c.md"][..]),
        ("machine", &["d.md"][..]),
        ("repo/L1dvcmsvd2lkZ2V0", &["e.md", "f.md"][..]),
        // ohjaa keeps no `ours` scope: nothing there is listed.
        ("ours", &["g.md"][..]),
    ] {
        std::fs::create_dir_all(proposals.join(folder)).unwrap();
        for file in files {
            std::fs::write(proposals.join(folder).join(file), "x").unwrap();
        }
    }
    let out = vessa(&["collect"], &state, given.to_str().unwrap());
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = vessa(
        &["digest", "--no-collect", "--since", "24h"],
        &state,
        given.to_str().unwrap(),
    );
    let said = stdout(&out);
    assert!(
        said.contains("waiting for you: 4 proposal files in ohjaa"),
        "{said}"
    );

    // A proposals folder that cannot be read as one is a gap: unknown,
    // said, exit 4, never none waiting.
    std::fs::remove_dir_all(proposals.join("machine")).unwrap();
    std::fs::write(proposals.join("machine"), "not a folder").unwrap();
    let out = vessa(&["collect"], &state, given.to_str().unwrap());
    assert_eq!(out.status.code(), Some(4));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("ohjaa's proposals"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = vessa(
        &["digest", "--no-collect", "--since", "24h", "--json"],
        &state,
        given.to_str().unwrap(),
    );
    assert_eq!(out.status.code(), Some(4));
    let record: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    // What was read is counted, never null: a floor, and why it is one.
    assert_eq!(record["waiting"], 3, "{record}");
    assert!(record["waiting_unread"].is_string(), "{record}");
    let out = vessa(
        &["digest", "--no-collect", "--since", "24h"],
        &state,
        given.to_str().unwrap(),
    );
    let said = stdout(&out);
    assert!(
        said.contains("waiting for you: at least 3 proposal files in ohjaa"),
        "{said}"
    );
    assert!(
        said.contains("not all read: proposals not all read"),
        "{said}"
    );
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}

/// A proposal entry that cannot be looked at is a gap, never a file or a
/// folder that is not there: before, `is_file` and `is_dir` read an error
/// as "no", so a folder vessa could list but not look into counted none.
#[cfg(unix)]
#[test]
fn a_proposal_entry_that_cannot_be_looked_at_is_a_gap() {
    use std::os::unix::fs::PermissionsExt;
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    transcript_usage(
        &given,
        "fresh",
        0,
        serde_json::json!({"input_tokens": 1, "output_tokens": 1,
            "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0}),
    );
    let proposals = state.join("ohjaa/proposals");
    // `mine` holds a file, `repo` a repository's folder; each is made
    // readable but not searchable: listed, but nothing in it looked at.
    for (folder, entry) in [("mine", "a.md"), ("repo", "L1dvcmsvd2lkZ2V0")] {
        let dir = proposals.join(folder);
        std::fs::create_dir_all(&dir).unwrap();
        if folder == "repo" {
            std::fs::create_dir_all(dir.join(entry)).unwrap();
            std::fs::write(dir.join(entry).join("b.md"), "x").unwrap();
        } else {
            std::fs::write(dir.join(entry), "x").unwrap();
        }
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o600)).unwrap();
        if std::fs::metadata(dir.join(entry)).is_ok() {
            // Permissions do not hold here (run as root): nothing to show.
            eprintln!("{folder}: permissions are not enforced here");
        } else {
            let out = vessa(&["collect"], &state, given.to_str().unwrap());
            assert_eq!(out.status.code(), Some(4), "{folder}: {}", stdout(&out));
            let out = vessa(
                &["digest", "--no-collect", "--since", "24h", "--json"],
                &state,
                given.to_str().unwrap(),
            );
            let record: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(record["waiting"], 0, "{folder}: {record}");
            assert!(record["waiting_unread"].is_string(), "{folder}: {record}");
        }
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}

/// A session read only in part (a malformed line in its transcript) is a gap
/// in the digest as it is in `vessa sessions`: counted, said, exit 4. Before,
/// `sessions` exited 4 on the same file while `collect` and `digest` exited 0
/// and said nothing.
#[test]
fn a_session_read_in_part_is_a_gap_never_an_all_clear() {
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    let file = transcript(&given, "part", 0, 10, 10);
    let mut written = std::fs::read_to_string(&file).unwrap();
    written.push_str("{not json\n");
    std::fs::write(&file, written).unwrap();
    let out = vessa(&["collect"], &state, given.to_str().unwrap());
    assert_eq!(out.status.code(), Some(4), "{}", stdout(&out));
    let out = vessa(
        &["digest", "--no-collect", "--json"],
        &state,
        given.to_str().unwrap(),
    );
    assert_eq!(out.status.code(), Some(4));
    let record: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(record["sessions"][0]["limitations"], 1);
    let out = vessa(&["digest", "--no-collect"], &state, given.to_str().unwrap());
    assert_eq!(out.status.code(), Some(4));
    assert!(
        stdout(&out).contains("not all read: 1 session with limitations"),
        "{}",
        stdout(&out)
    );
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}

/// The work is the repositories of the snapshot's sessions, not of every
/// transcript on disk: a session older than the snapshot keeps names no
/// repository (and costs no git call).
#[test]
fn the_work_is_the_snapshots_repositories_only() {
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    let mut roots = Vec::new();
    for (name, hours_ago) in [("recent", 1i64), ("old", 24 * 30)] {
        let repo = temp(name);
        std::fs::create_dir_all(&repo).unwrap();
        git_init(&repo);
        let start = now().timestamp() - hours_ago * 3_600;
        let at = |offset: i64| {
            chrono::DateTime::from_timestamp(start + offset, 0)
                .unwrap()
                .to_rfc3339()
        };
        let user = serde_json::json!({
            "type": "user", "uuid": format!("u-{name}"), "sessionId": name,
            "cwd": repo.display().to_string(), "timestamp": at(0),
            "message": {"role": "user", "content": "hi"}
        });
        let assistant = serde_json::json!({
            "type": "assistant", "uuid": format!("a-{name}"), "requestId": format!("r-{name}"),
            "sessionId": name, "timestamp": at(60),
            "message": {
                "id": format!("m-{name}"), "role": "assistant", "model": "demo-model",
                "content": [{"type": "text", "text": "done"}],
                "usage": {"input_tokens": 1, "output_tokens": 1}
            }
        });
        std::fs::write(
            given.join(format!("{name}.jsonl")),
            format!("{user}\n{assistant}\n"),
        )
        .unwrap();
        roots.push(repo);
    }
    vessa(&["collect"], &state, given.to_str().unwrap());
    let snapshot: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(state.join("vessa/collected.json")).unwrap())
            .unwrap();
    let named: Vec<String> = snapshot["repos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|repo| repo["name"].as_str().unwrap().to_owned())
        .collect();
    let name = |root: &PathBuf| root.file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(
        named,
        vec![name(&roots[0])],
        "only the recent session's repository"
    );
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
    for root in roots {
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn a_missing_sykli_is_said_not_guessed() {
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    let repo = temp("repo2");
    std::fs::create_dir_all(&repo).unwrap();
    git_init(&repo);
    let at = chrono::DateTime::from_timestamp(now().timestamp(), 0)
        .unwrap()
        .to_rfc3339();
    let user = serde_json::json!({
        "type": "user", "uuid": "u-r2", "sessionId": "in-a-repo2",
        "cwd": repo.display().to_string(), "timestamp": at,
        "message": {"role": "user", "content": "hi"}
    });
    // With its usage recorded, so the only gap is the missing sykli.
    let assistant = serde_json::json!({
        "type": "assistant", "uuid": "a-r2", "requestId": "r-r2", "sessionId": "in-a-repo2",
        "timestamp": at,
        "message": {
            "id": "m-r2", "role": "assistant", "model": "demo-model",
            "content": [{"type": "text", "text": "done"}],
            "usage": {"input_tokens": 1, "output_tokens": 1}
        }
    });
    std::fs::write(given.join("repo2.jsonl"), format!("{user}\n{assistant}\n")).unwrap();
    // A PATH with git but no sykli: the repository is found, its judge is
    // not, and that is said.
    let fake = temp("bin2");
    std::fs::create_dir_all(&fake).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("/usr/bin/git", fake.join("git")).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_vessa"))
        .args(["collect"])
        .arg("--input")
        .arg(given.to_str().unwrap())
        .env("XDG_STATE_HOME", &state)
        .env("PATH", &fake)
        .env_remove("HOME")
        .env_remove("PI_SESSION_ID")
        .output()
        .unwrap();
    // A repository no sykli judged is part of the snapshot not read: exit 4,
    // as the digest's own exit says of the same snapshot.
    assert_eq!(
        out.status.code(),
        Some(4),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let snapshot: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(state.join("vessa/collected.json")).unwrap())
            .unwrap();
    let repos = snapshot["repos"].as_array().unwrap();
    assert!(!repos.is_empty(), "the repository is still named");
    assert!(
        repos[0]["warning"]
            .as_str()
            .is_some_and(|why| why.contains("sykli")),
        "the missing sykli must be said: {repos:?}"
    );
    // The digest names the gap, and points where it is said: not an empty
    // list sent to a command that does not report it.
    let out = vessa(
        &["digest", "--no-collect", "--since", "24h"],
        &state,
        given.to_str().unwrap(),
    );
    assert_eq!(out.status.code(), Some(4));
    let said = stdout(&out);
    assert!(
        said.contains("not all read: 1 repository not judged (see the work)"),
        "{said}"
    );
    assert!(!said.contains("not all read:  ("), "{said}");
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
    std::fs::remove_dir_all(repo).unwrap();
    std::fs::remove_dir_all(fake).unwrap();
}

/// The commit the fake sykli names as origin's default branch: an empty
/// commit made the same way in every test repository ([`commit_base`]), so
/// git finds it there and its id is known.
const BASE: &str = "973f6a73b498795d3e454af0bc48f2e5805bf318";

/// `git init` for a test repository.
fn git_init(dir: &std::path::Path) {
    git_init_with(dir, &[]);
}

/// `git init` in `dir` with `env` set: SHA-1 objects whatever the
/// machine's default, so [`BASE`] is the same everywhere.
fn git_init_with(dir: &std::path::Path, env: &[(&str, &str)]) {
    let out = Command::new("git")
        .args(["init", "--quiet", "--object-format=sha1"])
        .envs(env.iter().copied())
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git init: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A machine whose git makes SHA-256 repositories by default still gets
/// [`BASE`]: the test repositories are SHA-1. Before, the fixture's commit
/// id came out otherwise there and every test that uses it failed.
#[test]
fn the_fixture_commit_is_the_same_whatever_gits_default() {
    let repo = temp("sha256-default");
    std::fs::create_dir_all(&repo).unwrap();
    git_init_with(&repo, &[("GIT_DEFAULT_HASH", "sha256")]);
    commit_base(&repo);
    std::fs::remove_dir_all(repo).unwrap();
}

/// Make [`BASE`] the commit HEAD points to in `repo`, with git's plumbing
/// only (no hook, no signature, no configuration of this machine), and
/// check its id.
fn commit_base(repo: &std::path::Path) {
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(repo)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Demo")
            .env("GIT_AUTHOR_EMAIL", "demo@example.org")
            .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00+00:00")
            .env("GIT_COMMITTER_NAME", "Demo")
            .env("GIT_COMMITTER_EMAIL", "demo@example.org")
            .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00+00:00")
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };
    let tree = git(&["mktree"]);
    let commit = git(&["commit-tree", &tree, "-m", "base"]);
    assert_eq!(commit, BASE, "the empty commit came out otherwise");
    git(&["update-ref", "HEAD", &commit]);
}

/// A sykli for one test, in `bin`: it keeps its arguments in `sykli-args`
/// and whether `SYKLI_COMMIT_STATUS_V2` was set in `sykli-env`, one line
/// each per invocation, and answers `status --json` with `sykli-answer` and
/// `status --commit REV --json` with `sykli-commit-answer`, each with that
/// file's `-stderr` on stderr and its `-exit` as its exit code when they
/// are there. To begin with, origin's `main` is at [`BASE`], and sykli says
/// it passed.
#[cfg(unix)]
fn fake_sykli(bin: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let branches = serde_json::json!({
        "schema": "sykli-branch-status.v1", "remote": "origin",
        "base": {"branch": "main", "commit": BASE},
        "branches": [{"branch": "main", "current": true, "commit": BASE, "proof": "proven",
                      "review": "-", "ahead": 0, "behind": 0}],
        "warnings": []
    });
    let commit = serde_json::json!({
        "schema": "sykli-commit-status.v1", "commit": BASE,
        "verdict": "passed", "conflict": null, "unreadable_runs": []
    });
    // Answers live in files beside the script, which finds them from its
    // own path: no path or answer is put into shell text.
    std::fs::write(bin.join("sykli-answer"), branches.to_string()).unwrap();
    std::fs::write(bin.join("sykli-commit-answer"), commit.to_string()).unwrap();
    std::fs::write(
        bin.join("sykli"),
        concat!(
            "#!/bin/sh\n",
            "dir=\"${0%/*}\"\n",
            "printf '%s\\n' \"$*\" >> \"$dir/sykli-args\"\n",
            "printf '%s\\n' \"${SYKLI_COMMIT_STATUS_V2-unset}\" >> \"$dir/sykli-env\"\n",
            "answer=\"$dir/sykli-answer\"\n",
            "if [ \"$2\" = --commit ]; then answer=\"$dir/sykli-commit-answer\"; fi\n",
            "if [ -f \"$answer-stderr\" ]; then\n",
            "  while IFS= read -r line; do printf '%s\\n' \"$line\" >&2; done < \"$answer-stderr\"\n",
            "fi\n",
            "if [ -f \"$answer\" ]; then read -r line < \"$answer\"; printf '%s\\n' \"$line\"; fi\n",
            "code=0\n",
            "if [ -f \"$answer-exit\" ]; then read -r code < \"$answer-exit\"; fi\n",
            "exit \"$code\"\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(bin.join("sykli"), std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// A folder of programs for one test: git, the fake sykli, and, when `gh`
/// is given, a gh that keeps its arguments in `gh-args` and answers with
/// `gh`. Nothing else is on PATH.
#[cfg(unix)]
fn programs(gh: Option<&serde_json::Value>) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let bin = temp("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::os::unix::fs::symlink("/usr/bin/git", bin.join("git")).unwrap();
    fake_sykli(&bin);
    let mut scripts = Vec::new();
    if let Some(answer) = gh {
        std::fs::write(bin.join("gh-answer"), answer.to_string()).unwrap();
        scripts.push((
            "gh",
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"${0%/*}/gh-args\"\nread -r answer < \"${0%/*}/gh-answer\"\nprintf '%s\\n' \"$answer\"\n"
                .to_owned(),
        ));
    }
    for (name, script) in scripts {
        std::fs::write(bin.join(name), script).unwrap();
        std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    bin
}

/// A session in a fresh git repository, collected with the fake sykli
/// answering as `answers` says (each a file of [`fake_sykli`] and what it
/// holds): the collect's exit code, its stderr, the snapshot's one
/// repository and the digest's text.
#[cfg(unix)]
fn the_work_with(answers: &[(&str, &str)]) -> (Option<i32>, String, serde_json::Value, String) {
    the_work(None, answers)
}

/// The same, in a repository whose one commit holds `files`: `TIP` and
/// `SHORT` in the answers stand for that commit, whole and its first 12.
#[cfg(unix)]
fn the_work_at_tip(
    files: &[&str],
    answers: &[(&str, &str)],
) -> (Option<i32>, String, serde_json::Value, String) {
    the_work(Some(files), answers)
}

#[cfg(unix)]
fn the_work(
    tip: Option<&[&str]>,
    answers: &[(&str, &str)],
) -> (Option<i32>, String, serde_json::Value, String) {
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    let repo = temp("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git_init(&repo);
    let mut sha = String::new();
    if tip.is_none() {
        commit_base(&repo);
    }
    if let Some(files) = tip {
        for file in files {
            std::fs::write(repo.join(file), "x").unwrap();
            git_in(&repo, &["add", file]);
        }
        git_in(
            &repo,
            &[
                "-c",
                "user.name=Demo",
                "-c",
                "user.email=demo@example.org",
                "commit",
                "--quiet",
                "--allow-empty",
                "-m",
                "tip",
            ],
        );
        let out = Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(&repo)
            .output()
            .unwrap();
        sha = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    }
    session_in(&given, "in-repo", &repo);
    let bin = programs(None);
    for (file, holds) in answers {
        let holds = holds
            .replace("TIP", &sha)
            .replace("SHORT", &sha[..sha.len().min(12)]);
        std::fs::write(bin.join(file), holds).unwrap();
    }
    let out = vessa_with(&bin, &["collect"], &state, given.to_str().unwrap());
    let collected = (
        out.status.code(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    );
    let snapshot: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(state.join("vessa/collected.json")).unwrap())
            .unwrap();
    let out = vessa_with(
        &bin,
        &["digest", "--no-collect", "--since", "24h"],
        &state,
        given.to_str().unwrap(),
    );
    let said = format!(
        "{}\nasked: {}\nenv: {}",
        stdout(&out),
        std::fs::read_to_string(bin.join("sykli-args")).unwrap_or_default(),
        std::fs::read_to_string(bin.join("sykli-env")).unwrap_or_default()
    );
    for dir in [state, given, repo, bin] {
        std::fs::remove_dir_all(dir).unwrap();
    }
    (collected.0, collected.1, snapshot["repos"][0].clone(), said)
}

/// The proof shown is of the commit origin's default branch points to, as
/// this clone last fetched it, named as sykli names that branch. Before, it
/// was this clone's own branch called `main` (always `main`), which may be
/// far behind: "main proven, 22 behind" while origin's tip was unproven.
#[cfg(unix)]
#[test]
fn the_proof_is_of_the_remotes_default_branch_as_sykli_names_it() {
    let branches = serde_json::json!({
        "schema": "sykli-branch-status.v1", "remote": "origin",
        "base": {"branch": "trunk", "commit": BASE},
        "branches": [{"branch": "trunk", "current": true,
                      "commit": "1111111111111111111111111111111111111111",
                      "proof": "proven", "review": "-", "ahead": 0, "behind": 22}],
        "warnings": []
    });
    let commit = serde_json::json!({
        "schema": "sykli-commit-status.v1", "commit": BASE,
        "verdict": "failed", "conflict": null, "unreadable_runs": []
    });
    let (code, stderr, repo, said) = the_work_with(&[
        ("sykli-answer", &branches.to_string()),
        ("sykli-commit-answer", &commit.to_string()),
    ]);
    assert_eq!(code, Some(0), "{stderr}");
    assert!(
        said.contains(&format!(
            "status --commit {BASE} --contract sykli.json --json"
        )),
        "{said}"
    );
    assert_eq!(repo["proof"], "failed", "{repo}");
    assert_eq!(repo["branch"], "trunk", "{repo}");
    assert_eq!(repo["commit"], BASE, "{repo}");
    assert!(said.contains("  origin/trunk 973f6a7 failed\n"), "{said}");
    assert!(!said.contains("main"), "{said}");
}

#[cfg(unix)]
#[test]
fn selected_tasks_are_partial_not_proven() {
    let commit = serde_json::json!({
        "schema": "sykli-commit-status.v1", "commit": BASE,
        "verdict": "partial", "conflict": null, "unreadable_runs": []
    });
    let (code, stderr, repo, said) = the_work_with(&[("sykli-commit-answer", &commit.to_string())]);
    assert_eq!(repo["proof"], "partial", "{repo}");
    assert!(said.contains("973f6a7 partial"), "{said}");
    // The collection itself was complete. Only the gate was partial.
    assert_eq!(code, Some(0), "{stderr}");
    // A partial reason comes from explicit coverage or gap data; the v1
    // document carries none here, so the ratified text is said rather
    // than an invented reason.
    assert_eq!(repo["reason"], "partial proof; reason unknown", "{repo}");
    assert!(
        said.contains("973f6a7 partial (sykli: partial proof; reason unknown)"),
        "{said}"
    );
}

/// sykli saying why it cannot judge is a fact, shown with sykli's own
/// reason; not a gap. Before, the row said `unknown` with no reason, and
/// sykli's reason was dropped.
#[cfg(unix)]
#[test]
fn sykli_saying_why_the_proof_is_unknown_is_shown_with_its_reason() {
    let (code, stderr, repo, said) = the_work_at_tip(&[], &no_sykli_json_at_the_tip());
    assert_eq!(code, Some(0), "{stderr}");
    assert_eq!(repo["proof"], "unknown", "{repo}");
    let reason = repo["reason"].as_str().unwrap().to_owned();
    assert!(
        reason.starts_with("commit ") && reason.ends_with(" has no sykli.json"),
        "{repo}"
    );
    assert!(repo["warning"].is_null(), "{repo}");
    assert!(
        said.contains(&format!("unknown (sykli: {reason})")),
        "{said}"
    );
    assert!(!said.contains("not all read"), "{said}");

    // A conflict carries sykli's word for it.
    let commit = serde_json::json!({
        "schema": "sykli-commit-status.v1", "commit": BASE,
        "verdict": "conflict", "conflict": "a pass no run recorded, and a failure",
        "unreadable_runs": []
    });
    let (code, _, repo, said) = the_work_with(&[("sykli-commit-answer", &commit.to_string())]);
    assert_eq!(code, Some(0));
    assert_eq!(repo["reason"], "a pass no run recorded, and a failure");
    assert!(
        said.contains("973f6a7 conflict (sykli: a pass no run recorded, and a failure)"),
        "{said}"
    );
}

/// No default branch named (`base: null`) is a gap, not a fact (ratified
/// 2026-12-25, aligned with Toimija): the digest says so and exits 4,
/// sykli's own readable warning is kept in the gap, and the warnings about
/// this clone's own branches stay out of it. Before, it was a reason and
/// the digest exit 0 — a quiet unknown.
#[cfg(unix)]
#[test]
fn no_default_branch_is_a_gap_with_the_readable_warnings_kept() {
    let branches = serde_json::json!({
        "schema": "sykli-branch-status.v1", "remote": "origin", "base": null,
        "branches": [{"branch": "trunk", "current": true, "commit": BASE,
                      "proof": "unknown", "review": null, "ahead": null, "behind": null}],
        "warnings": [
            "origin's default branch is unknown here: name it with `git remote set-head origin --auto`",
            "trunk: the proof is unknown: commit abcdef123456 has no sykli.json"
        ]
    });
    let (code, stderr, repo, said) = the_work_with(&[("sykli-answer", &branches.to_string())]);
    assert_eq!(code, Some(4), "{stderr}");
    assert_eq!(repo["proof"], "unknown");
    assert!(repo["reason"].is_null(), "{repo}");
    assert_eq!(
        repo["warning"],
        "sykli names no default branch: origin's default branch is unknown here: name it with `git remote set-head origin --auto`"
    );
    assert!(
        said.contains(
            "not judged (sykli names no default branch: origin's default branch is unknown here"
        ),
        "{said}"
    );
    // The warning about this clone's own branch stays out of the gap.
    assert!(!said.contains("trunk: the proof is unknown"), "{said}");
    assert!(!said.contains("status --commit"), "nothing to ask: {said}");
    assert!(said.contains("not all read"), "{said}");
}

/// A `sykli-commit-status.v2` answer for [`BASE`]: the ratified envelope
/// with the given verdict and evidence gaps.
#[cfg(unix)]
fn v2_commit(verdict: &str, gaps: serde_json::Value) -> String {
    serde_json::json!({
        "schema": "sykli-commit-status.v2", "commit": BASE,
        "tree": "0123456789abcdef0123456789abcdef01234567",
        "contract": {"path": "sykli.json", "hash": "contract-hash"},
        "verdict": verdict, "conflict": null,
        "evidence_gaps": gaps,
        "current": [], "historical": [], "runs": [], "trust": "local"
    })
    .to_string()
}

/// One v2 evidence gap with the ratified safe identifiers.
#[cfg(unix)]
fn v2_gap(code: &str, affects_current: bool, message: &str) -> serde_json::Value {
    serde_json::json!({
        "code": code, "run": "run-1", "record": "rcpt-0001.json",
        "path": null, "scope": "tree", "affects_current": affects_current,
        "message": message
    })
}

/// The shadow opt-in: vessa asks the commit's status with
/// `SYKLI_COMMIT_STATUS_V2=1` and the branch's status without it, and reads
/// the v1 answer an older sykli gives all the same — the opt-in changes
/// what a new sykli emits, not what vessa can read.
#[cfg(unix)]
#[test]
fn the_commit_status_is_asked_with_the_shadow_v2_opt_in() {
    let (code, stderr, repo, said) = the_work_with(&[]);
    assert_eq!(code, Some(0), "{stderr}");
    // The default answer is v1, and it is read while the opt-in is set.
    assert_eq!(repo["proof"], "proven", "{repo}");
    // One env line per invocation, in order: the branch status without the
    // opt-in (the branch surface stays v1), the commit status with it.
    let env: Vec<&str> = said.rsplit("env: ").next().unwrap().lines().collect();
    assert_eq!(env, ["unset", "1"], "{said}");
}

/// A v2 answer is mapped by the ratified token table: each verdict token
/// becomes the proof of the same name, `stale` recognized for legacy and
/// future documents, and a document without gaps exits 0.
#[cfg(unix)]
#[test]
fn a_v2_answer_is_mapped_by_the_ratified_token_table() {
    for verdict in [
        "proven", "failed", "none", "pending", "conflict", "partial", "stale",
    ] {
        let commit = v2_commit(verdict, serde_json::json!([]));
        let (code, stderr, repo, _) = the_work_with(&[("sykli-commit-answer", &commit)]);
        assert_eq!(code, Some(0), "{verdict}: {stderr}");
        assert_eq!(repo["proof"], verdict, "{verdict}: {repo}");
        assert!(repo["warning"].is_null(), "{verdict}: {repo}");
    }
}

/// A v2 gap that affects the current proof forces `unknown` whatever the
/// verdict says; the readable verdict's own words stay beside the gap, the
/// gap is kept structured in the record, and what was readable is rendered
/// beside it rather than erased.
#[cfg(unix)]
#[test]
fn a_v2_gap_affecting_the_current_proof_forces_unknown() {
    let commit = v2_commit(
        "conflict",
        serde_json::json!([v2_gap(
            "unreadable_receipt",
            true,
            "the receipt cannot be read"
        )]),
    )
    .replace(
        "\"conflict\":null",
        "\"conflict\":\"a pass no run recorded, and a failure\"",
    );
    let (code, stderr, repo, said) = the_work_with(&[("sykli-commit-answer", &commit)]);
    assert_eq!(code, Some(4), "{stderr}");
    assert_eq!(repo["proof"], "unknown", "{repo}");
    // sykli's readable conflict word survives beside the gap.
    assert_eq!(
        repo["reason"], "a pass no run recorded, and a failure",
        "{repo}"
    );
    assert_eq!(
        repo["warning"], "run run-1 record rcpt-0001.json: the receipt cannot be read",
        "{repo}"
    );
    // The gap is kept structured, apart from the display warning.
    assert_eq!(
        repo["evidence_gaps"][0]["code"], "unreadable_receipt",
        "{repo}"
    );
    assert_eq!(repo["evidence_gaps"][0]["affects_current"], true, "{repo}");
    assert_eq!(repo["evidence_gaps"][0]["scope"], "tree", "{repo}");
    // The readable branch, commit and reason are rendered beside the gap.
    assert!(
        said.contains(
            "origin/main 973f6a7 unknown (sykli: a pass no run recorded, and a failure)  not judged (run run-1 record rcpt-0001.json: the receipt cannot be read)"
        ),
        "{said}"
    );
}

/// A v2 gap that affects only history stays visible beside a readable
/// proof and does not make the digest partial (ratified 2026-12-25:
/// visible is not current-affecting).
#[cfg(unix)]
#[test]
fn a_v2_gap_affecting_only_history_stays_visible_without_a_partial_digest() {
    let commit = v2_commit(
        "proven",
        serde_json::json!([v2_gap(
            "unreadable_journal",
            false,
            "an old journal cannot be read"
        )]),
    );
    let (code, stderr, repo, said) = the_work_with(&[("sykli-commit-answer", &commit)]);
    assert_eq!(code, Some(0), "{stderr}");
    assert_eq!(repo["proof"], "proven", "{repo}");
    assert!(repo["warning"].is_null(), "{repo}");
    assert_eq!(
        repo["reason"], "run run-1 record rcpt-0001.json: an old journal cannot be read",
        "{repo}"
    );
    assert_eq!(repo["evidence_gaps"].as_array().unwrap().len(), 1, "{repo}");
    assert!(
        said.contains(
            "973f6a7 proven (sykli: run run-1 record rcpt-0001.json: an old journal cannot be read)"
        ),
        "{said}"
    );
    assert!(!said.contains("not all read"), "{said}");
}

/// A v2 partial proof names its reason from explicit data, or says the
/// ratified text when the document carries none — never an invented one.
#[cfg(unix)]
#[test]
fn a_v2_partial_proof_names_its_reason_or_the_ratified_unknown() {
    // No explicit reason in the document.
    let commit = v2_commit("partial", serde_json::json!([]));
    let (code, stderr, repo, said) = the_work_with(&[("sykli-commit-answer", &commit)]);
    assert_eq!(code, Some(0), "{stderr}");
    assert_eq!(repo["proof"], "partial", "{repo}");
    assert_eq!(repo["reason"], "partial proof; reason unknown", "{repo}");
    assert!(
        said.contains("973f6a7 partial (sykli: partial proof; reason unknown)"),
        "{said}"
    );
    // An explicit reason is used as it is.
    let commit = v2_commit("partial", serde_json::json!([])).replace(
        "\"conflict\":null",
        "\"conflict\":\"only the fmt task proved\"",
    );
    let (code, stderr, repo, _) = the_work_with(&[("sykli-commit-answer", &commit)]);
    assert_eq!(code, Some(0), "{stderr}");
    assert_eq!(repo["reason"], "only the fmt task proved", "{repo}");
    // A gap that affects only history never suppresses the ratified text
    // and never stands in as the reason the current proof is partial: it
    // is appended after it (first independent review, blocking).
    let commit = v2_commit(
        "partial",
        serde_json::json!([v2_gap(
            "unreadable_journal",
            false,
            "an old journal cannot be read"
        )]),
    );
    let (code, stderr, repo, said) = the_work_with(&[("sykli-commit-answer", &commit)]);
    assert_eq!(code, Some(0), "{stderr}");
    assert_eq!(repo["proof"], "partial", "{repo}");
    assert!(repo["warning"].is_null(), "{repo}");
    assert_eq!(
        repo["reason"],
        "partial proof; reason unknown; run run-1 record rcpt-0001.json: an old journal cannot be read",
        "{repo}"
    );
    assert!(
        said.contains(
            "973f6a7 partial (sykli: partial proof; reason unknown; run run-1 record rcpt-0001.json: an old journal cannot be read)"
        ),
        "{said}"
    );
}

/// A v2 `unknown` verdict is never quiet: a current-affecting gap is the
/// warning, and an answer that says unknown without one — which no
/// ratified producer emits — fails closed with vessa's own word for it,
/// while everything readable stays visible beside it.
#[cfg(unix)]
#[test]
fn a_v2_unknown_verdict_without_a_reason_fails_closed() {
    // Unknown with a current-affecting gap: the gap is the warning.
    let commit = v2_commit(
        "unknown",
        serde_json::json!([v2_gap("unreadable_run", true, "the run cannot be read")]),
    );
    let (code, stderr, repo, _) = the_work_with(&[("sykli-commit-answer", &commit)]);
    assert_eq!(code, Some(4), "{stderr}");
    assert_eq!(repo["proof"], "unknown", "{repo}");
    assert_eq!(
        repo["warning"], "run run-1 record rcpt-0001.json: the run cannot be read",
        "{repo}"
    );
    // Unknown with nothing said why: not a quiet unknown, a gap.
    let commit = v2_commit("unknown", serde_json::json!([]));
    let (code, stderr, repo, _) = the_work_with(&[("sykli-commit-answer", &commit)]);
    assert_eq!(code, Some(4), "{stderr}");
    assert_eq!(repo["proof"], "unknown", "{repo}");
    assert!(
        repo["warning"]
            .as_str()
            .is_some_and(|why| why.contains("says the proof is unknown without saying why")),
        "{repo}"
    );
    // Unknown with only historical gaps: they do not explain why the
    // current proof is unknown, so the warning stands, exit 4, and they
    // stay visible beside it (first independent review, look).
    let commit = v2_commit(
        "unknown",
        serde_json::json!([v2_gap(
            "unreadable_journal",
            false,
            "an old journal cannot be read"
        )]),
    );
    let (code, stderr, repo, said) = the_work_with(&[("sykli-commit-answer", &commit)]);
    assert_eq!(code, Some(4), "{stderr}");
    assert_eq!(repo["proof"], "unknown", "{repo}");
    assert_eq!(
        repo["warning"], "sykli says the proof is unknown without saying why",
        "{repo}"
    );
    assert_eq!(
        repo["reason"], "run run-1 record rcpt-0001.json: an old journal cannot be read",
        "{repo}"
    );
    assert_eq!(repo["evidence_gaps"].as_array().unwrap().len(), 1, "{repo}");
    assert!(
        said.contains(
            "973f6a7 unknown (sykli: run run-1 record rcpt-0001.json: an old journal cannot be read)  not judged (sykli says the proof is unknown without saying why)"
        ),
        "{said}"
    );
}

/// A v2 answer vessa cannot read is a gap, never a guess: an unrecognized
/// verdict, no `evidence_gaps`, a malformed gap, an answer for another
/// commit, and a schema vessa does not read.
#[cfg(unix)]
#[test]
fn a_v2_answer_vessa_cannot_read_is_a_gap() {
    for (commit, expected) in [
        (
            v2_commit("probably", serde_json::json!([])),
            "is not one vessa knows",
        ),
        (
            v2_commit("proven", serde_json::json!([])).replace(",\"evidence_gaps\":[]", ""),
            "does not say its evidence gaps",
        ),
        (
            v2_commit(
                "proven",
                serde_json::json!([{"code": "unreadable_run", "scope": "tree", "message": "x"}]),
            ),
            "does not say whether it affects the current proof",
        ),
        (
            v2_commit("proven", serde_json::json!(["not an object"])),
            "is not an object",
        ),
        (
            v2_commit("proven", serde_json::json!([]))
                .replace(BASE, "1111111111111111111111111111111111111111"),
            "answered for another commit",
        ),
        (
            v2_commit("proven", serde_json::json!([]))
                .replace("sykli-commit-status.v2", "sykli-commit-status.v3"),
            "is not one vessa reads",
        ),
    ] {
        let (code, stderr, repo, _) = the_work_with(&[("sykli-commit-answer", &commit)]);
        assert_eq!(code, Some(4), "{expected}: {stderr}");
        assert_eq!(repo["proof"], "unknown", "{expected}: {repo}");
        assert!(
            repo["warning"]
                .as_str()
                .is_some_and(|why| why.contains(expected)),
            "{expected}: {repo}"
        );
    }
}

/// The sykli.rs rule holds for a v2 answer too: a tip governed by sykli.rs
/// is a gap, never a verdict by its sykli.json.
#[cfg(unix)]
#[test]
fn a_v2_answer_for_a_tip_governed_by_sykli_rs_is_a_gap() {
    let commit = v2_commit("proven", serde_json::json!([])).replace(BASE, "TIP");
    let branches = "{\"schema\": \"sykli-branch-status.v1\", \"remote\": \"origin\", \"base\": {\"branch\": \"main\", \"commit\": \"TIP\"}, \"branches\": [], \"warnings\": []}";
    let (code, stderr, repo, _) = the_work_at_tip(
        &["sykli.rs"],
        &[("sykli-answer", branches), ("sykli-commit-answer", &commit)],
    );
    assert_eq!(code, Some(4), "{stderr}");
    assert!(
        repo["warning"]
            .as_str()
            .is_some_and(|why| why.contains("both contracts present; sykli's gate uses sykli.rs")),
        "{repo}"
    );
}

/// The v2 `tree` and `contract.hash` are deliberately not verified by
/// vessa (ratified 2026-12-25: the "merely kept" claim is dropped; adding
/// verification is a separate later decision). A document whose tree and
/// contract hash match nothing still maps its verdict, and no claim is
/// made about either field.
#[cfg(unix)]
#[test]
fn a_v2_tree_and_contract_hash_are_not_verified() {
    let commit = v2_commit("proven", serde_json::json!([]))
        .replace(
            "0123456789abcdef0123456789abcdef01234567",
            "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef",
        )
        .replace("\"contract-hash\"", "\"not-the-contracts-hash\"");
    let (code, stderr, repo, _) = the_work_with(&[("sykli-commit-answer", &commit)]);
    assert_eq!(code, Some(0), "{stderr}");
    assert_eq!(repo["proof"], "proven", "{repo}");
}

/// sykli's answers for a tip that has no `sykli.json`: its branch status
/// names the tip, and its judgement says the commit has none (exit 2).
#[cfg(unix)]
fn no_sykli_json_at_the_tip() -> Vec<(&'static str, &'static str)> {
    vec![
        (
            "sykli-answer",
            "{\"schema\": \"sykli-branch-status.v1\", \"remote\": \"origin\", \"base\": {\"branch\": \"main\", \"commit\": \"TIP\"}, \"branches\": [], \"warnings\": []}",
        ),
        (
            "sykli-commit-answer-stderr",
            "error: commit SHORT has no sykli.json\n",
        ),
        ("sykli-commit-answer-exit", "2"),
        ("sykli-commit-answer", ""),
    ]
}

/// vessa judges only `sykli.json` contracts, the ones sykli can judge a
/// commit by. A tip with no `sykli.json` and no `sykli.rs` has no contract:
/// a fact. One that carries `sykli.rs` has a contract vessa does not judge:
/// its proof is unknown, a gap, never "no contract".
#[cfg(unix)]
#[test]
fn a_tip_governed_by_sykli_rs_is_a_gap_not_no_contract() {
    let (code, stderr, repo, said) = the_work_at_tip(&["sykli.rs"], &no_sykli_json_at_the_tip());
    assert_eq!(code, Some(4), "{stderr}");
    assert_eq!(repo["proof"], "unknown", "{repo}");
    assert!(
        repo["warning"]
            .as_str()
            .is_some_and(|why| why.contains("its contract is sykli.rs, which vessa does not judge")),
        "{repo}"
    );
    assert!(
        said.contains("not all read: 1 repository not judged"),
        "{said}"
    );
    // Without one, the same answers are the fact.
    let (code, stderr, repo, _) = the_work_at_tip(&["README"], &no_sykli_json_at_the_tip());
    assert_eq!(code, Some(0), "{stderr}");
    assert!(repo["warning"].is_null(), "{repo}");
}

/// A tip that carries both `sykli.json` and `sykli.rs` is a gap: sykli's
/// gate uses `sykli.rs` there, so a verdict by `sykli.json` is not the
/// gate's. With `sykli.json` alone, the verdict stands.
#[cfg(unix)]
#[test]
fn a_tip_with_both_contracts_is_a_gap() {
    let judged = [
        (
            "sykli-answer",
            "{\"schema\": \"sykli-branch-status.v1\", \"remote\": \"origin\", \"base\": {\"branch\": \"main\", \"commit\": \"TIP\"}, \"branches\": [], \"warnings\": []}",
        ),
        (
            "sykli-commit-answer",
            "{\"schema\": \"sykli-commit-status.v1\", \"commit\": \"TIP\", \"verdict\": \"passed\", \"conflict\": null, \"unreadable_runs\": []}",
        ),
    ];
    let (code, stderr, repo, _) = the_work_at_tip(&["sykli.json", "sykli.rs"], &judged);
    assert_eq!(code, Some(4), "{stderr}");
    assert_eq!(repo["proof"], "unknown", "{repo}");
    assert!(
        repo["warning"]
            .as_str()
            .is_some_and(|why| why.contains("both contracts present; sykli's gate uses sykli.rs")),
        "{repo}"
    );
    let (code, stderr, repo, _) = the_work_at_tip(&["sykli.json"], &judged);
    assert_eq!(code, Some(0), "{stderr}");
    assert_eq!(repo["proof"], "proven", "{repo}");
}

/// "No contract" holds only when sykli says it of the tip asked about (its
/// id, or a prefix of at least 7) and of `sykli.json`, the contract vessa
/// named; any other wording is a gap.
#[cfg(unix)]
#[test]
fn no_contract_holds_only_for_the_tip_and_sykli_json() {
    for said in [
        "error: commit 1111111111aa has no sykli.json\n",
        "error: commit TIP has no other.json\n",
        "error: commit 973f6a has no sykli.json\n",
    ] {
        let mut answers = no_sykli_json_at_the_tip();
        answers[1] = ("sykli-commit-answer-stderr", said);
        let (code, stderr, repo, _) = the_work_at_tip(&["README"], &answers);
        assert_eq!(code, Some(4), "{said}: {stderr}");
        assert!(repo["warning"].is_string(), "{said}: {repo}");
    }
    // The tip's whole id is its own too.
    let mut answers = no_sykli_json_at_the_tip();
    answers[1] = (
        "sykli-commit-answer-stderr",
        "error: commit TIP has no sykli.json\n",
    );
    let (code, stderr, repo, _) = the_work_at_tip(&["README"], &answers);
    assert_eq!(code, Some(0), "{stderr}");
    assert!(repo["warning"].is_null(), "{repo}");
}

/// git failing when asked whether the main worktree is a checkout (here
/// dubious ownership) is a gap: said, exit 4. Before, vessa fell back to a
/// linked worktree without a word, where receipts kept only in the main
/// one are not found.
#[cfg(unix)]
#[test]
fn a_main_worktree_git_cannot_ask_is_a_gap() {
    use std::os::unix::fs::PermissionsExt;
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    let main = temp("main");
    std::fs::create_dir_all(&main).unwrap();
    git_init(&main);
    commit_base(&main);
    let linked = temp("linked");
    git_in(
        &main,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "w",
            linked.to_str().unwrap(),
        ],
    );
    session_in(&given, "linked-only", &linked);
    let bin = programs(None);
    // A git that refuses any rev-parse in the main worktree, and is git
    // everywhere else.
    std::fs::write(
        bin.join("main-path"),
        std::fs::canonicalize(&main).unwrap().to_str().unwrap(),
    )
    .unwrap();
    std::fs::remove_file(bin.join("git")).unwrap();
    std::fs::write(
        bin.join("git"),
        concat!(
            "#!/bin/sh\n",
            "read -r main < \"${0%/*}/main-path\"\n",
            "if [ \"$PWD\" = \"$main\" ] && [ \"$1\" = rev-parse ]; then\n",
            "  echo \"fatal: detected dubious ownership in repository at '$PWD'\" >&2\n",
            "  exit 128\n",
            "fi\n",
            "exec /usr/bin/git \"$@\"\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(bin.join("git"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = vessa_with(&bin, &["collect"], &state, given.to_str().unwrap());
    assert_eq!(
        out.status.code(),
        Some(4),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let snapshot: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(state.join("vessa/collected.json")).unwrap())
            .unwrap();
    let repo = &snapshot["repos"][0];
    assert_eq!(repo["proof"], "unknown", "{repo}");
    assert!(
        repo["warning"]
            .as_str()
            .is_some_and(|why| why.contains("dubious ownership")),
        "{repo}"
    );
    for dir in [state, given, main, linked, bin] {
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// sykli is asked in the clone's main worktree whenever it is a checkout,
/// even when the sessions ran only in a linked one: a receipt kept only in
/// the main worktree's `.sykli/receipts` counts, so a clone's proof does
/// not depend on where a session ran.
#[cfg(unix)]
#[test]
fn sykli_is_asked_in_the_main_worktree_when_it_is_a_checkout() {
    use std::os::unix::fs::PermissionsExt;
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    let main = temp("main");
    std::fs::create_dir_all(&main).unwrap();
    git_init(&main);
    commit_base(&main);
    let linked = temp("linked");
    git_in(
        &main,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "w",
            linked.to_str().unwrap(),
        ],
    );
    session_in(&given, "linked-only", &linked);
    // The receipt is kept only in the main worktree.
    std::fs::create_dir_all(main.join(".sykli/receipts")).unwrap();
    std::fs::write(main.join(".sykli/receipts/rcpt.json"), "{}").unwrap();
    let bin = programs(None);
    // This sykli passes the commit only where it finds a receipt.
    std::fs::write(
        bin.join("sykli-commit-answer"),
        serde_json::json!({"schema": "sykli-commit-status.v1", "commit": BASE,
            "verdict": "none", "conflict": null, "unreadable_runs": []})
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        bin.join("sykli-commit-with-receipt"),
        serde_json::json!({"schema": "sykli-commit-status.v1", "commit": BASE,
            "verdict": "passed", "conflict": null, "unreadable_runs": []})
        .to_string(),
    )
    .unwrap();
    let script = std::fs::read_to_string(bin.join("sykli")).unwrap();
    let by_receipt = script.replacen(
        "if [ \"$2\" = --commit ]; then answer=\"$dir/sykli-commit-answer\"; fi\n",
        "if [ \"$2\" = --commit ]; then answer=\"$dir/sykli-commit-answer\"; \
         if [ -d \"$PWD/.sykli/receipts\" ]; then answer=\"$dir/sykli-commit-with-receipt\"; fi; fi\n",
        1,
    );
    assert_ne!(script, by_receipt);
    std::fs::write(bin.join("sykli"), by_receipt).unwrap();
    std::fs::set_permissions(bin.join("sykli"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = vessa_with(&bin, &["collect"], &state, given.to_str().unwrap());
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let snapshot: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(state.join("vessa/collected.json")).unwrap())
            .unwrap();
    assert_eq!(snapshot["repos"][0]["proof"], "proven", "{snapshot}");
    for dir in [state, given, main, linked, bin] {
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// sykli failing, or answering what vessa cannot read, is a gap: said,
/// exit 4, never a proof.
#[cfg(unix)]
#[test]
fn sykli_failing_is_a_gap() {
    for answers in [
        // The branches cannot be listed.
        &[
            ("sykli-answer-stderr", "error: not a git repository\n"),
            ("sykli-answer-exit", "2"),
            ("sykli-answer", ""),
        ][..],
        // The commit's answer is not JSON.
        &[("sykli-commit-answer", "not json")][..],
        // A branch status that does not say its base at all: not the
        // explicit null sykli writes for a default branch it cannot name.
        &[(
            "sykli-answer",
            "{\"schema\": \"sykli-branch-status.v1\", \"remote\": \"origin\", \"branches\": [], \"warnings\": []}",
        )][..],
        // A pass, beside runs sykli could not read: evidence missing.
        &[(
            "sykli-commit-answer",
            "{\"schema\": \"sykli-commit-status.v1\", \"commit\": \"973f6a73b498795d3e454af0bc48f2e5805bf318\", \"verdict\": \"passed\", \"conflict\": null, \"unreadable_runs\": [\"runs/1: permission denied\"]}",
        )][..],
        // An answer for another commit than the tip asked about.
        &[(
            "sykli-commit-answer",
            "{\"schema\": \"sykli-commit-status.v1\", \"commit\": \"1111111111111111111111111111111111111111\", \"verdict\": \"passed\", \"conflict\": null, \"unreadable_runs\": []}",
        )][..],
        // A verdict sykli does not document.
        &[(
            "sykli-commit-answer",
            "{\"schema\": \"sykli-commit-status.v1\", \"commit\": \"973f6a73b498795d3e454af0bc48f2e5805bf318\", \"verdict\": \"probably\", \"conflict\": null, \"unreadable_runs\": []}",
        )][..],
        // An answer that does not say whether any run was unreadable.
        &[(
            "sykli-commit-answer",
            "{\"schema\": \"sykli-commit-status.v1\", \"commit\": \"973f6a73b498795d3e454af0bc48f2e5805bf318\", \"verdict\": \"passed\", \"conflict\": null}",
        )][..],
        // Another schema than asked for.
        &[(
            "sykli-commit-answer",
            "{\"schema\": \"sykli-run-status.v1\", \"verdict\": \"passed\"}",
        )][..],
        // A failure that says nothing.
        &[
            ("sykli-commit-answer-exit", "2"),
            ("sykli-commit-answer", ""),
        ][..],
        // sykli's exit 2 for what it could not read, not for a commit with
        // no contract: missing evidence, not a fact about the commit.
        &[
            (
                "sykli-commit-answer-stderr",
                "error: the run journal cannot be read: permission denied\n",
            ),
            ("sykli-commit-answer-exit", "2"),
            ("sykli-commit-answer", ""),
        ][..],
        // Another exit than sykli's own for a commit it cannot judge.
        &[
            ("sykli-commit-answer-stderr", "Segmentation fault\n"),
            ("sykli-commit-answer-exit", "139"),
            ("sykli-commit-answer", ""),
        ][..],
    ] {
        let (code, stderr, repo, said) = the_work_with(answers);
        assert_eq!(code, Some(4), "{answers:?}: {stderr}");
        assert!(repo["warning"].is_string(), "{answers:?}: {repo}");
        assert_eq!(repo["proof"], "unknown", "{answers:?}: {repo}");
        assert!(
            said.contains("not all read: 1 repository not judged (see the work)"),
            "{answers:?}: {said}"
        );
    }
}

/// A session with usage, in a fresh git repository whose origin is on
/// GitHub under `owner`. The repository's folder.
fn session_in_a_github_repo(given: &std::path::Path, owner: &str) -> PathBuf {
    let repo = temp("repo-gh");
    std::fs::create_dir_all(&repo).unwrap();
    git_init(&repo);
    git_in(
        &repo,
        &[
            "remote",
            "add",
            "origin",
            &format!("https://github.com/{owner}/demo.git"),
        ],
    );
    commit_base(&repo);
    let at = chrono::DateTime::from_timestamp(now().timestamp(), 0)
        .unwrap()
        .to_rfc3339();
    let user = serde_json::json!({
        "type": "user", "uuid": "u-gh", "sessionId": "in-gh", "cwd": repo.display().to_string(),
        "timestamp": at, "message": {"role": "user", "content": "hi"}
    });
    let assistant = serde_json::json!({
        "type": "assistant", "uuid": "a-gh", "requestId": "r-gh", "sessionId": "in-gh",
        "timestamp": at,
        "message": {"id": "m-gh", "role": "assistant", "model": "demo-model",
                    "content": [{"type": "text", "text": "done"}],
                    "usage": {"input_tokens": 1, "output_tokens": 1}}
    });
    std::fs::write(given.join("gh.jsonl"), format!("{user}\n{assistant}\n")).unwrap();
    repo
}

/// `vessa` with only `bin` on PATH, as a person's shell runs it.
fn vessa_with(
    bin: &std::path::Path,
    args: &[&str],
    state: &std::path::Path,
    input: &str,
) -> Output {
    Command::new(env!("CARGO_BIN_EXE_vessa"))
        .args(args)
        .arg("--input")
        .arg(input)
        .env("XDG_STATE_HOME", state)
        .env("PATH", bin)
        .env_remove("HOME")
        .env_remove("PI_SESSION_ID")
        .env_remove("CLAUDECODE")
        .env_remove("CODEX_SESSION_ID")
        .env_remove("AI_AGENT")
        .output()
        .unwrap()
}

/// A session with usage, recorded in `cwd`.
fn session_in(given: &std::path::Path, id: &str, cwd: &std::path::Path) {
    let at = chrono::DateTime::from_timestamp(now().timestamp(), 0)
        .unwrap()
        .to_rfc3339();
    let user = serde_json::json!({
        "type": "user", "uuid": format!("u-{id}"), "sessionId": id,
        "cwd": cwd.display().to_string(), "timestamp": at,
        "message": {"role": "user", "content": "hi"}
    });
    let assistant = serde_json::json!({
        "type": "assistant", "uuid": format!("a-{id}"), "requestId": format!("r-{id}"),
        "sessionId": id, "timestamp": at,
        "message": {"id": format!("m-{id}"), "role": "assistant", "model": "demo-model",
                    "content": [{"type": "text", "text": "done"}],
                    "usage": {"input_tokens": 1, "output_tokens": 1}}
    });
    std::fs::write(
        given.join(format!("{id}.jsonl")),
        format!("{user}\n{assistant}\n"),
    )
    .unwrap();
}

/// git in `dir`, which must succeed.
fn git_in(dir: &std::path::Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[cfg(unix)]
#[test]
fn each_commit_selects_one_check_across_worktrees_and_gaps_stay_partial() {
    let state = temp("state");
    let given = temp("given");
    let main = temp("main");
    for dir in [&state, &given, &main] {
        std::fs::create_dir_all(dir).unwrap();
    }
    git_init(&main);
    commit_base(&main);
    let work = temp("linked");
    git_in(
        &main,
        &["worktree", "add", "--detach", work.to_str().unwrap()],
    );
    session_in(&given, "native", &work);
    let dir = main.join(".git/false/occurrences");
    std::fs::create_dir_all(&dir).unwrap();
    let write =
        |id: &str, source: &str, kind: &str, parent: Option<&str>, data: serde_json::Value| {
            let event = serde_json::json!({
                "id": id, "source": source, "type": kind, "severity": "info",
                "schema_id": format!("sdlc.{kind}"), "schema_version": "1",
                "timestamp": "2026-01-01T00:00:00Z", "correlation_keys": ["100-42"],
                "causation_id": parent, "data": data
            });
            std::fs::write(dir.join(format!("{id}.json")), event.to_string()).unwrap();
        };
    write(
        "work-100-42",
        "toimija",
        "work.started",
        None,
        serde_json::json!({"session":"100-42"}),
    );
    for (id, kind) in [("review", "review.verdict"), ("land", "land.merged")] {
        write(
            id,
            "sykli",
            kind,
            None,
            serde_json::json!({"run":"1".repeat(64)}),
        );
    }
    for (id, run, outcome) in [("a", "1", "failed"), ("b", "2", "passed")] {
        write(
            &id.repeat(64),
            "sykli",
            "check.finished",
            Some("work-100-42"),
            serde_json::json!({"run":run.repeat(64), "outcome":outcome}),
        );
    }
    for run in ["1", "2"] {
        git_in(
            &work,
            &[
                "-c",
                "user.name=Demo",
                "-c",
                "user.email=demo@example.org",
                "commit",
                "--allow-empty",
                "-m",
                run,
                "-m",
                "Agent-Session: claude native",
            ],
        );
        let out = Command::new(env!("CARGO_BIN_EXE_vessa"))
            .current_dir(&work)
            .env("TOIMIJA_SESSION", "100-42")
            .env("TOIMIJA_WORK_STARTED_ID", "work-100-42")
            .env("TOIMIJA_REPO_ROOT", &work)
            .env("VESSA_CHECK_RUN", run.repeat(64))
            .args(["hook", "post-commit"])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let bin = programs(None);
    let collect = || vessa_with(&bin, &["collect"], &state, given.to_str().unwrap());
    let digest = || {
        vessa_with(
            &bin,
            &["digest", "--no-collect", "--json"],
            &state,
            given.to_str().unwrap(),
        )
    };
    let out = collect();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let snapshot: serde_json::Value = serde_json::from_slice(&digest().stdout).unwrap();
    let traces = snapshot["repos"][0]["traces"]
        .as_array()
        .expect("two traces");
    assert_eq!(traces.len(), 2);
    for (id, run, outcome) in [("a", "1", "failed"), ("b", "2", "passed")] {
        let row = traces.iter().find(|t| t["run"] == run.repeat(64)).unwrap();
        assert_eq!(row["start"], "work-100-42");
        assert_eq!(row["check"], id.repeat(64));
        assert_eq!(row["outcome"], outcome);
        assert_eq!(row["session"], "native");
    }
    std::fs::remove_file(dir.join(format!("{}.json", "a".repeat(64)))).unwrap();
    assert_eq!(digest().status.code(), Some(0), "reads the snapshot only");
    assert_eq!(collect().status.code(), Some(4));
    let out = digest();
    assert_eq!(out.status.code(), Some(4));
    let snapshot: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let repo = &snapshot["repos"][0];
    assert_eq!(repo["traces"].as_array().unwrap().len(), 1);
    assert_eq!(repo["traces"][0]["run"], "2".repeat(64));
    assert!(repo["trace_warning"].is_string());
    for path in [main, work, given, state, bin] {
        std::fs::remove_dir_all(path).unwrap();
    }
}

/// The launch handshake alone links a trace to its work's check: with no
/// `VESSA_CHECK_RUN`, the one concluded check for the operation is chosen
/// automatically, and the digest reads the chain back linked.
#[cfg(unix)]
#[test]
fn a_trace_links_to_its_work_automatically_without_a_pinned_run() {
    let state = temp("state");
    let given = temp("given");
    let main = temp("main");
    for dir in [&state, &given, &main] {
        std::fs::create_dir_all(dir).unwrap();
    }
    git_init(&main);
    commit_base(&main);
    let work = temp("auto-link");
    git_in(
        &main,
        &["worktree", "add", "--detach", work.to_str().unwrap()],
    );
    session_in(&given, "native", &work);

    // One concluded check for the operation, and its work start.
    let dir = main.join(".git/false/occurrences");
    std::fs::create_dir_all(&dir).unwrap();
    let write =
        |id: &str, source: &str, kind: &str, parent: Option<&str>, data: serde_json::Value| {
            let event = serde_json::json!({
                "id": id, "source": source, "type": kind, "severity": "info",
                "schema_id": format!("sdlc.{kind}"), "schema_version": "1",
                "timestamp": "2026-01-01T00:00:00Z", "correlation_keys": ["100-42"],
                "causation_id": parent, "data": data
            });
            std::fs::write(dir.join(format!("{id}.json")), event.to_string()).unwrap();
        };
    write(
        "work-100-42",
        "toimija",
        "work.started",
        None,
        serde_json::json!({"session":"100-42"}),
    );
    write(
        &"a".repeat(64),
        "sykli",
        "check.finished",
        Some("work-100-42"),
        serde_json::json!({"run":"1".repeat(64), "outcome":"passed"}),
    );

    git_in(
        &work,
        &[
            "-c",
            "user.name=Demo",
            "-c",
            "user.email=demo@example.org",
            "commit",
            "--allow-empty",
            "-m",
            "Linked automatically",
            "-m",
            "Agent-Session: claude native",
        ],
    );
    let out = Command::new(env!("CARGO_BIN_EXE_vessa"))
        .current_dir(&work)
        .env("TOIMIJA_SESSION", "100-42")
        .env("TOIMIJA_WORK_STARTED_ID", "work-100-42")
        .env("TOIMIJA_REPO_ROOT", &work)
        .args(["hook", "post-commit"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let bin = programs(None);
    let collect = || vessa_with(&bin, &["collect"], &state, given.to_str().unwrap());
    let digest = || {
        vessa_with(
            &bin,
            &["digest", "--no-collect", "--json"],
            &state,
            given.to_str().unwrap(),
        )
    };
    let out = collect();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let snapshot: serde_json::Value = serde_json::from_slice(&digest().stdout).unwrap();
    let traces = snapshot["repos"][0]["traces"]
        .as_array()
        .expect("one linked trace");
    assert_eq!(traces.len(), 1);
    let row = &traces[0];
    assert_eq!(row["start"], "work-100-42");
    assert_eq!(row["check"], "a".repeat(64));
    assert_eq!(row["run"], "1".repeat(64));
    assert_eq!(row["outcome"], "passed");
    assert_eq!(row["agent"], "claude");
    assert_eq!(row["session"], "native");
    // Nothing says a trace is missing: the handshake linked it.
    assert!(snapshot["repos"][0].get("trace_warning").is_none());

    for path in [main, work, given, state, bin] {
        std::fs::remove_dir_all(path).unwrap();
    }
}

/// A check whose run is not a digest id is not linked automatically: the
/// hook says so and marks the trace `link_missing`, and the digest reports
/// the incomplete trace instead of showing a link — hook and digest never
/// disagree. Before, the hook linked silently and copied the malformed run,
/// which the digest then refused.
#[cfg(unix)]
#[test]
fn a_check_without_a_digest_run_is_not_linked_and_the_gap_is_said() {
    let bin = programs(None);
    for (name, run) in [
        ("malformed", serde_json::json!("not-a-digest")),
        ("null", serde_json::json!(null)),
    ] {
        let state = temp(&format!("state-{name}"));
        let given = temp(&format!("given-{name}"));
        let main = temp(&format!("main-{name}"));
        for dir in [&state, &given, &main] {
            std::fs::create_dir_all(dir).unwrap();
        }
        git_init(&main);
        commit_base(&main);
        let work = temp(&format!("auto-link-bad-run-{name}"));
        git_in(
            &main,
            &["worktree", "add", "--detach", work.to_str().unwrap()],
        );
        session_in(&given, "native", &work);

        // One concluded check for the operation, and its work start; the
        // check's run is not a digest id.
        let dir = main.join(".git/false/occurrences");
        std::fs::create_dir_all(&dir).unwrap();
        let write =
            |id: &str, source: &str, kind: &str, parent: Option<&str>, data: serde_json::Value| {
                let event = serde_json::json!({
                    "id": id, "source": source, "type": kind, "severity": "info",
                    "schema_id": format!("sdlc.{kind}"), "schema_version": "1",
                    "timestamp": "2026-01-01T00:00:00Z", "correlation_keys": ["100-42"],
                    "causation_id": parent, "data": data
                });
                std::fs::write(dir.join(format!("{id}.json")), event.to_string()).unwrap();
            };
        write(
            "work-100-42",
            "toimija",
            "work.started",
            None,
            serde_json::json!({"session":"100-42"}),
        );
        write(
            &"a".repeat(64),
            "sykli",
            "check.finished",
            Some("work-100-42"),
            serde_json::json!({"run":run, "outcome":"passed"}),
        );

        git_in(
            &work,
            &[
                "-c",
                "user.name=Demo",
                "-c",
                "user.email=demo@example.org",
                "commit",
                "--allow-empty",
                "-m",
                "Not linked.",
                "-m",
                "Agent-Session: claude native",
            ],
        );
        let out = Command::new(env!("CARGO_BIN_EXE_vessa"))
            .current_dir(&work)
            .env("TOIMIJA_SESSION", "100-42")
            .env("TOIMIJA_WORK_STARTED_ID", "work-100-42")
            .env("TOIMIJA_REPO_ROOT", &work)
            .env_remove("VESSA_CHECK_RUN")
            .args(["hook", "post-commit"])
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        // The hook says the link is missing, and marks the trace so.
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("no unique check for this work"),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let traced = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name())
            .find(|name| name.to_string_lossy().starts_with("claude-native-"))
            .expect("the hook wrote one trace");
        let event: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join(traced)).unwrap()).unwrap();
        assert!(event["causation_id"].is_null(), "{event}");
        assert_eq!(event["data"]["link_missing"], true);
        assert!(event["data"].get("run").is_none(), "{event}");

        // The digest agrees: no linked trace is shown, and the gap is said.
        let collect = vessa_with(&bin, &["collect"], &state, given.to_str().unwrap());
        assert_eq!(
            collect.status.code(),
            Some(4),
            "{}",
            String::from_utf8_lossy(&collect.stderr)
        );
        let out = vessa_with(
            &bin,
            &["digest", "--no-collect", "--json"],
            &state,
            given.to_str().unwrap(),
        );
        assert_eq!(out.status.code(), Some(4));
        let snapshot: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let repo = &snapshot["repos"][0];
        assert_eq!(repo["traces"].as_array().map_or(0, Vec::len), 0);
        assert!(repo["trace_warning"].is_string());

        for path in [main, work, given, state] {
            std::fs::remove_dir_all(path).unwrap();
        }
    }
    std::fs::remove_dir_all(bin).unwrap();
}

/// The work is one row per clone: sessions in three worktrees of one
/// clone are one repository, named by its main worktree, judged once.
/// Before, each worktree was a row of its own, each with the same proof.
#[cfg(unix)]
#[test]
fn the_work_is_one_row_per_clone_however_many_worktrees() {
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    let main = temp("widget");
    std::fs::create_dir_all(&main).unwrap();
    git_init(&main);
    commit_base(&main);
    let mut worktrees = Vec::new();
    for name in ["one", "two"] {
        let worktree = temp(&format!("widget-{name}"));
        git_in(
            &main,
            &[
                "worktree",
                "add",
                "--quiet",
                "-b",
                name,
                worktree.to_str().unwrap(),
            ],
        );
        session_in(&given, name, &worktree);
        worktrees.push(worktree);
    }
    session_in(&given, "main", &main);
    let bin = programs(None);
    let out = vessa_with(&bin, &["collect"], &state, given.to_str().unwrap());
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let snapshot: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(state.join("vessa/collected.json")).unwrap())
            .unwrap();
    let repos = snapshot["repos"].as_array().unwrap();
    assert_eq!(repos.len(), 1, "one clone, one row: {repos:?}");
    assert_eq!(
        repos[0]["name"],
        main.file_name().unwrap().to_string_lossy().as_ref()
    );
    let asked = std::fs::read_to_string(bin.join("sykli-args")).unwrap();
    assert_eq!(
        asked
            .lines()
            .filter(|line| *line == "status --json")
            .count(),
        1,
        "sykli is asked once per clone: {asked}"
    );
    for dir in [state, given, main, bin] {
        std::fs::remove_dir_all(dir).unwrap();
    }
    for worktree in worktrees {
        std::fs::remove_dir_all(worktree).unwrap();
    }
}

/// A clone whose common folder is a bare repository named `.git` has no
/// main worktree: sykli is asked in the worktree a session ran in, never in
/// the folder that holds the bare repository.
#[cfg(unix)]
#[test]
fn sykli_is_asked_in_a_worktree_a_session_ran_in() {
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    let source = temp("source");
    std::fs::create_dir_all(&source).unwrap();
    git_init(&source);
    commit_base(&source);
    let holder = temp("holder");
    std::fs::create_dir_all(&holder).unwrap();
    git_in(
        &holder,
        &[
            "clone",
            "--quiet",
            "--bare",
            source.to_str().unwrap(),
            ".git",
        ],
    );
    let worktree = temp("linked");
    git_in(
        &holder.join(".git"),
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "w",
            worktree.to_str().unwrap(),
        ],
    );
    session_in(&given, "linked", &worktree);
    let bin = programs(None);
    // The fake sykli also says where it was asked.
    let script = std::fs::read_to_string(bin.join("sykli")).unwrap();
    let said_where = script.replacen(
        "dir=\"${0%/*}\"\n",
        "dir=\"${0%/*}\"\nprintf '%s\\n' \"$PWD\" >> \"$dir/sykli-cwd\"\n",
        1,
    );
    assert_ne!(script, said_where);
    std::fs::write(bin.join("sykli"), said_where).unwrap();
    let out = vessa_with(&bin, &["collect"], &state, given.to_str().unwrap());
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let asked_in = std::fs::read_to_string(bin.join("sykli-cwd")).unwrap();
    let linked = std::fs::canonicalize(&worktree).unwrap();
    assert!(
        !asked_in.is_empty()
            && asked_in
                .lines()
                .all(|cwd| std::fs::canonicalize(cwd).unwrap() == linked),
        "{asked_in}"
    );
    for dir in [state, given, source, holder, worktree, bin] {
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// The team's open work, as GitHub says it: the open pull requests of the
/// owners of the work's repositories, asked once per collect, latest
/// change first. Yair, 2026-12-02: vessa shows what teammates are doing.
#[cfg(unix)]
#[test]
fn now_is_the_teams_open_work_as_github_says_it() {
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    let repo = session_in_a_github_repo(&given, "acme");
    let answer = serde_json::json!({
        "total_count": 2, "incomplete_results": false,
        "items": [
            {"user": {"login": "yair"}, "draft": false, "number": 3,
             "repository_url": "https://api.github.com/repos/acme/demo",
             "title": "Older change", "updated_at": "2026-12-01T10:00:00Z",
             "html_url": "https://github.com/acme/demo/pull/3"},
            {"user": {"login": "dima"}, "draft": true, "number": 7,
             "repository_url": "https://api.github.com/repos/acme/demo",
             "title": "Let a cluster enrol", "updated_at": "2026-12-02T00:00:00Z",
             "html_url": "https://github.com/acme/demo/pull/7"}
        ]
    });
    let bin = programs(Some(&answer));
    let out = vessa_with(&bin, &["collect"], &state, given.to_str().unwrap());
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let asked = std::fs::read_to_string(bin.join("gh-args")).unwrap();
    assert_eq!(asked.lines().count(), 1, "one question to GitHub: {asked}");
    assert!(asked.starts_with("api -X GET search/issues"), "{asked}");
    assert!(asked.contains("q=is:pr is:open user:acme"), "{asked}");

    let out = vessa_with(
        &bin,
        &["digest", "--no-collect", "--since", "24h"],
        &state,
        given.to_str().unwrap(),
    );
    assert_eq!(out.status.code(), Some(0));
    let said = stdout(&out);
    let dima = said.find("demo#7  dima  draft  Let a cluster enrol");
    let yair = said.find("demo#3  yair  Older change");
    assert!(said.contains("now on GitHub"), "{said}");
    assert!(
        dima.is_some() && yair.is_some() && dima < yair,
        "latest change first: {said}"
    );
    let out = vessa_with(
        &bin,
        &["digest", "--no-collect", "--json"],
        &state,
        given.to_str().unwrap(),
    );
    let record: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(record["now"]["owners"], serde_json::json!(["acme"]));
    assert_eq!(record["now"]["pull_requests"].as_array().unwrap().len(), 2);
    assert_eq!(record["now"]["pull_requests"][0]["number"], 7);
    assert_eq!(record["now"]["pull_requests"][0]["draft"], true);
    for dir in [state, given, repo, bin] {
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// GitHub not read is a gap, never "nothing open".
#[cfg(unix)]
#[test]
fn github_not_read_is_a_gap_never_nothing_open() {
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    let repo = session_in_a_github_repo(&given, "acme");
    let bin = programs(None);
    let out = vessa_with(&bin, &["collect"], &state, given.to_str().unwrap());
    assert_eq!(out.status.code(), Some(4));
    let out = vessa_with(
        &bin,
        &["digest", "--no-collect", "--since", "24h"],
        &state,
        given.to_str().unwrap(),
    );
    assert_eq!(out.status.code(), Some(4));
    let said = stdout(&out);
    assert!(said.contains("now on GitHub: not read"), "{said}");
    assert!(said.contains("GitHub not read (see now)"), "{said}");
    let out = vessa_with(
        &bin,
        &["digest", "--no-collect", "--json"],
        &state,
        given.to_str().unwrap(),
    );
    let record: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(record["now"]["warning"].is_string(), "{record}");
    assert_eq!(record["now"]["pull_requests"], serde_json::json!([]));
    for dir in [state, given, repo, bin] {
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// A snapshot from a vessa that did not ask GitHub is a gap: the digest
/// says GitHub was not asked, and exits 4, rather than an all-clear.
#[test]
fn a_snapshot_that_never_asked_github_is_a_gap() {
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    transcript(&given, "old", 0, 10, 10);
    let out = vessa(&["collect"], &state, given.to_str().unwrap());
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    // The same snapshot as an older vessa wrote it: no `now` at all.
    let path = state.join("vessa/collected.json");
    let mut snapshot: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert!(
        snapshot["now"].is_object(),
        "a collect now always records it"
    );
    snapshot.as_object_mut().unwrap().remove("now");
    std::fs::write(&path, serde_json::to_vec(&snapshot).unwrap()).unwrap();
    let out = vessa(
        &["digest", "--no-collect", "--since", "24h"],
        &state,
        given.to_str().unwrap(),
    );
    assert_eq!(out.status.code(), Some(4));
    let said = stdout(&out);
    assert!(said.contains("now on GitHub: not asked"), "{said}");
    assert!(said.contains("GitHub not read (see now)"), "{said}");
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}

/// No git to ask is a gap: the work's repositories, and so their owners,
/// are unknown, never none.
#[cfg(unix)]
#[test]
fn no_git_to_ask_is_a_gap() {
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    let repo = session_in_a_github_repo(&given, "acme");
    let empty = temp("no-programs");
    std::fs::create_dir_all(&empty).unwrap();
    let out = vessa_with(&empty, &["collect"], &state, given.to_str().unwrap());
    assert_eq!(out.status.code(), Some(4));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("git cannot run"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    for dir in [state, given, repo, empty] {
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// git that fails for another reason than "not a git repository" (here
/// dubious ownership) leaves that work unknown, said and a gap; it is not
/// read as a folder in no repository.
#[cfg(unix)]
#[test]
fn a_git_failure_is_said_never_read_as_no_repository() {
    use std::os::unix::fs::PermissionsExt;
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    let repo = session_in_a_github_repo(&given, "acme");
    let bin = temp("bin-dubious");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(
        bin.join("git"),
        "#!/bin/sh\necho \"fatal: detected dubious ownership in repository at '$PWD'\" >&2\nexit 128\n",
    )
    .unwrap();
    std::fs::set_permissions(bin.join("git"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = vessa_with(&bin, &["collect"], &state, given.to_str().unwrap());
    assert_eq!(out.status.code(), Some(4));
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("dubious ownership"), "{said}");
    // A worktree whose repository is gone is a repository unknown, said.
    std::fs::write(
        bin.join("git"),
        "#!/bin/sh\necho 'fatal: not a git repository: /gone/.git/worktrees/x' >&2\nexit 128\n",
    )
    .unwrap();
    let out = vessa_with(&bin, &["collect"], &state, given.to_str().unwrap());
    assert_eq!(out.status.code(), Some(4));
    // A folder in no repository is still no gap.
    std::fs::write(
        bin.join("git"),
        "#!/bin/sh\necho 'fatal: not a git repository (or any of the parent directories): .git' >&2\nexit 128\n",
    )
    .unwrap();
    let out = vessa_with(&bin, &["collect"], &state, given.to_str().unwrap());
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    for dir in [state, given, repo, bin] {
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// GitHub counting open pull requests and listing none is not "none open".
#[cfg(unix)]
#[test]
fn a_count_without_a_list_is_never_none_open() {
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    let repo = session_in_a_github_repo(&given, "acme");
    let answer = serde_json::json!({"total_count": 3, "incomplete_results": false, "items": []});
    let bin = programs(Some(&answer));
    let out = vessa_with(&bin, &["collect"], &state, given.to_str().unwrap());
    assert_eq!(out.status.code(), Some(4));
    let out = vessa_with(
        &bin,
        &["digest", "--no-collect", "--since", "24h"],
        &state,
        given.to_str().unwrap(),
    );
    let said = stdout(&out);
    assert!(!said.contains("none open"), "{said}");
    assert!(said.contains("counted 3 open and listed 0"), "{said}");
    for dir in [state, given, repo, bin] {
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// GitHub counting more than it listed, on a page that could hold them
/// all, is a list cut short: said, and the rest counted by GitHub's count.
#[cfg(unix)]
#[test]
fn fewer_listed_than_counted_is_said() {
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    let repo = session_in_a_github_repo(&given, "acme");
    let item = |number: u64| {
        serde_json::json!({
            "user": {"login": "dima"}, "draft": false, "number": number,
            "repository_url": "https://api.github.com/repos/acme/demo",
            "title": "Enrol", "updated_at": "2026-12-02T00:00:00Z",
            "html_url": "https://github.com/acme/demo/pull/7"
        })
    };
    let answer = serde_json::json!({
        "total_count": 3, "incomplete_results": false, "items": [item(1), item(2)]
    });
    let bin = programs(Some(&answer));
    let out = vessa_with(&bin, &["collect"], &state, given.to_str().unwrap());
    assert_eq!(out.status.code(), Some(4));
    let out = vessa_with(
        &bin,
        &["digest", "--no-collect", "--since", "24h"],
        &state,
        given.to_str().unwrap(),
    );
    let said = stdout(&out);
    assert!(said.contains("counted 3 open and listed 2"), "{said}");
    // With part of the list missing, the rest is a floor, not a count.
    assert!(said.contains("and at least 1 more"), "{said}");
    for dir in [state, given, repo, bin] {
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// WP-00 finding V2, ratified D-16 behavior.
///
/// A path the command line controls must not reach the terminal raw. Three
/// vectors retain the original attack: an ESC-and-newline path, a newline
/// alone (no controls, so only the forged-line check can catch it), and a
/// newline followed by an indented marker, which a plain `starts_with` line
/// check would miss. The exit code stays 4: a missing input is still a gap,
/// said on either stream, never silenced or guessed away. A safe rendering
/// may keep marker text inline inside the one original warning line, but
/// never as its own line, indented or not.
#[test]
fn a_missing_input_path_cannot_inject_terminal_controls_or_warning_lines() {
    // Every violation found, across all three vectors, so one run shows them
    // all.
    let mut violations: Vec<String> = Vec::new();
    for (name, evil, visible) in [
        (
            "esc-and-newline",
            format!(
                "{}\u{1b}[31mRED\u{1b}[0m\nFORGED-LINE-MARKER forged warning",
                temp("v2-missing-esc").display()
            ),
            "\\u{1b}[31mRED\\u{1b}[0m\\nFORGED-LINE-MARKER forged warning",
        ),
        (
            "newline-only",
            format!(
                "{}\nFORGED-LINE-MARKER forged warning",
                temp("v2-missing-plain").display()
            ),
            "\\nFORGED-LINE-MARKER forged warning",
        ),
        (
            "indented-continuation",
            format!(
                "{}\n   FORGED-LINE-MARKER forged warning",
                temp("v2-missing-indented").display()
            ),
            "\\n   FORGED-LINE-MARKER forged warning",
        ),
    ] {
        let state = temp("v2-state");
        std::fs::create_dir_all(&state).unwrap();
        let out = vessa(&["collect"], &state, &evil);
        let out_text = String::from_utf8_lossy(&out.stdout).into_owned();
        let err_text = String::from_utf8_lossy(&out.stderr).into_owned();
        // A missing input is still a gap: exit 4, and said on some stream.
        if out.status.code() != Some(4) {
            violations.push(format!("{name}: exit {:?}, want 4", out.status.code()));
        }
        let combined = format!("{out_text}{err_text}");
        if !combined.contains("No such file or directory") {
            violations.push(format!(
                "{name}: the unreadable input must still be said, never silenced: {err_text:?}"
            ));
        }
        if !combined.contains(visible) {
            violations.push(format!(
                "{name}: the diagnostic was not visibly preserved: {combined:?}"
            ));
        }
        for (stream, text) in [("stdout", &out_text), ("stderr", &err_text)] {
            // No raw terminal controls: newlines only as line terminators.
            if text.chars().any(|c| c.is_control() && c != '\n') {
                violations.push(format!(
                    "{name}: raw control character on {stream}: {text:?}"
                ));
            }
            // No attacker-created warning line: the marker must not open any
            // line, even after leading whitespace. Inline inside the one
            // original warning line is a safe rendering and allowed.
            if text
                .lines()
                .any(|line| line.trim_start().starts_with("FORGED-LINE-MARKER"))
            {
                violations.push(format!(
                    "{name}: the path forged a warning line on {stream}: {text:?}"
                ));
            }
        }
        let _ = std::fs::remove_dir_all(state);
    }
    assert!(
        violations.is_empty(),
        "V2: input path reached the terminal raw:\n{}",
        violations.join("\n")
    );
}

/// The hostile cwd and warning vectors stay intact. Terminal text visibly
/// escapes them and redacts the synthetic key on both streams. Digest JSON is
/// instead a data-only machine contract: parsing it returns the exact original
/// evidence, and its raw stdout is explicitly not terminal-safe text.
#[test]
fn digest_text_escapes_hostile_cwd_and_warnings_while_json_preserves_data() {
    let state = temp("v2-json-state");
    let given = temp("v2-json-given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    let key = ["gh", "p_", "Ab3dE5gH7jK9mN1pQ3sT5vW7yZ9bC1dF3hJ5"].concat();
    let cwd = format!("/work/safe\u{202e}\n   FORGED-CWD {key}");
    let warning = format!("source\u{1b}[31m\n\tFORGED-WARNING {key}");
    let at = now().to_rfc3339();
    let snapshot = serde_json::json!({
        "schema": "vessa-collected.v4",
        "at": at,
        "sessions": [{
            "agent": "claude", "id": "safe", "started_at": at, "last_at": at,
            "subagents": 0, "cwd": cwd, "limitations": 0,
        }],
        "unplaced": 0,
        "warnings": [warning],
    });
    let path = state.join("vessa/collected.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, serde_json::to_vec_pretty(&snapshot).unwrap()).unwrap();
    let original = std::fs::read(&path).unwrap();

    for json in [false, true] {
        let mut args = vec!["digest", "--no-collect", "--since", "24h"];
        if json {
            args.push("--json");
        }
        let out = vessa(&args, &state, given.to_str().unwrap());
        assert_eq!(out.status.code(), Some(4), "{out:?}");
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        let mut terminal_streams = vec![("stderr", &stderr)];
        if !json {
            terminal_streams.push(("stdout", &stdout));
        }
        for (stream, text) in terminal_streams {
            assert!(
                !text
                    .chars()
                    .any(|c| (c.is_control() && c != '\n') || matches!(c, '\u{202e}' | '\u{2066}')),
                "raw terminal character on {stream}: {text:?}"
            );
            assert!(
                !text
                    .lines()
                    .any(|line| line.trim_start().starts_with("FORGED-")),
                "attacker-created line on {stream}: {text:?}"
            );
            assert!(
                !text.contains(&key),
                "secret-looking cwd on {stream}: {text:?}"
            );
        }
        if json {
            let record: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(record["sessions"][0]["cwd"].as_str().unwrap(), cwd);
            assert_eq!(record["warnings"][0].as_str().unwrap(), warning);
            assert!(stdout.contains(&key), "raw JSON data was rewritten");
        } else {
            assert!(stdout.contains("not all read:"), "{stdout:?}");
            assert!(stdout.contains("1 source warning"), "{stdout:?}");
            assert!(stdout.contains("[redacted]"), "{stdout:?}");
            assert!(stdout.contains("\\u{202e}"), "{stdout:?}");
            assert!(stdout.contains("\\n   FORGED-CWD"), "{stdout:?}");
        }
    }
    assert_eq!(std::fs::read(&path).unwrap(), original);
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}

/// Legitimate evidence is data first. Digest JSON round-trips exact ids, cwd
/// and warnings for its declared Toimija consumer; terminal text instead uses
/// visible, reversible escapes and preserves ordinary Unicode. No real
/// transcript, credential, Git, GitHub or sykli program is involved.
#[test]
fn legitimate_multiline_tab_and_unicode_survive_text_and_json_projections() {
    let state = temp("fidelity-state");
    let given = temp("fidelity-given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    let at = now().to_rfc3339();
    let ordinary = "a1b2c3d4-5e6f-7a8b-9c0d-1e2f3a4b5c6d";
    let parent = "b2c3d4e5-6f7a-8b9c-0d1e-2f3a4b5c6d7e";
    let agent = "9f86d081884c7d659a2feaa0c55ad015";
    let compound = format!("{parent}/{agent}");
    let cwd = "/work/legit\nmultiline\tcwd-δ🙂";
    let warning = "legit warning\nnext\tδ🙂";
    let session = |id: &str, cwd: &str| {
        serde_json::json!({
            "agent": "claude", "id": id, "started_at": at, "last_at": at,
            "subagents": 0, "cwd": cwd, "limitations": 0,
        })
    };
    let snapshot = serde_json::json!({
        "schema": "vessa-collected.v4",
        "at": at,
        "sessions": [session(ordinary, cwd), session(&compound, "/work/unicode-δ🙂")],
        "unplaced": 0,
        "warnings": [warning],
        "work_unread": warning,
    });
    let path = state.join("vessa/collected.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, serde_json::to_vec_pretty(&snapshot).unwrap()).unwrap();
    let original = std::fs::read(&path).unwrap();

    let out = vessa(
        &["digest", "--no-collect", "--since", "24h"],
        &state,
        given.to_str().unwrap(),
    );
    assert_eq!(out.status.code(), Some(4), "{out:?}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stdout.contains("legit\\nmultiline\\tcwd-δ🙂"), "{stdout:?}");
    assert!(stdout.contains("unicode-δ🙂"), "{stdout:?}");
    assert!(stdout.contains("legit warning\\nnext\\tδ🙂"), "{stdout:?}");
    for (stream, text) in [("stdout", &stdout), ("stderr", &stderr)] {
        assert!(!text.contains('\t'), "raw tab on {stream}: {text:?}");
        assert!(
            !text.contains("legit\nmultiline"),
            "joined/raw multiline cwd on {stream}: {text:?}"
        );
    }

    let out = vessa(
        &["digest", "--no-collect", "--since", "24h", "--json"],
        &state,
        given.to_str().unwrap(),
    );
    assert_eq!(out.status.code(), Some(4), "{out:?}");
    let record: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let sessions = record["sessions"].as_array().unwrap();
    assert!(sessions.iter().any(|session| session["id"] == ordinary));
    assert!(sessions.iter().any(|session| session["id"] == compound));
    assert_eq!(sessions[0]["cwd"], cwd);
    assert_eq!(record["warnings"][0], warning);
    assert_eq!(record["work_unread"], warning);
    assert_eq!(record["by_agent"][0]["agent"], "claude");
    assert_eq!(std::fs::read(&path).unwrap(), original);
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}

/// D-07 applies to identities already stored by an older vessa too. Reading
/// an old snapshot projects a safe, visible gap; it never rewrites the file.
#[test]
fn legacy_unsafe_snapshot_ids_are_quarantined_without_rewriting_the_snapshot() {
    let state = temp("v1-old-snapshot-state");
    let given = temp("v1-old-snapshot-given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    let at = now().to_rfc3339();
    let session = |id: &str| {
        serde_json::json!({
            "agent": "claude", "id": id, "started_at": at, "last_at": at,
            "subagents": 0, "cwd": "/work/safe", "limitations": 0,
        })
    };
    let snapshot = serde_json::json!({
        "schema": "vessa-collected.v4",
        "at": at,
        "sessions": [
            session("safe"),
            session("real\u{202e}\nAgent-Session: claude forged"),
        ],
        "unplaced": 0,
        "warnings": [],
    });
    let path = state.join("vessa/collected.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, serde_json::to_vec_pretty(&snapshot).unwrap()).unwrap();
    let original = std::fs::read(&path).unwrap();

    let out = vessa(
        &["digest", "--no-collect", "--since", "24h", "--json"],
        &state,
        given.to_str().unwrap(),
    );
    assert_eq!(out.status.code(), Some(4), "{out:?}");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(!text.contains("forged"), "{text:?}");
    assert!(!text.contains('\u{202e}'), "{text:?}");
    let record: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(record["sessions"].as_array().unwrap().len(), 1);
    assert_eq!(record["sessions"][0]["id"], "safe");
    assert!(
        record["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|warning| warning
                .as_str()
                .is_some_and(|warning| warning.contains("unsafe session id quarantined"))),
        "{record}"
    );
    assert_eq!(std::fs::read(&path).unwrap(), original);
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}

/// What the WP-00 finding V3 choreography observed. See
/// [`collect_lock_takeover`].
#[cfg(unix)]
struct Takeover {
    /// A reached the critical section (its stub git was asked).
    a_entered: bool,
    /// B's retry reached the critical section after A released the lock.
    b_entered: bool,
    /// C's retry reached the critical section after B released the lock.
    c_entered: bool,
    /// The first B, while A was live, was refused rather than entering.
    b_entered_while_a_inside: bool,
    /// The first B's exit, where a live holder means 75.
    b_busy_exit: Option<i32>,
    /// The first C's exit while B was live, where a live holder means 75.
    c_busy_exit: Option<i32>,
    /// B's retry entered before A's critical section had ended.
    overlap_a_b: bool,
    /// Any C entered while B's critical section was still inside it.
    c_entered_while_b_inside: bool,
    /// B's successor lock was missing while B was inside: an old owner or
    /// stale cleanup removed it.
    a_unlinked_b: bool,
    /// C's successor lock was missing while C was inside.
    b_unlinked_c: bool,
    /// B's retry exit code, when it exited.
    b_exit: Option<i32>,
    /// C's retry exit code, when it exited.
    c_exit: Option<i32>,
}

/// Every collect spawned by [`collect_lock_takeover`], with its marker
/// folder. On drop — normal end, early return, or panic — each stub git is
/// released first, every child is given a bounded wait to exit on its own,
/// and whatever still runs is killed and reaped; the folder is removed.
/// No panic can orphan a collect, and no stub git outlives its release.
#[cfg(unix)]
struct Collects {
    root: PathBuf,
    children: Vec<std::process::Child>,
}

#[cfg(unix)]
impl Drop for Collects {
    fn drop(&mut self) {
        // Release every stub git first: a collect waiting on its stub can
        // then finish on its own, and a released stub exits within one sleep
        // interval even if its collect is killed afterwards.
        for who in ["a", "b", "b-retry", "c", "c-retry"] {
            let _ = std::fs::write(self.root.join(format!("go-{who}")), b"");
        }
        // Bounded wait for natural exits; only then kill and reap.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let running = self
                .children
                .iter_mut()
                .any(|child| !matches!(child.try_wait(), Ok(Some(_))));
            if !running || std::time::Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        for child in &mut self.children {
            let _ = child.kill();
            let _ = child.wait();
        }
        // The stub of a killed collect is nobody's child here and may write its
        // last marker while the directory is being removed: try again then.
        for _ in 0..50 {
            match std::fs::remove_dir_all(&self.root) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                _ => break,
            }
        }
    }
}

/// Wait until `marker` exists or `child` exits, whichever comes first,
/// bounded: whether the marker was seen.
#[cfg(unix)]
fn wait_marker(marker: &std::path::Path, child: &mut std::process::Child) -> bool {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        if marker.exists() {
            return true;
        }
        if matches!(child.try_wait(), Ok(Some(_))) {
            return false;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// Wait for `child` to exit, bounded; its code, or none if it had to be
/// killed.
#[cfg(unix)]
fn wait_exit(child: &mut std::process::Child) -> Option<i32> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            return status.code();
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// Wait for either a critical-section marker or a bounded child exit.  This
/// lets a busy attempt fail quickly while still detecting an illegal entry
/// without waiting for the longer marker timeout.
#[cfg(unix)]
fn wait_outcome(marker: &std::path::Path, child: &mut std::process::Child) -> (bool, Option<i32>) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        if marker.exists() {
            return (true, None);
        }
        if let Ok(Some(status)) = child.try_wait() {
            return (false, status.code());
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return (false, None);
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// The built `examples/lock_stub.rs` helper binary, wherever cargo put it:
/// `<target>/debug/examples/lock_stub`, or a metadata-hashed
/// `lock_stub-<hash>` beside it — the gate's own test target dir receives
/// only the hashed name, so the plain path cannot be assumed. Prefers a
/// helper that is not older than its source (the plain name first, then
/// the most recently built hashed one); ignores non-executables (`.d`,
/// `.o`, `.rmeta`). A filtered `cargo test` builds no example at all, and
/// the panic says so; a filtered run in an existing target dir can also
/// leave only stale helpers beside a newer source, which is caught by the
/// mtime check and said just as loudly (second and third independent
/// reviews, look).
#[cfg(unix)]
fn lock_stub_helper() -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let exe = std::env::current_exe().unwrap();
    let examples = exe
        .parent()
        .and_then(|deps| deps.parent())
        .map(|target| target.join("examples"))
        .unwrap();
    let modified = |path: &PathBuf| {
        std::fs::metadata(path)
            .and_then(|m| m.modified())
            .unwrap_or(std::time::SystemTime::UNIX_EPOCH)
    };
    let plain = |path: &PathBuf| path.file_name().and_then(|n| n.to_str()) == Some("lock_stub");
    let mut candidates: Vec<PathBuf> = std::fs::read_dir(&examples)
        .unwrap_or_else(|e| panic!("read {examples:?}: {e}"))
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            (plain(path) || name.starts_with("lock_stub-"))
                && path.is_file()
                && std::fs::metadata(path)
                    .map(|m| m.permissions().mode() & 0o111 != 0)
                    .unwrap_or(false)
        })
        .collect();
    candidates.sort_by(|a, b| {
        plain(b)
            .cmp(&plain(a))
            .then_with(|| modified(b).cmp(&modified(a)))
    });
    // A filtered run in an existing target dir can leave an older helper
    // beside a newer source: prefer a candidate that is not older than the
    // source — the plain name first, then the most recently built — so a
    // stale plain-name alias never shadows a freshly built hashed helper,
    // and say so loudly when none is usable (third independent review,
    // look).
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("examples")
        .join("lock_stub.rs");
    let edited = std::fs::metadata(&source).and_then(|m| m.modified()).ok();
    let usable = |path: &PathBuf| edited.is_none_or(|s| modified(path) >= s);
    if let Some(chosen) = candidates.iter().find(|path| usable(path)) {
        return chosen.clone();
    }
    if candidates.is_empty() {
        panic!(
            "no built lock_stub example under {examples:?}; run the full \
             `cargo test --workspace --locked` (a filtered run builds no examples)"
        );
    }
    panic!(
        "every lock_stub helper under {examples:?} is older than its source {source:?}; \
         run the full `cargo test --workspace --locked` to rebuild it"
    )
}

/// WP-00 finding V3's scenario, deterministic and bounded under D-18: A
/// holds the OS-backed collect lock inside the critical section and its
/// mtime is aged. B's first attempt must get busy rather than overlap; after
/// A exits, B's retry recovers the dead holder. C's first attempt must get
/// busy while B is live, and C's retry recovers after B exits. The old
/// adversarial mtime and successor-cleanup vectors remain, but an illegal
/// live-takeover is now a failed precondition, never a required setup.
///
/// Each collect is a real `vessa collect` process whose whole PATH is a stub
/// `git` that marks its entry into the critical section, waits for a
/// release file, and marks its leave — so "inside" is observed through the
/// stub, never through a real wait. The stub also stops waiting after a
/// bounded number of intervals, so it cannot outlive the harness. Every
/// wait is bounded, and the [`Collects`] guard releases and reaps every
/// child on any exit path.
#[cfg(unix)]
fn collect_lock_takeover(name: &str) -> Takeover {
    use std::process::Stdio;
    use std::time::Duration;

    let root = temp(name);
    let mut collects = Collects {
        root: root.clone(),
        children: Vec::new(),
    };
    let state = root.join("state");
    let given = root.join("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    // One session whose folder exists: each collect asks git of it, once.
    session_in(&given, "s", &given);
    let lock = state.join("vessa/collect.lock");
    let marker = |kind: &str, who: &str| root.join(format!("{kind}-{who}"));

    // A git stub per collect, on a PATH of its own: a symlink to the Rust
    // helper `examples/lock_stub.rs` (AGENTS.md rules this repository Rust
    // only; the previous generated shell script carried the wait's polling,
    // arithmetic and process-liveness logic — first independent review,
    // blocking). The helper marks its entry into the critical section, waits
    // bounded for its release file, marks its leave, and answers that the
    // folder is in no repository. Absolute paths only: the stub's folder is
    // the whole PATH. The iteration bound, not a liveness probe, is the
    // safety net against a dead harness: the [`Collects`] guard writes every
    // release file on any normal or panic exit, and a harness killed
    // outright leaves each stub waiting at most the bound before it exits on
    // its own.
    // The helper binary is built as an example beside this test binary,
    // under <target>/debug/examples/. Cargo does not always leave the
    // plain-name alias there — the gate's own test target dir held only
    // the metadata-hashed `lock_stub-<hash>` — so the discovery scans the
    // directory for any executable the example produced (see
    // [`lock_stub_helper`]).
    let helper = lock_stub_helper();
    let stub = |who: &str| -> PathBuf {
        let bin = root.join(format!("bin-{who}"));
        std::fs::create_dir_all(&bin).unwrap();
        std::os::unix::fs::symlink(&helper, bin.join("git")).unwrap();
        bin
    };
    // `vessa collect` as a person's shell runs it, with only the stub on
    // PATH, spawning rather than waiting; the child joins the guard.
    let spawn = |who: &str, collects: &mut Collects| -> usize {
        let mut command = Command::new(env!("CARGO_BIN_EXE_vessa"));
        command
            .args(["collect", "--input"])
            .arg(&given)
            .env("XDG_STATE_HOME", &state)
            .env("PATH", stub(who))
            .env("VESSA_LOCK_STUB_WHO", who)
            .env("VESSA_LOCK_STUB_ROOT", &root)
            .env_remove("HOME")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        for marker in [
            "TOIMIJA_SESSION",
            "TOIMIJA_RUN",
            "CLAUDECODE",
            "CLAUDE_CODE_ENTRYPOINT",
            "CLAUDE_CODE_SESSION_ID",
            "CODEX_THREAD_ID",
            "CODEX_SESSION_ID",
            "CODEX_CI",
            "CODEX_SANDBOX",
            "CODEX_SANDBOX_NETWORK_DISABLED",
            "CODEX_MANAGED_BY_NPM",
            "PI_SESSION_ID",
            "PI_CODING_AGENT",
            "OPENCODE",
            "OPENCODE_SESSION_ID",
            "AI_AGENT",
        ] {
            command.env_remove(marker);
        }
        collects.children.push(command.spawn().unwrap());
        collects.children.len() - 1
    };

    // A takes the lock and blocks inside the critical section.
    let a = spawn("a", &mut collects);
    let a_entered = wait_marker(&marker("entered", "a"), &mut collects.children[a]);
    // Preserve the old adversarial mtime vector: eleven minutes old.  It
    // must not make a live A's lock available to B.
    if lock.exists() {
        let file = std::fs::File::options().write(true).open(&lock).unwrap();
        file.set_modified(std::time::SystemTime::now() - Duration::from_secs(11 * 60))
            .unwrap();
    }

    // B's first attempt is while A is still inside.  It must be busy (75),
    // never an A/B overlap.  If a broken implementation enters, release it
    // so the guard and the rest of the scenario remain bounded.
    let b = spawn("b", &mut collects);
    let (b_early, b_busy_exit) = wait_outcome(&marker("entered", "b"), &mut collects.children[b]);
    let b_entered_while_a_inside = b_early && !marker("left", "a").exists();
    if b_early {
        std::fs::write(marker("go", "b"), b"").unwrap();
        let _ = wait_exit(&mut collects.children[b]);
    }

    // A exits.  Only now may B's retry acquire the released OS lock.
    std::fs::write(marker("go", "a"), b"").unwrap();
    let _a_exit = wait_exit(&mut collects.children[a]);
    let b_retry = spawn("b-retry", &mut collects);
    let b_entered = wait_marker(
        &marker("entered", "b-retry"),
        &mut collects.children[b_retry],
    );
    let overlap_a_b = b_entered && !marker("left", "a").exists();
    // The successor's path must still name a lock while B is inside.
    let a_unlinked_b = b_entered && !lock.exists();

    // C's first attempt is while B is inside: busy, never an overlap.
    let c = spawn("c", &mut collects);
    let (c_early, c_busy_exit) = wait_outcome(&marker("entered", "c"), &mut collects.children[c]);
    let mut c_entered_while_b_inside = c_early && !marker("left", "b-retry").exists();
    if c_early {
        std::fs::write(marker("go", "c"), b"").unwrap();
        let _ = wait_exit(&mut collects.children[c]);
    }

    // B exits; C's retry is the dead-holder recovery case.  No collector
    // may be inside at the same time as its predecessor.
    std::fs::write(marker("go", "b-retry"), b"").unwrap();
    let b_exit = wait_exit(&mut collects.children[b_retry]);
    let c_retry = spawn("c-retry", &mut collects);
    let c_entered = wait_marker(
        &marker("entered", "c-retry"),
        &mut collects.children[c_retry],
    );
    c_entered_while_b_inside |= c_entered && !marker("left", "b-retry").exists();
    let b_unlinked_c = c_entered && !lock.exists();
    std::fs::write(marker("go", "c-retry"), b"").unwrap();
    let c_exit = wait_exit(&mut collects.children[c_retry]);

    Takeover {
        a_entered,
        b_entered,
        c_entered,
        b_entered_while_a_inside,
        b_busy_exit,
        c_busy_exit,
        overlap_a_b,
        c_entered_while_b_inside,
        a_unlinked_b,
        b_unlinked_c,
        b_exit,
        c_exit,
    }
}

/// WP-00 finding V3, desired D-18 behavior: an old owner must not unlink a
/// successor's lock.  The aged-mtime vector is retained, but B and C enter
/// only after their predecessor has exited; a missing successor path while
/// that successor is inside is a failure, not a required overlap.
#[cfg(unix)]
#[test]
fn an_old_owner_must_not_unlink_a_successors_collect_lock() {
    let seen = collect_lock_takeover("v3-unlink");
    assert!(
        seen.a_entered && seen.b_entered && seen.c_entered,
        "V3 scenario: A, B's recovery retry and C's recovery retry must all enter; \
         a_entered={} b_entered={} c_entered={}",
        seen.a_entered,
        seen.b_entered,
        seen.c_entered
    );
    assert_eq!(seen.b_busy_exit, Some(75), "live A must refuse B");
    assert_eq!(seen.c_busy_exit, Some(75), "live B must refuse C");
    assert!(
        !seen.a_unlinked_b && !seen.b_unlinked_c,
        "V3: an old owner unlinked its successor's lock: \
         a_unlinked_b={} b_unlinked_c={}",
        seen.a_unlinked_b,
        seen.b_unlinked_c
    );
    assert_eq!(
        seen.b_exit,
        Some(0),
        "B's recovery collect: {:?}",
        seen.b_exit
    );
    assert_eq!(
        seen.c_exit,
        Some(0),
        "C's recovery collect: {:?}",
        seen.c_exit
    );
}

/// WP-00 finding V3, desired D-18 behavior: a new collect must not enter
/// while the lock's holder is still inside.  The first B and C attempts are
/// the adversarial live-holder vectors; their retries prove dead-holder
/// recovery and make any A/B or B/C overlap visible.
#[cfg(unix)]
#[test]
fn a_new_collect_must_not_enter_while_the_lock_holder_is_still_inside() {
    let seen = collect_lock_takeover("v3-overlap");
    assert!(
        seen.a_entered && seen.b_entered && seen.c_entered,
        "V3 scenario: recovery retries must enter after their predecessors exit; \
         a_entered={} b_entered={} c_entered={}",
        seen.a_entered,
        seen.b_entered,
        seen.c_entered
    );
    assert_eq!(seen.b_busy_exit, Some(75), "live A must refuse B");
    assert_eq!(seen.c_busy_exit, Some(75), "live B must refuse C");
    assert!(
        !seen.b_entered_while_a_inside && !seen.overlap_a_b,
        "V3: B overlapped A: early={} overlap={}",
        seen.b_entered_while_a_inside,
        seen.overlap_a_b
    );
    assert!(
        !seen.c_entered_while_b_inside,
        "V3: C entered the critical section while B, the lock's holder, was still inside it (C exit {:?})",
        seen.c_exit
    );
}

/// Third independent review, look: the recovery vectors released each
/// holder normally, so none exercised recovery after abrupt process death,
/// when `Lock::drop` cannot run. A holder killed with SIGKILL inside the
/// critical section leaves the kernel to release the OS lock, and the next
/// collect acquires it — the lock file may remain as a rendezvous, but
/// ownership is the descriptor, never the path's existence.
#[cfg(unix)]
#[test]
fn a_killed_holders_lock_is_recovered_by_the_os() {
    use std::process::Stdio;
    let root = temp("killed-holder");
    let mut collects = Collects {
        root: root.clone(),
        children: Vec::new(),
    };
    let state = root.join("state");
    let given = root.join("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    session_in(&given, "s", &given);
    let marker = |kind: &str, who: &str| root.join(format!("{kind}-{who}"));
    let helper = lock_stub_helper();
    let stub = |who: &str| -> PathBuf {
        let bin = root.join(format!("bin-{who}"));
        std::fs::create_dir_all(&bin).unwrap();
        std::os::unix::fs::symlink(&helper, bin.join("git")).unwrap();
        bin
    };
    let spawn = |who: &str, collects: &mut Collects| -> usize {
        let mut command = Command::new(env!("CARGO_BIN_EXE_vessa"));
        command
            .args(["collect", "--input"])
            .arg(&given)
            .env("XDG_STATE_HOME", &state)
            .env("PATH", stub(who))
            .env("VESSA_LOCK_STUB_WHO", who)
            .env("VESSA_LOCK_STUB_ROOT", &root)
            .env_remove("HOME")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        collects.children.push(command.spawn().unwrap());
        collects.children.len() - 1
    };

    // A takes the lock and is killed inside the critical section: no drop,
    // no explicit unlock, no release file — only the kernel's release on
    // process death remains.
    let a = spawn("a", &mut collects);
    assert!(
        wait_marker(&marker("entered", "a"), &mut collects.children[a]),
        "A never entered the critical section"
    );
    collects.children[a].kill().unwrap();
    let _ = wait_exit(&mut collects.children[a]);
    assert!(
        !marker("left", "a").exists(),
        "the killed holder must not have left normally"
    );

    // B must acquire the lock the kernel released, inside the same stubbed
    // critical section, and finish it.
    let b = spawn("b", &mut collects);
    assert!(
        wait_marker(&marker("entered", "b"), &mut collects.children[b]),
        "the successor never entered: the dead holder's lock was not recovered"
    );
    std::fs::write(marker("go", "b"), b"").unwrap();
    let code = wait_exit(&mut collects.children[b]);
    assert!(
        marker("left", "b").exists(),
        "the successor never finished its critical section"
    );
    // The successor must actually finish the collect, not merely enter and
    // trip its stub's marker: its exit status and the snapshot it publishes
    // are checked (fourth independent review, look).
    assert_eq!(code, Some(0), "the successor collect failed");
    assert!(
        state.join("vessa/collected.json").exists(),
        "the successor published no snapshot"
    );
}

/// WP-07B, LOCK-004: a publication temporary left by a writer that did not
/// finish is said on stderr and left in place — never silently guessed at
/// and deleted — while the snapshot still publishes completely beside it.
/// The previous code said nothing about leftovers, so it fails this test.
#[test]
fn a_publication_leftover_is_said_and_left_in_place() {
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    let vessa_dir = state.join("vessa");
    std::fs::create_dir_all(&vessa_dir).unwrap();
    let leftover = vessa_dir.join("collected.json.tmp-99999");
    std::fs::write(&leftover, b"interrupted").unwrap();
    // One session, so the collect itself is complete (exit 0) and the
    // assertion below is about the publication, not a partial collect.
    transcript(&given, "fresh", 1, 1_400_000, 302_000);
    let out = vessa(&["collect"], &state, given.to_str().unwrap());
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("collected.json.tmp-99999"), "{err}");
    assert!(
        leftover.exists(),
        "the leftover must be left in place, not guessed at and deleted"
    );
    let snapshot: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(vessa_dir.join("collected.json")).unwrap())
            .unwrap();
    assert_eq!(snapshot["schema"], "vessa-collected.v4");
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}

/// WP-07B, LOCK-004 with D-16: a render that cannot reach its output is
/// said and exits 1, never a panic — the previous code printed through
/// `print!`, which panics on a failed write (exit 101), so it fails this
/// test. stdout is a unix socket whose peer is already closed, so every
/// write fails EPIPE deterministically (a read-only file cannot be used:
/// Rust's runtime replaces an unwritable fd 1 with /dev/null at startup).
#[cfg(unix)]
#[test]
fn a_broken_stdout_is_said_and_never_a_panic() {
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    // A snapshot must exist, or the digest takes its early one-liner path
    // and never reaches the full render this test exercises.
    transcript(&given, "fresh", 1, 1_400_000, 302_000);
    let collected = vessa(&["collect"], &state, given.to_str().unwrap());
    assert!(
        collected.status.success(),
        "{}",
        String::from_utf8_lossy(&collected.stderr)
    );
    let (child_end, parent_end) = std::os::unix::net::UnixStream::pair().unwrap();
    drop(parent_end);
    let mut command = Command::new(env!("CARGO_BIN_EXE_vessa"));
    command
        .args(["digest", "--no-collect", "--input"])
        .arg(&given)
        .env("XDG_STATE_HOME", &state)
        .env_remove("HOME")
        .stdout(std::process::Stdio::from(std::os::fd::OwnedFd::from(
            child_end,
        )))
        .stderr(std::process::Stdio::piped());
    for marker in [
        "TOIMIJA_SESSION",
        "TOIMIJA_RUN",
        "CLAUDECODE",
        "CLAUDE_CODE_ENTRYPOINT",
        "CLAUDE_CODE_SESSION_ID",
        "CODEX_THREAD_ID",
        "CODEX_SESSION_ID",
        "CODEX_CI",
        "CODEX_SANDBOX",
        "CODEX_SANDBOX_NETWORK_DISABLED",
        "CODEX_MANAGED_BY_NPM",
        "PI_SESSION_ID",
        "PI_CODING_AGENT",
        "OPENCODE",
        "OPENCODE_SESSION_ID",
        "AI_AGENT",
    ] {
        command.env_remove(marker);
    }
    // spawn, not output(): output() would capture stdout and override the
    // read-only file configured here, and the write would never fail.
    let child = command.spawn().unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(1),
        "a failed render exits 1 said, never a panic: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("cursor did not move"), "{err}");
    assert!(!err.contains("panicked"), "{err}");
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}

/// First independent review, blocking: the publication warning scrubs what
/// it read from the disk — a secret-shaped leftover name and a control
/// character never reach stderr raw (D-16). The previous warning printed
/// both raw, so it fails this test.
#[test]
fn a_publication_warning_scrubbs_what_it_reads() {
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    transcript(&given, "fresh", 1, 1_400_000, 302_000);
    let vessa_dir = state.join("vessa");
    std::fs::create_dir_all(&vessa_dir).unwrap();
    // A leftover whose name carries a secret-shaped token (dot-joined, as
    // the scrub rules judge) and a raw control character.
    let secret = format!("ghp_{}", "A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6Q7r8S9t0");
    let name = format!("collected.json.tmp-x.{secret}\u{1b}[31m");
    std::fs::write(vessa_dir.join(&name), b"x").unwrap();
    let out = vessa(&["collect"], &state, given.to_str().unwrap());
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("publication temporary"), "{err}");
    assert!(!err.contains(&secret), "raw secret reached stderr: {err}");
    assert!(
        !err.contains('\u{1b}'),
        "raw control character reached stderr: {err:?}"
    );
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}
