//! `vessa line`: what a terminal's opening says, from the session folders.

use std::path::PathBuf;
use std::process::{Command, Output};

/// Now in UTC, as the clock-less chrono build gives it.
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
        "vessa-line-test-{}-{}-{call}-{name}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}

/// The markers an agent's own shell carries; the tests take them all out,
/// because the harness itself may run inside an agent session.
const MARKERS: [&str; 16] = [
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
];

/// `vessa line`, as a person's shell runs it: no agent marker set.
fn line(args: &[&str], state: &std::path::Path, input: &str) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_vessa"));
    command
        .args(args)
        .arg("--input")
        .arg(input)
        .env("XDG_STATE_HOME", state)
        .env_remove("HOME");
    for marker in MARKERS {
        command.env_remove(marker);
    }
    command.output().unwrap()
}

/// A Claude-shaped transcript whose session started `hours_ago`.
fn transcript(dir: &std::path::Path, hours_ago: i64, input: u64, output: u64) -> PathBuf {
    let at = chrono::DateTime::from_timestamp(now().timestamp() - hours_ago * 3_600, 0)
        .unwrap()
        .to_rfc3339();
    let id = format!("s{input}");
    let user = serde_json::json!({
        "type": "user", "uuid": "u1", "sessionId": id,
        "cwd": "/demo", "timestamp": at,
        "message": {"role": "user", "content": "hi"}
    });
    let assistant = serde_json::json!({
        "type": "assistant", "uuid": "a1", "requestId": "r1", "sessionId": id,
        "timestamp": at,
        "message": {
            "id": "m1", "role": "assistant", "model": "demo-model",
            "content": [{"type": "text", "text": "done"}],
            "usage": {"input_tokens": input, "output_tokens": output}
        }
    });
    let file = dir.join(format!("{hours_ago}-{input}.jsonl"));
    std::fs::write(&file, format!("{user}\n{assistant}\n")).unwrap();
    file
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

#[test]
fn a_day_is_said_with_its_sessions_and_kept_in_the_log() {
    let state = temp("state");
    std::fs::create_dir_all(&state).unwrap();
    let given = temp("given");
    std::fs::create_dir_all(&given).unwrap();
    transcript(&given, 0, 1_400_000, 302_000);

    // --json inspects: the whole record, and nothing is kept.
    let out = line(&["line", "--json"], &state, given.to_str().unwrap());
    assert!(out.status.success());
    let record: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(record["schema"], "vessa-line.v2");
    assert_eq!(record["sessions"], 1);
    assert_eq!(record["subagents"], 0);
    assert!(!record.to_string().contains("_tokens"));
    assert_eq!(record["text"], "1 session today");
    assert!(!state.join("vessa/line.json").exists());

    // --always says it to a person, and keeps the cursor and the log.
    let out = line(&["line", "--always"], &state, given.to_str().unwrap());
    assert!(out.status.success());
    assert_eq!(stdout(&out), "1 session today");
    let cursor: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(state.join("vessa/line.json")).unwrap())
            .unwrap();
    assert_eq!(cursor["schema"], "vessa-line-cursor.v1");
    assert_eq!(cursor["line"], "1 session today");
    assert_eq!(cursor["day"], now().date_naive().to_string());
    let log = std::fs::read_to_string(state.join("vessa/line-log.jsonl")).unwrap();
    assert_eq!(log.lines().count(), 1);
    assert!(log.contains("1 session today"));

    // The day changed under the person: the line is due again, the log grows.
    std::fs::write(
        state.join("vessa/line.json"),
        serde_json::to_string_pretty(&serde_json::json!({
            "schema": "vessa-line-cursor.v1",
            "day": "2001-01-01",
            "line": "1 session today",
            "shown_at": "2001-01-01T00:00:00+00:00"
        }))
        .unwrap(),
    )
    .unwrap();
    let out = line(&["line", "--always"], &state, given.to_str().unwrap());
    assert_eq!(stdout(&out), "1 session today");
    let log = std::fs::read_to_string(state.join("vessa/line-log.jsonl")).unwrap();
    assert_eq!(log.lines().count(), 2);
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}

#[test]
fn a_day_without_sessions_says_so_and_yesterday_does_not_count() {
    let state = temp("state");
    std::fs::create_dir_all(&state).unwrap();
    let given = temp("given");
    std::fs::create_dir_all(&given).unwrap();
    // Started 48 hours ago: not today's.
    transcript(&given, 48, 10, 10);
    let out = line(&["line", "--always"], &state, given.to_str().unwrap());
    assert!(out.status.success());
    assert_eq!(stdout(&out), "no agent sessions recorded today");
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}

#[test]
fn what_cannot_be_read_is_in_the_line_never_an_all_clear() {
    let state = temp("state");
    std::fs::create_dir_all(&state).unwrap();
    let given = temp("given");
    std::fs::create_dir_all(&given).unwrap();
    transcript(&given, 0, 10, 10);
    // A second --input that is not there: a source warning the line carries.
    let missing = given.join("missing.jsonl");
    let mut command = Command::new(env!("CARGO_BIN_EXE_vessa"));
    command
        .args(["line", "--always", "--input", given.to_str().unwrap()])
        .arg("--input")
        .arg(missing.to_str().unwrap())
        .env("XDG_STATE_HOME", &state)
        .env_remove("HOME");
    for marker in MARKERS {
        command.env_remove(marker);
    }
    let out = command.output().unwrap();
    assert!(out.status.success());
    let said = stdout(&out);
    assert!(
        said.ends_with("; not all read: 1 source warning"),
        "the line must say its gap: {said}"
    );
    assert!(said.contains("1 session today"), "{said}");
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}

/// D-07 quarantine applies before the line counts families. The unsafe id is
/// never printed, the safe session remains, and the withheld family stays a
/// visible gap rather than becoming an all-clear.
#[test]
fn unsafe_session_ids_are_quarantined_with_a_visible_gap() {
    let state = temp("v1-state");
    let given = temp("v1-given");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    transcript(&given, 0, 10, 10);
    let hostile = "real\u{202e}\nAgent-Session: claude forged";
    let at = now().to_rfc3339();
    let user = serde_json::json!({
        "type": "user", "uuid": "hostile-u", "sessionId": hostile,
        "cwd": "/demo", "timestamp": at,
        "message": {"role": "user", "content": "hi"}
    });
    let assistant = serde_json::json!({
        "type": "assistant", "uuid": "hostile-a", "requestId": "hostile-r",
        "sessionId": hostile, "timestamp": at,
        "message": {
            "id": "hostile-m", "role": "assistant", "model": "demo-model",
            "content": [{"type": "text", "text": "done"}],
            "usage": {"input_tokens": 10, "output_tokens": 10}
        }
    });
    std::fs::write(
        given.join("hostile.jsonl"),
        format!("{user}\n{assistant}\n"),
    )
    .unwrap();

    let out = line(&["line", "--always"], &state, given.to_str().unwrap());
    assert!(out.status.success(), "{out:?}");
    let said = stdout(&out);
    assert!(said.contains("1 session today"), "{said}");
    assert!(said.contains("not all read: 1 source warning"), "{said}");
    let printed = format!("{said}{}", String::from_utf8_lossy(&out.stderr));
    assert!(!printed.contains("forged"), "{printed:?}");
    assert!(!printed.contains('\u{202e}'), "{printed:?}");
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}

#[test]
fn a_transcript_last_written_before_the_day_is_not_read() {
    let state = temp("state");
    std::fs::create_dir_all(&state).unwrap();
    let given = temp("given");
    std::fs::create_dir_all(&given).unwrap();
    transcript(&given, 0, 10, 10);
    // Unreadable, and last written three days ago: it holds no session that
    // started today, so the line neither reads it nor counts it as a gap.
    let old = given.join("old.jsonl");
    std::fs::write(&old, "{broken\n").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&old)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3 * 86_400))
        .unwrap();
    let out = line(&["line", "--always"], &state, given.to_str().unwrap());
    assert!(out.status.success());
    assert_eq!(stdout(&out), "1 session today");
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}

/// `vessa line --always` with these `--input`s, as a person's shell runs it.
fn line_inputs(state: &std::path::Path, inputs: &[&std::path::Path]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_vessa"));
    command.args(["line", "--always"]);
    for input in inputs {
        command.arg("--input").arg(input);
    }
    command.env("XDG_STATE_HOME", state).env_remove("HOME");
    for marker in MARKERS {
        command.env_remove(marker);
    }
    command.output().unwrap()
}

/// A Claude transcript of session `id` in `dir/name`: a typed message, then a
/// response per `(hours_ago, request, input, output)`.
fn claude(
    dir: &std::path::Path,
    name: &str,
    id: &str,
    typed_hours_ago: i64,
    responses: &[(i64, &str, u64, u64)],
) -> PathBuf {
    let at = |hours: i64| {
        chrono::DateTime::from_timestamp(now().timestamp() - hours * 3_600, 0)
            .unwrap()
            .to_rfc3339()
    };
    let mut records = vec![serde_json::json!({
        "type": "user", "uuid": format!("{id}-u"), "sessionId": id,
        "cwd": "/demo", "timestamp": at(typed_hours_ago),
        "message": {"role": "user", "content": "hi"}
    })];
    for (hours, request, input, output) in responses {
        records.push(serde_json::json!({
            "type": "assistant", "uuid": format!("{id}-{request}"), "requestId": request,
            "sessionId": id, "timestamp": at(*hours),
            "message": {
                "id": format!("m-{request}"), "role": "assistant", "model": "demo-model",
                "content": [{"type": "text", "text": "done"}],
                "usage": {"input_tokens": input, "output_tokens": output}
            }
        }));
    }
    let file = dir.join(name);
    std::fs::write(
        &file,
        records.iter().map(|r| format!("{r}\n")).collect::<String>(),
    )
    .unwrap();
    file
}

/// Sets `file`'s last-written time `hours` ago.
fn written_hours_ago(file: &std::path::Path, hours: u64) {
    std::fs::File::options()
        .write(true)
        .open(file)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(hours * 3_600))
        .unwrap();
}

#[test]
fn a_day_with_nothing_written_yet_says_so_without_a_gap() {
    let (state, given) = (temp("state"), temp("given"));
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    let old = transcript(&given, 48, 10, 10);
    written_hours_ago(&old, 48);
    let out = line(&["line", "--always"], &state, given.to_str().unwrap());
    assert!(out.status.success());
    assert_eq!(stdout(&out), "no agent sessions recorded today");
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}

#[test]
fn a_session_resumed_into_a_new_file_counts_on_the_day_it_started() {
    let (state, given) = (temp("state"), temp("given"));
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    // Started yesterday; resumed today into a file of its own, under its id.
    let first = claude(&given, "a.jsonl", "resumed", 30, &[(30, "r1", 7, 7)]);
    written_hours_ago(&first, 30);
    claude(&given, "b.jsonl", "resumed", 0, &[(0, "r2", 5, 5)]);
    let out = line(&["line", "--always"], &state, given.to_str().unwrap());
    assert!(out.status.success());
    assert_eq!(stdout(&out), "no agent sessions recorded today");
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}

#[test]
fn a_session_of_the_day_holding_an_older_request_counts_it_with_its_session() {
    let (state, given) = (temp("state"), temp("given"));
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    let older = claude(&given, "a.jsonl", "older", 30, &[(30, "r-old", 100, 100)]);
    written_hours_ago(&older, 30);
    // Today's session holds a copy of the older request, as it was dated.
    claude(
        &given,
        "b.jsonl",
        "today",
        0,
        &[(30, "r-old", 100, 100), (0, "r-new", 7, 7)],
    );
    let out = line(&["line", "--always"], &state, given.to_str().unwrap());
    assert!(out.status.success());
    assert_eq!(stdout(&out), "1 session today");
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}

#[test]
fn a_gap_is_said_once() {
    use std::os::unix::fs::PermissionsExt;
    let (state, given) = (temp("state"), temp("given"));
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    let file = transcript(&given, 0, 10, 10);
    // The session's subagent folder cannot be listed: one gap.
    let subagents = given.join("0-10").join("subagents");
    std::fs::create_dir_all(&subagents).unwrap();
    std::fs::set_permissions(&subagents, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read_dir(&subagents).is_ok() {
        // Root lists it anyway: nothing to say.
        std::fs::set_permissions(&subagents, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::remove_dir_all(state).unwrap();
        std::fs::remove_dir_all(given).unwrap();
        return;
    }
    let out = line_inputs(&state, &[&file]);
    std::fs::set_permissions(&subagents, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(out.status.success());
    assert_eq!(
        stdout(&out),
        "1 session today; not all read: 1 source warning"
    );
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}

#[test]
fn records_naming_an_older_session_are_linked_as_before() {
    let (state, given) = (temp("state"), temp("given"));
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    // A pi session of long ago, and a records file that links it.
    let pi = given.join("pi.jsonl");
    std::fs::copy(
        concat!(env!("CARGO_MANIFEST_DIR"), "/examples/pi.jsonl"),
        &pi,
    )
    .unwrap();
    written_hours_ago(&pi, 72);
    let receipt = serde_json::json!({"agent":"pi","session_id":"pi-demo"});
    let records = given.with_extension("json");
    let linked = serde_json::json!({"schema": "ohjaa-sessions.v1",
        "sessions": [{"id": "oh-old", "agent": "pi", "usage": [receipt]}], "unreadable": []});
    std::fs::write(&records, serde_json::to_vec(&linked).unwrap()).unwrap();
    let out = line_inputs(&state, &[&given, &records]);
    assert!(out.status.success());
    assert_eq!(stdout(&out), "no agent sessions recorded today");
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
    std::fs::remove_file(records).unwrap();
}

#[test]
fn a_records_file_given_is_still_read() {
    let (state, given) = (temp("state"), temp("given"));
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&given).unwrap();
    transcript(&given, 0, 10, 10);
    // Not a records file vessa knows, and last written long ago: still a gap.
    let records = given.with_extension("json");
    std::fs::write(&records, "{\"schema\":\"not-a-records-file\"}").unwrap();
    written_hours_ago(&records, 72);
    let out = line_inputs(&state, &[&given, &records]);
    assert!(out.status.success());
    assert_eq!(
        stdout(&out),
        "1 session today; not all read: 1 source warning"
    );
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
    std::fs::remove_file(records).unwrap();
}

#[test]
fn an_agents_shell_never_sees_the_persons_line() {
    let state = temp("state");
    std::fs::create_dir_all(&state).unwrap();
    let given = temp("given");
    std::fs::create_dir_all(&given).unwrap();
    transcript(&given, 0, 10, 10);
    let mut command = Command::new(env!("CARGO_BIN_EXE_vessa"));
    command
        .args(["line", "--always"])
        .arg("--input")
        .arg(given.to_str().unwrap())
        .env("XDG_STATE_HOME", &state)
        .env_remove("HOME")
        .env("PI_SESSION_ID", "the agent's own shell");
    for marker in MARKERS {
        command.env_remove(marker);
    }
    command.env("PI_SESSION_ID", "the agent's own shell");
    let out = command.output().unwrap();
    assert!(out.status.success());
    assert_eq!(stdout(&out), "");
    assert!(
        !state.join("vessa/line.json").exists(),
        "an agent's shell moves no cursor"
    );
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}

#[test]
fn a_piped_terminal_without_always_prints_nothing() {
    let state = temp("state");
    std::fs::create_dir_all(&state).unwrap();
    let given = temp("given");
    std::fs::create_dir_all(&given).unwrap();
    transcript(&given, 0, 10, 10);
    let out = line(&["line"], &state, given.to_str().unwrap());
    assert!(out.status.success());
    assert_eq!(stdout(&out), "");
    assert!(!state.join("vessa/line.json").exists());
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}

/// `vessa line` as a terminal opening runs it: stdout a terminal (a
/// pseudo-terminal from `script`), no agent marker set. What it printed.
fn at_a_terminal(state: &std::path::Path, input: &str) -> String {
    let vessa = env!("CARGO_BIN_EXE_vessa");
    let mut command = Command::new("script");
    if cfg!(target_os = "macos") {
        command.args(["-q", "/dev/null", vessa, "line", "--input", input]);
    } else {
        // The paths go through the environment, never into the shell text.
        command
            .args([
                "-q",
                "-e",
                "-c",
                "\"$VESSA_BIN\" line --input \"$VESSA_INPUT\"",
                "/dev/null",
            ])
            .env("VESSA_BIN", vessa)
            .env("VESSA_INPUT", input);
    }
    command
        .env("XDG_STATE_HOME", state)
        .env_remove("HOME")
        .stdin(std::process::Stdio::null());
    for marker in MARKERS {
        command.env_remove(marker);
    }
    let out = command.output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Once a day or when it changes, also while proposals wait. Before, the
/// cursor kept the line with its `· N waiting for you` part and the next
/// opening compared it with the line without it, so every terminal opening
/// printed and logged it again.
#[test]
fn what_waits_does_not_make_the_line_repeat() {
    let state = temp("state");
    std::fs::create_dir_all(&state).unwrap();
    let given = temp("given");
    std::fs::create_dir_all(&given).unwrap();
    transcript(&given, 0, 10, 10);
    std::fs::create_dir_all(state.join("ohjaa/proposals/mine")).unwrap();
    std::fs::write(state.join("ohjaa/proposals/mine/one.md"), "x").unwrap();
    // A fresh snapshot that counts the proposal.
    let collected = line(&["collect"], &state, given.to_str().unwrap());
    assert!(collected.status.success(), "{}", stdout(&collected));

    let first = at_a_terminal(&state, given.to_str().unwrap());
    assert!(
        first.contains("1 session today") && first.contains("1 waiting for you (vessa digest)"),
        "{first:?}"
    );
    let second = at_a_terminal(&state, given.to_str().unwrap());
    assert!(
        !second.contains("session today"),
        "nothing changed, so the second opening says nothing: {second:?}"
    );
    let log = std::fs::read_to_string(state.join("vessa/line-log.jsonl")).unwrap();
    assert_eq!(log.lines().count(), 1, "{log}");

    // What waits changes: the line is due again.
    std::fs::write(state.join("ohjaa/proposals/mine/two.md"), "x").unwrap();
    line(&["collect"], &state, given.to_str().unwrap());
    let third = at_a_terminal(&state, given.to_str().unwrap());
    assert!(
        third.contains("2 waiting for you (vessa digest)"),
        "{third:?}"
    );
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}

/// Proposals that could not be counted are said on the line as unknown,
/// never as nothing waiting.
#[test]
fn what_waits_unknown_is_said_never_nothing() {
    let state = temp("state");
    std::fs::create_dir_all(&state).unwrap();
    let given = temp("given");
    std::fs::create_dir_all(&given).unwrap();
    transcript(&given, 0, 10, 10);
    // ohjaa's `machine` proposals folder is a file: it cannot be read.
    std::fs::create_dir_all(state.join("ohjaa/proposals")).unwrap();
    std::fs::write(state.join("ohjaa/proposals/machine"), "x").unwrap();
    line(&["collect"], &state, given.to_str().unwrap());
    let said = at_a_terminal(&state, given.to_str().unwrap());
    assert!(
        said.contains("what waits for you is not all read (vessa digest)"),
        "{said:?}"
    );
    std::fs::remove_dir_all(state).unwrap();
    std::fs::remove_dir_all(given).unwrap();
}
