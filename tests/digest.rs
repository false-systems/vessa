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
    assert_eq!(snapshot["schema"], "vessa-collected.v1");
    assert_eq!(snapshot["sessions"].as_array().unwrap().len(), 2);
    assert_eq!(snapshot["unplaced"], 0);

    // A first digest: the last day only, so the older session waits.
    let out = vessa(&["digest", "--no-collect"], &state, given.to_str().unwrap());
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let said = stdout(&out);
    assert!(
        said.contains("fresh  1.4M in · unknown cache read · unknown cache write · 302k out"),
        "{said}"
    );
    assert!(!said.contains("older"), "{said}");
    assert!(
        said.contains("by agent: claude: 1 session · 1.4M in · unknown cache read · unknown cache write · 302k out"),
        "{said}"
    );
    // A piped stdout is not a person at a terminal: no cursor moves.
    assert!(!state.join("vessa/digest.json").exists());

    // Asked with --since, the whole week answers, and nothing moves.
    let out = vessa(
        &["digest", "--no-collect", "--since", "7d"],
        &state,
        given.to_str().unwrap(),
    );
    let said = stdout(&out);
    assert!(
        said.contains("older  900 in · unknown cache read · unknown cache write · 100 out"),
        "{said}"
    );
    assert!(!state.join("vessa/digest.json").exists());
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}

/// Every token category a session recorded is shown, measured: cache
/// reads and writes beside input and output. Before, a session that read
/// hundreds of millions of tokens from cache showed only its uncached input
/// and its output. A category no record holds is unknown, never zero.
#[test]
fn the_digest_shows_cache_reads_and_writes() {
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    for (id, read, write) in [
        ("one", 834_000_000u64, 1_000_000u64),
        ("two", 800_000, 200_000),
    ] {
        transcript_usage(
            &given,
            id,
            0,
            serde_json::json!({
                "input_tokens": 3_000, "output_tokens": 1_400_000,
                "cache_read_input_tokens": read, "cache_creation_input_tokens": write
            }),
        );
    }
    let out = vessa(&["collect"], &state, given.to_str().unwrap());
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    let out = vessa(
        &["digest", "--no-collect", "--since", "24h"],
        &state,
        given.to_str().unwrap(),
    );
    let said = stdout(&out);
    assert!(
        said.contains("one  3.0k in · 834M cache read · 1.0M cache write · 1.4M out"),
        "{said}"
    );
    assert!(
        said.contains(
            "by agent: claude: 2 sessions · 6.0k in · 835M cache read · 1.2M cache write · 2.8M out"
        ),
        "{said}"
    );
    let out = vessa(
        &["digest", "--no-collect", "--since", "24h", "--json"],
        &state,
        given.to_str().unwrap(),
    );
    let record: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(record["by_agent"][0]["cache_read_tokens"], 834_800_000);
    assert_eq!(record["by_agent"][0]["cache_write_tokens"], 1_200_000);
    let one = record["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|session| session["id"] == "one")
        .unwrap();
    assert_eq!(one["cache_read_tokens"], 834_000_000);
    assert_eq!(one["cache_write_tokens"], 1_000_000);

    // A session that recorded no cache counts: unknown, and so is the sum.
    transcript(&given, "plain", 0, 10, 10);
    vessa(&["collect"], &state, given.to_str().unwrap());
    let out = vessa(
        &["digest", "--no-collect", "--since", "24h"],
        &state,
        given.to_str().unwrap(),
    );
    let said = stdout(&out);
    assert!(
        said.contains("plain  10 in · unknown cache read · unknown cache write · 10 out"),
        "{said}"
    );
    assert!(
        said.contains("claude: 3 sessions · 6.0k in · unknown cache read · unknown cache write"),
        "{said}"
    );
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
    assert_eq!(record["schema"], "vessa-digest.v1");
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
            "schema": "vessa-collected.v1",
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
    assert!(
        said.contains("fresh  1.4M in · unknown cache read · unknown cache write · 302k out"),
        "{said}"
    );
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

/// A digest that shows an old snapshot while a collect goes on says so in
/// its JSON too, with the snapshot's age: before, only the text said it,
/// and a program reading `--json` took an hour-old snapshot as current.
#[test]
fn the_json_says_a_collect_is_still_running_and_how_old_the_snapshot_is() {
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(state.join("vessa")).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    transcript(&given, "fresh", 0, 10, 10);
    let an_hour_ago = chrono::DateTime::from_timestamp(now().timestamp() - 3_600, 0)
        .unwrap()
        .to_rfc3339();
    std::fs::write(
        state.join("vessa/collected.json"),
        serde_json::to_string(&serde_json::json!({
            "schema": "vessa-collected.v1", "at": an_hour_ago,
            "sessions": [], "unplaced": 0, "warnings": [], "waiting": 0
        }))
        .unwrap(),
    )
    .unwrap();
    // Another collect holds the lock: the digest's own cannot finish, so
    // the digest stops waiting and shows the hour-old snapshot.
    std::fs::write(state.join("vessa/collect.lock"), b"").unwrap();
    let out = vessa(&["digest", "--json"], &state, given.to_str().unwrap());
    let record: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(record["collected_at"], an_hour_ago.as_str());
    assert_eq!(record["collect_pending"], true, "{record}");
    let age = record["snapshot_age_seconds"].as_i64().unwrap();
    assert!((3_600..3_700).contains(&age), "{age}");
    // As it is, asked with --no-collect: nothing pending, and its age.
    std::fs::remove_file(state.join("vessa/collect.lock")).unwrap();
    let out = vessa(
        &["digest", "--no-collect", "--json"],
        &state,
        given.to_str().unwrap(),
    );
    let record: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(record["collect_pending"], false, "{record}");
    assert!(record["snapshot_age_seconds"].as_i64().unwrap() >= 3_600);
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

#[test]
fn one_collect_at_a_time_and_a_dead_lock_is_taken_over() {
    let state = temp("state");
    let given = temp("given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    transcript(&given, "fresh", 0, 10, 10);
    std::fs::create_dir_all(state.join("vessa")).unwrap();
    // A lock held now: said, and no snapshot is written over it.
    std::fs::write(state.join("vessa/collect.lock"), b"").unwrap();
    let out = vessa(&["collect"], &state, given.to_str().unwrap());
    assert_eq!(out.status.code(), Some(0));
    assert!(
        stdout(&out).is_empty()
            && String::from_utf8_lossy(&out.stderr).contains("a collect is running already"),
        "{} / {}",
        stdout(&out),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!state.join("vessa/collected.json").exists());
    // A lock whose holder died hours ago is taken over: the collect runs.
    let stale = state.join("vessa/collect.lock");
    let old = chrono::DateTime::from_timestamp(now().timestamp() - 3_600, 0).unwrap();
    std::fs::write(&stale, b"").unwrap();
    let stamp = old.format("%Y%m%d%H%M.%S").to_string();
    std::process::Command::new("touch")
        .arg("-t")
        .arg(&stamp)
        .arg(&stale)
        .status()
        .unwrap();
    let out = vessa(&["collect"], &state, given.to_str().unwrap());
    assert_eq!(out.status.code(), Some(0));
    assert!(state.join("vessa/collected.json").exists());
    // And the lock is gone: the collect released it.
    assert!(!stale.exists());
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
    std::process::Command::new("git")
        .args(["init", "--quiet"])
        .current_dir(&repo)
        .output()
        .unwrap();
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
    // The sykli of the test: one fixed answer, whatever it is asked.
    let fake = temp("bin");
    std::fs::create_dir_all(&fake).unwrap();
    let answer = serde_json::json!({
        "schema": "sykli-branch-status.v1",
        "base": {"branch": "main", "commit": "0000000000000000000000000000000000000000"},
        "branches": [{
            "branch": "main", "current": true,
            "proof": "proven", "review": "-",
            "ahead": 0, "behind": 0
        }],
        "warnings": []
    });
    std::fs::write(
        fake.join("sykli"),
        format!("#!/bin/sh\necho '{}'\n", answer),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(fake.join("sykli"), std::fs::Permissions::from_mode(0o755)).unwrap();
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
            "{}  main proven",
            repo.file_name().unwrap().to_string_lossy()
        )),
        "the digest must name the repository and its proof: {said}"
    );
    assert!(
        said.contains("waiting for you: 3 proposals in ohjaa"),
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
        said.contains("waiting for you: 4 proposals in ohjaa"),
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
    assert!(record["waiting"].is_null(), "{record}");
    assert!(record["waiting_unread"].is_string(), "{record}");
    let out = vessa(
        &["digest", "--no-collect", "--since", "24h"],
        &state,
        given.to_str().unwrap(),
    );
    let said = stdout(&out);
    assert!(said.contains("waiting for you: unknown ("), "{said}");
    assert!(said.contains("not all read: proposals unknown"), "{said}");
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
        std::process::Command::new("git")
            .args(["init", "--quiet"])
            .current_dir(&repo)
            .output()
            .unwrap();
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
    std::process::Command::new("git")
        .args(["init", "--quiet"])
        .current_dir(&repo)
        .output()
        .unwrap();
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
}

/// A folder of programs for one test: git, a sykli that says main is
/// proven, and, when `gh` is given, a gh that keeps its arguments in
/// `gh-args` and answers with `gh`. Nothing else is on PATH.
#[cfg(unix)]
fn programs(gh: Option<&serde_json::Value>) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let bin = temp("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::os::unix::fs::symlink("/usr/bin/git", bin.join("git")).unwrap();
    let proven = serde_json::json!({
        "schema": "sykli-branch-status.v1",
        "base": {"branch": "main", "commit": "0000000000000000000000000000000000000000"},
        "branches": [{"branch": "main", "current": true, "proof": "proven",
                      "review": "-", "ahead": 0, "behind": 0}],
        "warnings": []
    });
    // Answers live in files beside the scripts, which find them from
    // their own path: no path or answer is put into shell text.
    std::fs::write(bin.join("sykli-answer"), proven.to_string()).unwrap();
    let mut scripts = vec![(
        "sykli",
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"${0%/*}/sykli-args\"\nread -r answer < \"${0%/*}/sykli-answer\"\nprintf '%s\\n' \"$answer\"\n"
            .to_owned(),
    )];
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

/// A session with usage, in a fresh git repository whose origin is on
/// GitHub under `owner`. The repository's folder.
fn session_in_a_github_repo(given: &std::path::Path, owner: &str) -> PathBuf {
    let repo = temp("repo-gh");
    std::fs::create_dir_all(&repo).unwrap();
    for args in [
        &["init", "--quiet"][..],
        &[
            "remote",
            "add",
            "origin",
            &format!("https://github.com/{owner}/demo.git"),
        ],
    ] {
        Command::new("git")
            .args(args)
            .current_dir(&repo)
            .output()
            .unwrap();
    }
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
    git_in(&main, &["init", "--quiet"]);
    git_in(
        &main,
        &[
            "-c",
            "user.name=Demo",
            "-c",
            "user.email=demo@example.org",
            "commit",
            "--quiet",
            "--allow-empty",
            "-m",
            "first",
        ],
    );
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
