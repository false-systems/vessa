mod support;

use serde_json::Value;
use std::path::PathBuf;
use std::process::{Command, Output};

fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_vessa"))
        .args(args)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap()
}
fn temp(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "vessa-test-{}-{}-{name}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}
fn value(output: Output) -> Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn sessions_export_activity_without_accounting_or_messages() {
    for name in ["claude", "pi", "codex"] {
        let v = value(cli(&[
            "sessions",
            "--input",
            &format!("examples/{name}.jsonl"),
            "--json",
        ]));
        assert_eq!(v["schema"], "vessa-sessions.v1");
        assert!(!v["sessions"].as_array().unwrap().is_empty());
        for key in [
            "usage",
            "entries",
            "input_tokens",
            "output_tokens",
            "messages",
            "work",
        ] {
            assert!(v["sessions"][0].get(key).is_none(), "{key}");
        }
    }
}

#[test]
fn vibe_sessions_are_read_from_their_session_directories() {
    let v = value(cli(&["sessions", "--input", "examples/vibe", "--json"]));
    assert_eq!(v["schema"], "vessa-sessions.v1");
    let sessions = v["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 1, "{v}");
    let s = &sessions[0];
    assert_eq!(s["agent"], "vibe");
    assert_eq!(s["id"], "vibe-demo");
    assert_eq!(s["parent"], Value::Null);
    assert_eq!(s["started_at"], "2026-09-30T09:00:00.000000+00:00");
    assert_eq!(s["cwd"], "/demo/widget");
    assert!(s["limitations"].as_array().unwrap().is_empty(), "{s}");
    assert!(v["warnings"].as_array().unwrap().is_empty(), "{v}");
    // No accounting: a Vibe session's token usage is not imported.
    for key in ["usage", "input_tokens", "output_tokens", "token_usage"] {
        assert!(s.get(key).is_none(), "{key}");
    }
    // The same session under the agent's own selector.
    let v = value(cli(&[
        "sessions",
        "--agent",
        "vibe",
        "--input",
        "examples/vibe",
        "--json",
    ]));
    assert_eq!(v["sessions"].as_array().unwrap().len(), 1, "{v}");
    assert_eq!(v["sessions"][0]["agent"], "vibe");
}

#[test]
fn vibe_messages_come_from_chunks_and_the_journal() {
    let v = value(cli(&["messages", "--input", "examples/vibe", "--json"]));
    let messages = v["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2, "{v}");
    // The sealed chunk's message first, then the journal's steered one.
    assert_eq!(messages[0]["agent"], "vibe");
    assert_eq!(messages[0]["session"], "vibe-demo");
    assert_eq!(messages[0]["kind"], "message");
    assert_eq!(messages[0]["id"], "rs-demo-1");
    assert_eq!(messages[0]["at"], "2026-09-30T09:05:00+00:00");
    assert_eq!(messages[0]["cwd"], "/demo/widget");
    assert_eq!(messages[0]["text"], "Fix the widget.");
    assert!(messages[0]["reply"].is_null(), "{}", messages[0]);
    // A message steered mid-turn is a queued message, with the agent's
    // reply attached.
    assert_eq!(messages[1]["kind"], "queued");
    assert_eq!(messages[1]["id"], "rs-demo-2");
    assert_eq!(messages[1]["text"], "Also on Linux.");
    assert_eq!(messages[1]["reply"]["text"], "Done.");
    assert_eq!(messages[1]["reply"]["failed"], false);
    assert_eq!(v["coverage"]["human"], 2);
    assert_eq!(v["coverage"]["user_turns"], 2);
    assert_eq!(v["sessions"][0]["messages"], 2);
    assert!(v["warnings"].as_array().unwrap().is_empty(), "{v}");
}

#[test]
fn vibe_messages_with_unreadable_metadata_are_partial_not_complete() {
    // A session directory whose meta.json is not JSON: the header read says
    // so, and the limitation stays with the session's turns, so messages
    // reports partial coverage rather than a complete count.
    let dir = temp("vibe-broken-meta");
    let session = dir.join("vibe-broken");
    std::fs::create_dir_all(session.join("journal")).unwrap();
    std::fs::write(
        session.join("CURRENT"),
        r#"{"session_id":"vibe-broken","store_format":"mistral.vibe.unified-session-store/v1"}"#,
    )
    .unwrap();
    std::fs::write(session.join("meta.json"), "{broken").unwrap();
    std::fs::write(
        session.join("journal/0000000000000001.jsonl"),
        "{\"type\":\"projection_delta\",\"payload\":{\"delta\":[{\"op\":\"append_entry\",\"entry\":{\"type\":\"message\",\"id\":\"rs-1\",\"role\":\"user\",\"source\":\"turn_start\",\"content\":[{\"type\":\"text\",\"text\":\"Fix it.\"}],\"createdAt\":1790759100000}}]}}\n",
    )
    .unwrap();
    let out = cli(&["messages", "--input", session.to_str().unwrap(), "--json"]);
    assert_eq!(
        out.status.code(),
        Some(4),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["coverage"]["human"], 1, "{v}");
    assert!(
        !v["coverage"]["limitations"].as_array().unwrap().is_empty(),
        "{v}"
    );
    assert!(
        v["coverage"]["limitations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|limitation| limitation
                .as_str()
                .is_some_and(|text| text.contains("not JSON"))),
        "{v}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
#[test]
fn unknown_pi_versions_are_partial() {
    for version in [serde_json::json!(4), Value::Null] {
        let path = temp("pi-version.jsonl");
        let mut header = serde_json::json!({"type":"session","id":"p","cwd":"/demo"});
        if !version.is_null() {
            header["version"] = version;
        }
        std::fs::write(&path, header.to_string()).unwrap();
        let out = cli(&["sessions", "--input", path.to_str().unwrap(), "--json"]);
        assert_eq!(out.status.code(), Some(4));
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(report["sessions"][0]["limitations"]
            .to_string()
            .contains("unsupported pi session version"));
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
fn invalid_utf8_records_preserve_valid_transcript_evidence() {
    let path = temp("invalid-utf8.jsonl");
    let mut bytes = b"\xff\n".to_vec();
    bytes.extend_from_slice(include_bytes!("../examples/pi.jsonl"));
    bytes.extend_from_slice(b"\n{\"broken\":\"\xff\"}\n");
    std::fs::write(&path, bytes).unwrap();
    let output = cli(&["sessions", "--input", path.to_str().unwrap(), "--json"]);
    assert_eq!(output.status.code(), Some(4));
    let v: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(v["sessions"].as_array().unwrap().len(), 1);
    assert_eq!(v["sessions"][0]["limitations"].as_array().unwrap().len(), 2);
    let headers = value(cli(&[
        "sessions",
        "--headers",
        "--input",
        path.to_str().unwrap(),
        "--json",
    ]));
    assert_eq!(headers["sessions"].as_array().unwrap().len(), 1);
    let messages = cli(&["messages", "--input", path.to_str().unwrap(), "--json"]);
    assert_eq!(messages.status.code(), Some(4));
    let messages: Value = serde_json::from_slice(&messages.stdout).unwrap();
    assert_eq!(messages["messages"].as_array().unwrap().len(), 1);
    assert_eq!(messages["messages"][0]["line"], 4);
    assert_eq!(
        messages["coverage"]["limitations"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    std::fs::remove_file(path).unwrap();
}

#[test]
fn malformed_data_is_partial_not_empty_success() {
    let path = temp("broken.jsonl");
    std::fs::write(
        &path,
        format!("{}\n{{broken\n", include_str!("../examples/pi.jsonl")),
    )
    .unwrap();
    let output = cli(&["sessions", "--input", path.to_str().unwrap(), "--json"]);
    assert_eq!(output.status.code(), Some(4));
    let v: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(v["sessions"][0]["limitations"][0]
        .as_str()
        .unwrap()
        .contains("malformed"));
    std::fs::remove_file(path).unwrap();
}

#[test]
fn version_says_which_vessa_this_is() {
    for flag in ["--version", "-V"] {
        let out = cli(&[flag]);
        assert_eq!(out.status.code(), Some(0));
        assert_eq!(
            String::from_utf8(out.stdout).unwrap(),
            format!("vessa {}\n", env!("CARGO_PKG_VERSION"))
        );
    }
}

#[test]
fn text_for_a_terminal_carries_no_bidi_or_control_characters() {
    // Bidirectional controls reorder what a terminal shows (U+202E, U+2066
    // and their kin) without being control characters to `char`.
    let bidi = ['\u{202A}', '\u{202E}', '\u{2066}', '\u{2069}', '\u{200F}'];
    // A message and the place it was said, in the plain form.
    let mut row = claude_user("b1", 0, "Fix the \u{202E}parser\u{202C} now.".into());
    row["cwd"] = "/demo/\u{2066}widget\u{1b}[2J".into();
    let path = transcript("bidi.jsonl", &[row]);
    let out = cli(&["messages", "--input", path.to_str().unwrap()]);
    let text = String::from_utf8(out.stdout).unwrap();
    // The characters are visibly escaped, not silently stripped or joined.
    assert!(
        text.contains(" · /demo/\\u{2066}widget\\u{1b}[2J · "),
        "{text:?}"
    );
    assert!(
        text.contains("\n  Fix the \\u{202e}parser\\u{202c} now.\n"),
        "{text:?}"
    );
    for c in bidi.iter().chain(&['\u{202C}', '\u{1b}']) {
        assert!(!text.contains(*c), "{c:?} in {text:?}");
    }
    std::fs::remove_file(path).unwrap();
    // The session list, and the limitations every command prints on stderr,
    // which can name models: two snapshots of one request that disagree.
    let snapshot = |model: &str, input: u64| serde_json::json!({"type":"assistant","uuid":format!("s{input}"),"requestId":"req_011Cbidi","sessionId":"claude-bidi","cwd":"/demo/\u{202E}widget\u{1b}[2J","timestamp":"2026-09-30T09:01:00Z","message":{"id":"msg_011Cbidi","role":"assistant","model":model,"content":[{"type":"text","text":"Done."}],"usage":{"input_tokens":input,"output_tokens":1,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}});
    let path = transcript(
        "bidi-limitation.jsonl",
        &[
            snapshot("demo\u{2066}-a", 1),
            snapshot("demo\u{1b}[31m-b", 2),
        ],
    );
    std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .map(|mut f| {
            use std::io::Write;
            writeln!(f, "\n{{").unwrap();
        })
        .unwrap();
    for command in ["sessions"] {
        let out = cli(&[command, "--input", path.to_str().unwrap()]);
        assert_eq!(out.status.code(), Some(4), "{command}");
        let stdout = String::from_utf8(out.stdout).unwrap();
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert!(stderr.contains("malformed JSON"), "{stderr}");
        for c in bidi.iter().chain(&['\u{1b}']) {
            assert!(!stdout.contains(*c), "{command}: {c:?} in {stdout:?}");
            assert!(!stderr.contains(*c), "{command}: {c:?} in {stderr:?}");
        }
    }
    std::fs::remove_file(path).unwrap();
}

/// Main text output visibly escapes metadata without dropping legitimate
/// multiline/tab/Unicode data. Message bodies keep their context-appropriate
/// line structure, and both JSON contracts round-trip the exact evidence.
#[test]
fn legitimate_multiline_tab_and_unicode_cwd_and_message_text_are_not_lossy() {
    let cwd = "/work/legit\nmultiline\tcwd-δ🙂";
    let words = "first line\nsecond\tδ🙂";
    let mut row = claude_user("fidelity", 0, words.into());
    row["cwd"] = cwd.into();
    let path = transcript("legitimate-fidelity.jsonl", &[row]);
    let input = path.to_str().unwrap();

    for command in ["sessions", "messages"] {
        let out = cli(&[command, "--input", input]);
        assert!(
            out.status.success(),
            "{command}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert!(
            stdout.contains("/work/legit\\nmultiline\\tcwd-δ🙂"),
            "{command}: {stdout:?}"
        );
        assert!(!stdout.contains('\t'), "{command}: {stdout:?}");
        if command == "messages" {
            assert!(
                stdout.contains("  first line\n  second\\tδ🙂\n"),
                "{stdout:?}"
            );
        }
    }

    let out = cli(&["sessions", "--json", "--input", input]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let listed: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(listed["sessions"][0]["cwd"], cwd);
    let (listed, code) = messages(&["--input", input]);
    assert_eq!(code, Some(0), "{listed}");
    assert_eq!(listed["messages"][0]["cwd"], cwd);
    assert_eq!(texts(&listed), [words]);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn native_directory_metadata_is_not_misread_as_an_export() {
    let dir = temp("native-dir");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(
        dir.join("session.jsonl"),
        include_str!("../examples/pi.jsonl"),
    )
    .unwrap();
    std::fs::write(dir.join("session.meta.json"), "{\"agentType\":\"worker\"}").unwrap();
    let v = value(cli(&[
        "sessions",
        "--input",
        dir.to_str().unwrap(),
        "--json",
    ]));
    assert!(v["warnings"].as_array().unwrap().is_empty());

    assert_eq!(
        cli(&[
            "sessions",
            "--input",
            dir.join("session.meta.json").to_str().unwrap()
        ])
        .status
        .code(),
        Some(4)
    );
    std::fs::remove_dir_all(dir).unwrap();
}
fn write_lines(path: &PathBuf, rows: &[Value]) {
    std::fs::write(
        path,
        rows.iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n"),
    )
    .unwrap();
}

#[test]
fn an_agent_that_is_not_installed_is_no_gap() {
    // Only Claude Code is installed: no `~/.codex`, no `~/.pi`.
    let home = temp("claude-only-home");
    std::fs::create_dir_all(home.join(".claude/projects/demo")).unwrap();
    std::fs::copy(
        "examples/claude.jsonl",
        home.join(".claude/projects/demo/claude-demo.jsonl"),
    )
    .unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_vessa"))
            .args(args)
            .env("HOME", &home)
            .env_remove("XDG_DATA_HOME")
            .output()
            .unwrap()
    };
    for args in [
        &["sessions", "--json"][..],
        &["sessions", "--headers", "--json"],
        &["messages", "--json"],
    ] {
        let out = run(args);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(0), "{args:?}: {stderr}");
        assert!(stderr.is_empty(), "{args:?}: {stderr}");
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(v["warnings"].as_array().unwrap().is_empty(), "{args:?}");
    }
    // A path asked for by name that is not there is a gap.
    let missing = home.join(".pi/agent/sessions");
    let out = run(&["sessions", "--json", "--input", missing.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(4));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(v["warnings"][0]
        .as_str()
        .unwrap()
        .starts_with(missing.to_str().unwrap()));
    // So is an agent asked for by name that is not installed: what was asked
    // for cannot be read.
    for args in [
        &["sessions", "--json", "--agent", "codex"][..],
        &["sessions", "--headers", "--json", "--agent", "codex"],
        &["messages", "--json", "--agent", "codex"],
    ] {
        let out = run(args);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(4), "{args:?}: {stderr}");
        assert!(
            stderr.contains("vessa: codex: not installed"),
            "{args:?}: {stderr}"
        );
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(v["warnings"].as_array().unwrap().len(), 1, "{args:?}");
    }
    let out = run(&["sessions", "--json", "--agent", "claude"]);
    assert_eq!(out.status.code(), Some(0));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_repository_profile_is_found_from_a_subdirectory() {
    let root = temp("repo-profile");
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(root.join(".toimija/harnesses")).unwrap();
    std::fs::write(
        root.join(".toimija/harnesses/custom.yaml"),
        "schema: harness.v1\nname: custom\ntrace:\n  formats:\n    - claude-jsonl\n  paths:\n    - custom-sessions\n",
    )
    .unwrap();
    let home = temp("repo-profile-home");
    std::fs::create_dir_all(&home).unwrap();
    let run = |dir: &std::path::Path| {
        Command::new(env!("CARGO_BIN_EXE_vessa"))
            .current_dir(dir)
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .args(["sessions", "--agent", "custom", "--json"])
            .output()
            .unwrap()
    };
    // A profile directory alone does not make this a checkout.
    let outside = run(&root);
    assert_eq!(outside.status.code(), Some(1), "{outside:?}");
    assert!(String::from_utf8_lossy(&outside.stderr).contains("unsupported agent custom"));
    std::fs::create_dir(root.join(".git")).unwrap();
    // From the root and from a subdirectory alike, the profile is found, so
    // `custom` is a traced harness: "not installed", never "unsupported".
    for dir in [root.as_path(), root.join("src").as_path()] {
        let out = run(dir);
        assert_eq!(
            out.status.code(),
            Some(4),
            "{dir:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            !String::from_utf8_lossy(&out.stderr).contains("unsupported agent custom"),
            "{dir:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    // Neither a nested clone nor a linked worktree inherits the outer profile.
    for nested in ["clone", "worktree"] {
        let dir = root.join(nested);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        if nested == "clone" {
            std::fs::create_dir(dir.join(".git")).unwrap();
        } else {
            std::fs::write(dir.join(".git"), "gitdir: ../.git/worktrees/nested\n").unwrap();
        }
        let out = run(&dir.join("src"));
        assert_eq!(out.status.code(), Some(1), "{nested}: {out:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("unsupported agent custom"));
    }
    std::fs::remove_dir_all(&root).unwrap();
    std::fs::remove_dir_all(&home).unwrap();
}

#[test]
fn a_harness_with_several_formats_reads_each_not_just_the_first() {
    let home = temp("multi-format-home");
    let sessions = home.join("custom-sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    std::fs::write(
        sessions.join("one.jsonl"),
        include_str!("../examples/claude.jsonl"),
    )
    .unwrap();
    let config = home.join(".config/toimija/harnesses");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("custom.yaml"),
        "schema: harness.v1\nname: custom\ntrace:\n  formats:\n    - opencode-store\n    - claude-jsonl\n  paths:\n    - custom-sessions\n",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_vessa"))
        .env("HOME", &home)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .args(["sessions", "--json"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    // The JSONL format is read even though the store was declared first.
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        v["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["agent"] == "claude"),
        "the claude-jsonl session was not read: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    std::fs::remove_dir_all(&home).unwrap();
}

#[test]
fn a_session_says_how_it_was_started_and_is_dated_past_untimed_header_records() {
    // Current Claude Code transcripts open with records that carry the
    // session id but no time and no folder; `claude -p` marks its records
    // `entrypoint: sdk-cli`. `codex exec` names itself as the originator.
    let claude = temp("headless.jsonl");
    std::fs::write(
        &claude,
        concat!(
            r#"{"type":"last-prompt","sessionId":"claude-headless","leafUuid":"x"}"#,
            "\n",
            r#"{"type":"mode","sessionId":"claude-headless","mode":"normal"}"#,
            "\n",
            r#"{"type":"user","uuid":"u1","sessionId":"claude-headless","cwd":"/demo/widget","entrypoint":"sdk-cli","timestamp":"2026-09-30T09:00:00Z","message":{"role":"user","content":"draft"}}"#,
            "\n",
        ),
    )
    .unwrap();
    let codex = temp("exec.jsonl");
    std::fs::write(
        &codex,
        concat!(
            r#"{"type":"session_meta","payload":{"id":"codex-exec","cwd":"/demo/widget","originator":"codex_exec","source":"exec","timestamp":"2026-09-30T10:00:00Z"}}"#,
            "\n",
        ),
    )
    .unwrap();
    let output = cli(&[
        "sessions",
        "--json",
        "--input",
        claude.to_str().unwrap(),
        "--input",
        codex.to_str().unwrap(),
    ]);
    let v: Value = serde_json::from_slice(&output.stdout).unwrap();
    let session = |id: &str| {
        v["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == id)
            .unwrap()
            .clone()
    };
    let claude_session = session("claude-headless");
    assert_eq!(claude_session["started_at"], "2026-09-30T09:00:00Z");
    assert_eq!(claude_session["cwd"], "/demo/widget");
    assert_eq!(claude_session["entrypoint"], "sdk-cli");
    assert!(claude_session["originator"].is_null());
    let codex_session = session("codex-exec");
    assert_eq!(codex_session["originator"], "codex_exec");
    assert!(codex_session["entrypoint"].is_null());
    // Unknown is said as null, never left out: a reader can tell an older
    // vessa from a session that did not say.
    let v = value(cli(&["sessions", "--json", "--input", "examples/pi.jsonl"]));
    let pi = v["sessions"][0].as_object().unwrap();
    assert!(pi.contains_key("entrypoint") && pi.contains_key("originator"));
    std::fs::remove_file(claude).unwrap();
    std::fs::remove_file(codex).unwrap();
}

/// The record Claude Code writes in the main transcript when it launches a
/// subagent: a tool result whose `toolUseResult` names the subagent's id.
const LAUNCH: &str = r#"{"type":"user","uuid":"u4","sessionId":"claude-demo","timestamp":"2026-09-30T09:10:30Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"task1","content":"Agent launched."}]},"toolUseResult":{"isAsync":true,"status":"async_launched","agentId":"subagent-demo"}}"#;

/// A Claude session laid out as Claude Code writes it: the main transcript at
/// `<dir>/claude-demo.jsonl`, and each subagent's transcript beside it in
/// `<dir>/claude-demo/subagents/agent-<id>.jsonl`.
fn claude_family(name: &str, with_subagent: bool) -> PathBuf {
    let dir = temp(name);
    std::fs::create_dir_all(dir.join("claude-demo/subagents")).unwrap();
    std::fs::write(
        dir.join("claude-demo.jsonl"),
        format!("{}{LAUNCH}\n", include_str!("../examples/claude.jsonl")),
    )
    .unwrap();
    if with_subagent {
        std::fs::write(
            dir.join("claude-demo/subagents/agent-subagent-demo.jsonl"),
            include_str!("../examples/claude-subagent.jsonl"),
        )
        .unwrap();
    }
    dir
}

#[test]
fn a_launched_subagent_whose_transcript_was_not_read_is_partial() {
    let dir = claude_family("family-missing", false);
    let output = cli(&["sessions", "--json", "--input", dir.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(4));
    let v: Value = serde_json::from_slice(&output.stdout).unwrap();
    let v = &v["sessions"][0];
    assert!(
        v["limitations"].as_array().unwrap().iter().any(|l| {
            let l = l.as_str().unwrap();
            l.contains("subagent claude-demo/subagent-demo") && l.contains("not read")
        }),
        "{v}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn copied_launch_records_do_not_invent_a_missing_subagent() {
    let dir = claude_family("copied-launch", true);
    let original = std::fs::read_to_string(dir.join("claude-demo.jsonl")).unwrap();
    let copy = dir.join("copy.jsonl");
    let copied = original.replace("claude-demo", "copy");
    std::fs::write(&copy, &copied).unwrap();
    let read = || cli(&["sessions", "--json", "--input", dir.to_str().unwrap()]);
    let sessions = value(read());
    assert_eq!(sessions["sessions"].as_array().unwrap().len(), 3);
    // The same child name alone does not establish a copied launch.
    std::fs::write(
        &copy,
        copied
            .replace("\"u4\"", "\"different\"")
            .replace("task1", "task2"),
    )
    .unwrap();
    let out = read();
    assert_eq!(out.status.code(), Some(4));
    assert!(String::from_utf8_lossy(&out.stderr).contains("copy/subagent-demo"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn nested_codex_threads_are_selected_with_the_root_but_cannot_replace_it() {
    let dir = temp("nested");
    std::fs::create_dir_all(&dir).unwrap();
    for (id, parent) in [
        ("root", None),
        ("child", Some("root")),
        ("nested", Some("child")),
    ] {
        let mut meta =
            serde_json::json!({"id":id, "cwd":"/demo", "timestamp":"2026-09-30T09:00:00Z"});
        if let Some(parent) = parent {
            meta["parent_thread_id"] = parent.into();
            meta["source"] = serde_json::json!({"subagent":{"other":"worker"}});
        }
        let record = serde_json::json!({"type":"session_meta","payload":meta});
        std::fs::write(dir.join(format!("{id}.jsonl")), record.to_string()).unwrap();
    }
    let read = || {
        cli(&[
            "sessions",
            "--input",
            dir.to_str().unwrap(),
            "--session",
            "root",
            "--json",
        ])
    };
    assert_eq!(value(read())["sessions"].as_array().unwrap().len(), 3);
    std::fs::remove_file(dir.join("root.jsonl")).unwrap();
    let out = read();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("only 2 of its subagents"));
    std::fs::remove_dir_all(dir).unwrap();
}

/// A session header's fields: `vessa-session-headers.v1` has these and no
/// others, each as `vessa-sessions.v1` has it.
const HEADER: [&str; 8] = [
    "agent",
    "id",
    "parent",
    "started_at",
    "cwd",
    "source",
    "entrypoint",
    "originator",
];

/// Asserts that `sessions --headers --json` lists, for `args`, the sessions
/// and warnings `sessions --json` lists, in its order, each with the full
/// listing's header fields and only those. Returns how many it compared.
fn assert_headers_match(args: &[&str]) -> usize {
    let mut full = vec!["sessions", "--json"];
    full.extend(args);
    let mut light = full.clone();
    light.push("--headers");
    let (full, light) = (cli(&full), cli(&light));
    let stderr = String::from_utf8_lossy(&light.stderr).into_owned();
    let f: Value = serde_json::from_slice(&full.stdout).unwrap();
    let h: Value = serde_json::from_slice(&light.stdout).unwrap();
    assert_eq!(h["schema"], "vessa-session-headers.v1");
    assert_eq!(h["warnings"], f["warnings"], "{args:?}");
    // Headers read no usage: only a source warning makes them partial.
    let partial = !f["warnings"].as_array().unwrap().is_empty();
    assert_eq!(
        light.status.code(),
        Some(if partial { 4 } else { 0 }),
        "{args:?}: {stderr}"
    );
    let (fs, hs) = (
        f["sessions"].as_array().unwrap(),
        h["sessions"].as_array().unwrap(),
    );
    assert_eq!(fs.len(), hs.len(), "{args:?}");
    for (a, b) in fs.iter().zip(hs) {
        let fields = b.as_object().unwrap();
        assert_eq!(fields.len(), HEADER.len(), "{args:?}: {b}");
        for key in HEADER {
            assert!(fields.contains_key(key), "{args:?}: {key} missing: {b}");
            assert_eq!(a[key], b[key], "{args:?}: {key} of {}", a["id"]);
        }
    }
    fs.len()
}

/// Synthetic transcripts covering each rule a header is read by.
fn header_cases() -> PathBuf {
    let dir = claude_family("header-cases", true);
    let write = |name: &str, rows: &[&str]| {
        std::fs::write(dir.join(name), rows.join("\n") + "\n").unwrap();
    };
    // Claude: untimed, unplaced opening records; time, folder and origin come
    // from later records, and not all from the same one.
    write(
        "headless.jsonl",
        &[
            r#"{"type":"last-prompt","sessionId":"claude-headless","leafUuid":"x"}"#,
            r#"{"type":"mode","sessionId":"claude-headless","mode":"normal"}"#,
            r#"{"type":"user","uuid":"u1","isSidechain":false,"sessionId":"claude-headless","timestamp":"2026-09-30T09:00:00Z","message":{"role":"user","content":"draft"}}"#,
            r#"{"type":"user","uuid":"u2","isSidechain":false,"sessionId":"claude-headless","cwd":"/demo/widget","timestamp":"2026-09-30T09:00:05Z","message":{"role":"user","content":"more"}}"#,
            r#"{"type":"user","uuid":"u3","isSidechain":false,"sessionId":"claude-headless","cwd":"/demo/other","entrypoint":"sdk-cli","timestamp":"2026-09-30T09:00:09Z","message":{"role":"user","content":"last"}}"#,
        ],
    );
    // Claude, placed only by a record after every other fact.
    write(
        "unplaced.jsonl",
        &[
            r#"{"type":"user","uuid":"p1","isSidechain":false,"sessionId":"claude-unplaced","entrypoint":"cli","timestamp":"2026-09-30T08:30:00Z","message":{"role":"user","content":"a"}}"#,
            r#"{"type":"user","uuid":"p2","isSidechain":false,"sessionId":"claude-unplaced","cwd":"/demo/late","message":{"role":"user","content":"b"}}"#,
        ],
    );
    // Claude, saying neither its origin nor whether it is a sidechain: read
    // to its end, unknown.
    write(
        "silent.jsonl",
        &[
            r#"{"type":"user","uuid":"u1","sessionId":"claude-silent","cwd":"/demo/widget","timestamp":"2026-09-30T08:00:00Z","message":{"role":"user","content":"hi"}}"#,
            r#"{"type":"user","uuid":"u2","sessionId":"claude-silent","message":{"role":"user","content":"again"}}"#,
        ],
    );
    // A Claude subagent whose records omit its agentId: named from its file.
    write(
        "claude-demo/subagents/agent-unnamed.jsonl",
        &[
            r#"{"type":"user","uuid":"n1","isSidechain":true,"sessionId":"claude-demo","cwd":"/demo/widget","entrypoint":"cli","timestamp":"2026-09-30T09:20:00Z","message":{"role":"user","content":"look"}}"#,
        ],
    );
    // A Claude subagent that says it is one, and its agentId, only after an
    // opening record that has every other fact.
    write(
        "claude-demo/subagents/agent-late.jsonl",
        &[
            r#"{"type":"user","uuid":"l0","sessionId":"claude-demo","cwd":"/demo/widget","entrypoint":"cli","timestamp":"2026-09-30T09:30:00Z","message":{"role":"user","content":"start"}}"#,
            r#"{"type":"user","uuid":"l1","isSidechain":true,"sessionId":"claude-demo","timestamp":"2026-09-30T09:30:01Z","message":{"role":"user","content":"look"}}"#,
            r#"{"type":"user","uuid":"l2","isSidechain":true,"agentId":"late-agent","sessionId":"claude-demo","timestamp":"2026-09-30T09:30:02Z","message":{"role":"user","content":"more"}}"#,
        ],
    );
    // Two copies of one session: the first path's header is kept.
    for (name, cwd) in [("copy-a.jsonl", "/demo/a"), ("copy-b.jsonl", "/demo/b")] {
        write(
            name,
            &[&format!(
                r#"{{"type":"user","uuid":"c1","isSidechain":false,"sessionId":"claude-copy","cwd":"{cwd}","entrypoint":"cli","timestamp":"2026-09-30T07:00:00Z","message":{{"role":"user","content":"copy"}}}}"#
            )],
        );
    }
    // A malformed opening line is skipped, as the full reader skips it.
    write(
        "malformed.jsonl",
        &[
            "{broken",
            r#"{"type":"user","uuid":"m1","isSidechain":false,"sessionId":"claude-malformed","cwd":"/demo/widget","entrypoint":"cli","timestamp":"2026-09-30T06:00:00Z","message":{"role":"user","content":"x"}}"#,
        ],
    );
    // Codex: a fork, a subagent with no parent named, `codex exec`, and a
    // session_meta with no time and no folder of its own.
    write(
        "fork.jsonl",
        &[
            r#"{"timestamp":"2026-09-30T10:05:00Z","type":"session_meta","payload":{"id":"codex-fork","forked_from_id":"codex-demo","cwd":"/demo/widget","originator":"codex-tui","source":"cli","timestamp":"2026-09-30T10:05:00Z"}}"#,
        ],
    );
    write(
        "codex-sub.jsonl",
        &[
            r#"{"timestamp":"2026-09-30T10:06:00Z","type":"session_meta","payload":{"id":"codex-sub","cwd":"/demo/widget","originator":"codex-tui","source":{"subagent":{"other":"review"}},"timestamp":"2026-09-30T10:06:00Z"}}"#,
        ],
    );
    write(
        "exec.jsonl",
        &[
            r#"{"type":"session_meta","payload":{"id":"codex-exec","cwd":"/demo/widget","originator":"codex_exec","source":"exec","timestamp":"2026-09-30T10:00:00Z"}}"#,
        ],
    );
    write(
        "untimed.jsonl",
        &[
            r#"{"type":"session_meta","payload":{"id":"codex-untimed","source":"cli"}}"#,
            r#"{"type":"turn_context","payload":{"model":"demo-codex"}}"#,
            r#"{"timestamp":"2026-09-30T10:07:00Z","type":"response_item","payload":{"type":"message","role":"user","content":[]}}"#,
        ],
    );
    // Pi: a child session naming its parent.
    write(
        "pi-child.jsonl",
        &[
            r#"{"type":"session","version":3,"id":"pi-child","parentSession":"pi-demo","timestamp":"2026-09-30T11:30:00Z","cwd":"/demo/widget"}"#,
        ],
    );
    // What is not a session is a warning in both listings.
    write("note.jsonl", &[r#"{"type":"note"}"#]);
    write(
        "no-id.jsonl",
        &[r#"{"type":"session_meta","payload":{"id":"","cwd":"/demo/widget"}}"#],
    );
    write("blank.jsonl", &[""]);
    dir
}

#[test]
fn session_headers_are_the_full_listings_headers() {
    let cases = header_cases();
    let dir = cases.to_str().unwrap();
    let main = cases.join("claude-demo.jsonl");
    let receipt = serde_json::json!({"agent":"pi","session_id":"pi-demo"});
    let export = temp("headers-ohjaa.json");
    let wrappers = serde_json::json!({"schema":"ohjaa-sessions.v1","sessions":[{"id":"oh-fixture","agent":"pi","usage":[receipt]},{"id":"oh-unmatched","agent":"pi","usage":[]}],"unreadable":["oh-gone"]});
    std::fs::write(&export, serde_json::to_vec(&wrappers).unwrap()).unwrap();
    let mut compared = 0;
    for args in [
        vec!["--input", "examples"],
        vec!["--input", "examples/claude.jsonl"],
        vec!["--input", "examples/claude-subagent.jsonl"],
        vec!["--input", "examples/codex.jsonl"],
        vec!["--input", "examples/pi.jsonl"],
        vec!["--input", "examples/work.jsonl"],
        vec!["--input", dir],
        vec!["--input", dir, "--agent", "codex"],
        vec!["--input", dir, "--session", "claude-demo"],
        // A transcript given alone brings its subagents along.
        vec!["--input", main.to_str().unwrap()],
        vec![
            "--input",
            "examples/pi.jsonl",
            "--input",
            export.to_str().unwrap(),
        ],
        vec!["--input", "/nonexistent/vessa-headers"],
    ] {
        compared += assert_headers_match(&args);
    }
    // Every case above was listed, and the rules each one tests applied.
    assert!(compared >= 30, "{compared}");
    // Partial (exit 4): its three files that are not sessions are warnings.
    let output = cli(&["sessions", "--json", "--headers", "--input", dir]);
    assert_eq!(output.status.code(), Some(4));
    let v: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(v["warnings"].as_array().unwrap().len(), 3, "{v}");
    let header = |id: &str| {
        v["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == id)
            .unwrap_or_else(|| panic!("{id} not listed: {v}"))
            .clone()
    };
    let headless = header("claude-headless");
    assert_eq!(headless["started_at"], "2026-09-30T09:00:00Z");
    assert_eq!(headless["cwd"], "/demo/widget");
    assert_eq!(headless["entrypoint"], "sdk-cli");
    assert!(header("claude-silent")["entrypoint"].is_null());
    assert_eq!(header("claude-unplaced")["cwd"], "/demo/late");
    assert_eq!(header("claude-demo/subagent-demo")["parent"], "claude-demo");
    assert_eq!(header("claude-demo/unnamed")["parent"], "claude-demo");
    assert_eq!(header("claude-demo/late-agent")["parent"], "claude-demo");
    assert_eq!(header("claude-copy")["cwd"], "/demo/a");
    assert_eq!(header("codex-fork")["parent"], "codex-demo");
    assert_eq!(
        header("codex-sub")["parent"],
        "parent identity unavailable (subagent source)"
    );
    assert_eq!(header("codex-exec")["originator"], "codex_exec");
    assert_eq!(
        header("codex-untimed")["started_at"],
        "2026-09-30T10:07:00Z"
    );
    assert_eq!(header("pi-child")["parent"], "pi-demo");
    std::fs::remove_dir_all(cases).unwrap();
    std::fs::remove_file(export).unwrap();
}

/// `sessions --json` for `args`, with its exit status, partial or not.
fn listing(args: &[&str]) -> (Value, Option<i32>) {
    let output = cli(args);
    let v = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|e| panic!("{args:?}: {e}: {}", String::from_utf8_lossy(&output.stderr)));
    (v, output.status.code())
}

#[test]
fn session_headers_differ_from_the_full_listing_only_where_documented() {
    // The header reader stops at a transcript's header, trusting how the
    // agents write. Where a file breaks that, the modes differ, as the
    // reference (docs/reference.md) says, and these pin how.
    let dir = temp("header-differences");
    std::fs::create_dir_all(&dir).unwrap();
    let opening = |id: &str| {
        format!(
            r#"{{"type":"user","uuid":"o1","isSidechain":false,"sessionId":"{id}","cwd":"/demo/widget","entrypoint":"cli","timestamp":"2026-09-30T09:00:00Z","message":{{"role":"user","content":"a"}}}}"#
        )
    };
    let write = |name: &str, rows: &[&str]| {
        let path = dir.join(name);
        std::fs::write(&path, rows.join("\n") + "\n").unwrap();
        path.to_str().unwrap().to_owned()
    };
    let both = |input: &str| {
        let (full, _) = listing(&["sessions", "--json", "--input", input]);
        let (headers, code) = listing(&["sessions", "--json", "--headers", "--input", input]);
        (full, headers, code)
    };
    // A Claude transcript that says it is no sidechain, then that it is one:
    // the full listing makes it a subagent of itself, headers keep the first.
    let flip = write(
        "flip.jsonl",
        &[
            &opening("claude-flip"),
            r#"{"type":"user","uuid":"o2","isSidechain":true,"agentId":"late","sessionId":"claude-flip","message":{"role":"user","content":"b"}}"#,
        ],
    );
    let (full, headers, code) = both(&flip);
    assert_eq!(full["sessions"][0]["id"], "claude-flip/late");
    assert_eq!(full["sessions"][0]["parent"], "claude-flip");
    assert_eq!(headers["sessions"][0]["id"], "claude-flip");
    assert!(headers["sessions"][0]["parent"].is_null());
    assert_eq!(code, Some(0));
    // A file holding two agents' records: the full listing takes the higher
    // ranked (Codex, then pi), headers the first.
    for (name, later, agent, id) in [
        (
            "then-codex.jsonl",
            r#"{"type":"session_meta","payload":{"id":"codex-mixed","cwd":"/demo/widget","timestamp":"2026-09-30T10:00:00Z"}}"#,
            "codex",
            "codex-mixed",
        ),
        (
            "then-pi.jsonl",
            r#"{"type":"session","version":3,"id":"pi-mixed","timestamp":"2026-09-30T11:00:00Z","cwd":"/demo/widget"}"#,
            "pi",
            "pi-mixed",
        ),
    ] {
        let mixed = write(name, &[&opening("claude-mixed"), later]);
        let (full, headers, _) = both(&mixed);
        assert_eq!(full["sessions"][0]["agent"], agent, "{name}");
        assert_eq!(full["sessions"][0]["id"], id, "{name}");
        assert_eq!(headers["sessions"][0]["agent"], "claude", "{name}");
        assert_eq!(headers["sessions"][0]["id"], "claude-mixed", "{name}");
    }
    // A pi header, then a Codex one: the same ranking, the same difference.
    let pi_codex = write(
        "pi-then-codex.jsonl",
        &[
            r#"{"type":"session","version":3,"id":"pi-first","timestamp":"2026-09-30T11:00:00Z","cwd":"/demo/widget"}"#,
            r#"{"type":"session_meta","payload":{"id":"codex-later","cwd":"/demo/widget","timestamp":"2026-09-30T10:00:00Z"}}"#,
        ],
    );
    let (full, headers, _) = both(&pi_codex);
    assert_eq!(full["sessions"][0]["agent"], "codex", "{full}");
    assert_eq!(full["sessions"][0]["id"], "codex-later", "{full}");
    assert_eq!(headers["sessions"][0]["agent"], "pi", "{headers}");
    assert_eq!(headers["sessions"][0]["id"], "pi-first", "{headers}");
    // Damage after the header: the full listing preserves the transcript
    // with a limitation; headers list it without reading that far.
    let damaged = |name: &str, opening: &str| {
        let path = dir.join(name);
        let mut bytes = opening.as_bytes().to_vec();
        bytes.extend(b"\n{\"type\":\"user\",\"sessionId\":\"x\",\"note\":\"\xff\xfe\"}\n");
        std::fs::write(&path, bytes).unwrap();
        path.to_str().unwrap().to_owned()
    };
    let tail = damaged("damaged-tail.jsonl", &opening("claude-damaged"));
    let (full, headers, code) = both(&tail);
    assert_eq!(full["sessions"].as_array().unwrap().len(), 1, "{full}");
    assert_eq!(full["sessions"][0]["id"], "claude-damaged");
    assert!(full["sessions"][0]["limitations"]
        .as_array()
        .unwrap()
        .iter()
        .any(|value| {
            value
                .as_str()
                .unwrap()
                .starts_with("line 2: malformed JSON:")
        }));
    assert_eq!(full["warnings"], serde_json::json!([]));
    assert_eq!(headers["sessions"][0]["id"], "claude-damaged");
    assert_eq!(headers["warnings"], serde_json::json!([]));
    assert_eq!(code, Some(0));
    // A damaged first copy now supplies the header in both modes; valid
    // records from the second copy are still merged into the full listing.
    let copies = dir.join("copies");
    std::fs::create_dir_all(&copies).unwrap();
    std::fs::rename(
        damaged("a.jsonl", &opening("claude-copied")),
        copies.join("a.jsonl"),
    )
    .unwrap();
    std::fs::write(
        copies.join("b.jsonl"),
        opening("claude-copied")
            .replace("/demo/widget", "/demo/other")
            .replace("09:00:00", "09:30:00"),
    )
    .unwrap();
    let (full, headers, _) = both(copies.to_str().unwrap());
    assert_eq!(full["sessions"][0]["cwd"], "/demo/widget");
    assert_eq!(full["sessions"][0]["started_at"], "2026-09-30T09:00:00Z");
    assert_eq!(full["warnings"], serde_json::json!([]));
    assert_eq!(headers["sessions"][0]["cwd"], "/demo/widget");
    assert_eq!(headers["sessions"][0]["started_at"], "2026-09-30T09:00:00Z");
    assert_eq!(headers["warnings"], serde_json::json!([]));
    let source = |v: &Value| v["sessions"][0]["source"].as_str().unwrap().to_owned();
    assert!(source(&full).ends_with("a.jsonl"), "{full}");
    assert!(source(&headers).ends_with("a.jsonl"), "{headers}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn session_headers_print_a_line_each_and_refuse_rates_wherever_given() {
    let text = cli(&["sessions", "--headers", "--input", "examples/pi.jsonl"]);
    assert_eq!(
        String::from_utf8(text.stdout).unwrap(),
        "pi pi-demo · started 2026-09-30T11:00:00Z · /demo/widget\n"
    );
    // The removed flag is rejected in either position.
    for args in [
        vec!["sessions", "--headers", "--rates", "examples/rates.json"],
        vec!["--rates", "examples/rates.json", "sessions", "--headers"],
    ] {
        let mut argv = args.clone();
        argv.extend(["--json", "--input", "examples/pi.jsonl"]);
        let output = cli(&argv);
        assert!(!output.status.success(), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("--rates"), "{args:?}: {stderr}");
    }
}

// ---- messages ---------------------------------------------------------------

/// `vessa messages --json` with `args`, and its exit code.
fn messages(args: &[&str]) -> (Value, Option<i32>) {
    let output = cli(&[&["messages", "--json"], args].concat());
    let v = serde_json::from_slice(&output.stdout).unwrap_or_else(|e| {
        panic!("{e}: {}", String::from_utf8_lossy(&output.stderr));
    });
    (v, output.status.code())
}
fn texts(v: &Value) -> Vec<&str> {
    v["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["text"].as_str().unwrap())
        .collect()
}
fn excluded(v: &Value) -> &serde_json::Map<String, Value> {
    v["coverage"]["excluded"].as_object().unwrap()
}
/// A synthetic transcript in a file of its own.
fn transcript(name: &str, rows: &[Value]) -> PathBuf {
    let path = temp(name);
    write_lines(&path, rows);
    path
}
fn claude_user(uuid: &str, minute: u32, content: Value) -> Value {
    serde_json::json!({"type":"user","uuid":uuid,"sessionId":"claude-demo","cwd":"/demo/widget","entrypoint":"cli","isSidechain":false,"timestamp":format!("2026-09-30T09:{minute:02}:00Z"),"message":{"role":"user","content":content}})
}
fn claude_reply(uuid: &str, minute: u32, text: &str) -> Value {
    serde_json::json!({"type":"assistant","uuid":uuid,"sessionId":"claude-demo","timestamp":format!("2026-09-30T09:{minute:02}:30Z"),"message":{"role":"assistant","content":[{"type":"text","text":text}]}})
}
fn codex_meta(id: &str, extra: Value) -> Value {
    let mut payload = serde_json::json!({"id":id,"cwd":"/demo/widget","source":"cli","originator":"codex-tui","timestamp":"2026-09-30T10:00:00Z"});
    payload
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    serde_json::json!({"timestamp":"2026-09-30T10:00:00Z","type":"session_meta","payload":payload})
}
fn codex_turn(role: &str, minute: u32, text: &str) -> Value {
    let kind = if role == "user" {
        "input_text"
    } else {
        "output_text"
    };
    serde_json::json!({"timestamp":format!("2026-09-30T10:{minute:02}:00Z"),"type":"response_item","payload":{"type":"message","role":role,"content":[{"type":kind,"text":text}]}})
}

#[test]
fn messages_lists_what_a_person_typed_with_the_reply_it_follows() {
    let (v, code) = messages(&["--input", "examples/claude.jsonl"]);
    assert_eq!(code, Some(0));
    assert_eq!(v["schema"], "vessa-messages.v1");
    let m = &v["messages"][1];
    for (key, expected) in [
        ("agent", "claude"),
        ("session", "claude-demo"),
        ("id", "u2"),
        ("at", "2026-09-30T09:02:00Z"),
        ("cwd", "/demo/widget"),
        ("text", "I already told you to run the local checks."),
    ] {
        assert_eq!(m[key], expected, "{key}");
    }
    assert!(m["parent"].is_null());
    assert_eq!(m["line"], 4);
    // Compared as a path, so the separator of the platform does not matter.
    assert!(std::path::Path::new(m["source"].as_str().unwrap())
        .ends_with(std::path::Path::new("examples").join("claude.jsonl")));
    assert_eq!(m["reply"]["text"], "The implementation is ready.");
    assert_eq!(m["reply"]["line"], 3);
    assert_eq!(m["reply"]["failed"], false);
    assert_eq!(m["reply"]["truncated"], false);
    // The first message follows no reply.
    assert!(v["messages"][0]["reply"].is_null());
    assert_eq!(v["coverage"]["human"], 3);
    assert_eq!(v["coverage"]["user_turns"], 3);
    assert_eq!(v["sessions"][0]["messages"], 3);
    assert_eq!(v["sessions"][0]["headless"], false);

    // A long reply travels as its last 600 characters, from a word's start:
    // a cut inside a word starts at the next.
    for (long, kept) in [
        (format!("{}ENDS", "word ".repeat(140)), 600),
        (format!("{}END", "word ".repeat(140)), 599),
    ] {
        let path = transcript(
            "long-reply.jsonl",
            &[
                claude_user("u1", 0, "Explain the parser.".into()),
                claude_reply("a1", 0, &long),
                claude_user("u2", 1, "Shorter, please.".into()),
            ],
        );
        let (v, _) = messages(&["--input", path.to_str().unwrap()]);
        let reply = &v["messages"][1]["reply"];
        let text = reply["text"].as_str().unwrap();
        assert_eq!(text.chars().count(), kept, "{text}");
        assert!(text.starts_with(" word"), "{text}");
        assert!(text.ends_with("END") || text.ends_with("ENDS"));
        assert_eq!(reply["truncated"], true);
        std::fs::remove_file(path).unwrap();
    }

    // The plain form prints each message under the place it was said.
    let out = cli(&["messages", "--input", "examples/claude.jsonl"]);
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.starts_with("claude claude-demo · 2026-09-30T09:00:00Z · /demo/widget · "));
    assert!(text.contains("\n  Please run the existing local checks before finishing.\n"));
    assert!(text.contains("3 messages from 1 session (0 headless)"));
}

#[test]
fn harness_envelopes_and_prompts_are_counted_not_listed() {
    let notice = serde_json::json!({"type":"user","uuid":"n1","sessionId":"claude-demo","timestamp":"2026-09-30T09:20:00Z","origin":{"kind":"task-notification"},"promptSource":"system","message":{"role":"user","content":"<task-notification>\n<status>completed</status>\n</task-notification>"}});
    let mut meta = claude_user("m1", 21, "Base directory for this skill: /demo".into());
    meta["isMeta"] = true.into();
    let mut summary = claude_user("c1", 22, "Summary of the work so far.".into());
    summary["isCompactSummary"] = true.into();
    let blob = serde_json::json!({"type":"api-request-blob","sessionId":"claude-demo","hash":"h1","message":{"role":"user","content":[{"type":"text","text":"Keep the parser strict."}]}});
    let path = transcript(
        "envelopes.jsonl",
        &[
            claude_user(
                "e1",
                1,
                "<command-name>/model</command-name>\n<command-message>model</command-message>\n<command-args></command-args>".into(),
            ),
            claude_user("e2", 2, "[Request interrupted by user]".into()),
            claude_user("e3", 3, "<local-command-stdout>Set model</local-command-stdout>".into()),
            claude_user(
                "e4",
                4,
                "This session is being continued from a previous conversation that ran out of context. The summary follows.".into(),
            ),
            claude_user(
                "e5",
                5,
                "Your toimija session packet is below. It is your workset contract: work from it.\n\n# Toimija Context\n- branch: main".into(),
            ),
            notice,
            meta,
            summary,
            blob,
            claude_user(
                "h1",
                6,
                "<system-reminder>Injected context.</system-reminder>\nKeep the parser strict.".into(),
            ),
            // A person may start a message as a harness would.
            claude_user("h2", 7, "Caveat: the fixture is synthetic.".into()),
            claude_user("h3", 8, "<command-name> is the tag I meant".into()),
        ],
    );
    let (v, code) = messages(&["--input", path.to_str().unwrap()]);
    assert_eq!(code, Some(0));
    assert_eq!(
        texts(&v),
        [
            "Keep the parser strict.",
            "Caveat: the fixture is synthetic.",
            "<command-name> is the tag I meant"
        ]
    );
    let rules = excluded(&v);
    for (rule, n) in [
        ("envelope", 3),
        ("compaction", 2),
        ("harness_prompt", 1),
        ("harness_origin", 1),
        ("meta", 1),
        ("request_record", 1),
    ] {
        assert_eq!(rules[rule], n, "{rule}");
    }
    assert_eq!(v["coverage"]["user_turns"], 12);
    std::fs::remove_file(path).unwrap();

    // Codex: startup context, the AGENTS.md heading, `/init`, and the answer
    // to the agent's question tool.
    let path = transcript(
        "codex-envelopes.jsonl",
        &[
            codex_meta("codex-envelopes", serde_json::json!({})),
            codex_turn(
                "user",
                1,
                "<environment_context>\n  <cwd>/demo/widget</cwd>\n</environment_context>",
            ),
            codex_turn(
                "user",
                2,
                "# AGENTS.md instructions for /demo/widget\n\n<INSTRUCTIONS>\nRust only.\n</INSTRUCTIONS>",
            ),
            codex_turn(
                "user",
                3,
                "Generate a file named AGENTS.md that serves as a contributor guide for this repository.\nYour goal is a clear guide.",
            ),
            codex_question("q1", &[("Proceed?", Some(&["Yes", "No"]))]),
            codex_turn(
                "user",
                4,
                &codex_reply(&[("q1", 0, "Proceed?", "Yes")]),
            ),
            codex_turn("user", 5, "Please run the existing local checks."),
        ],
    );
    let (v, _) = messages(&["--input", path.to_str().unwrap()]);
    assert_eq!(texts(&v), ["Please run the existing local checks."]);
    let rules = excluded(&v);
    assert_eq!(rules["envelope"], 2);
    assert_eq!(rules["harness_prompt"], 1);
    assert_eq!(rules["question_reply"], 1);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn tool_results_are_not_messages() {
    // Any tool result makes the turn a tool's, even with text beside it.
    let path = transcript(
        "tool-results.jsonl",
        &[
            claude_user("u1", 0, "Run the tests.".into()),
            claude_user(
                "t1",
                1,
                serde_json::json!([{"type":"tool_result","tool_use_id":"x1","content":"ok"}]),
            ),
            claude_user(
                "t2",
                2,
                serde_json::json!([{"type":"tool_result","tool_use_id":"x2","content":"ok"},{"type":"text","text":"Tool output follows."}]),
            ),
        ],
    );
    let (v, _) = messages(&["--input", path.to_str().unwrap()]);
    assert_eq!(texts(&v), ["Run the tests."]);
    assert_eq!(excluded(&v)["tool_result"], 2);
    std::fs::remove_file(path).unwrap();

    // pi and Codex write tool results as records of their own, not user turns.
    let pi = transcript(
        "pi-tools.jsonl",
        &[
            serde_json::json!({"type":"session","version":3,"id":"pi-tools","timestamp":"2026-09-30T11:00:00Z","cwd":"/demo/widget"}),
            serde_json::json!({"type":"message","id":"p1","timestamp":"2026-09-30T11:00:00Z","message":{"role":"user","content":[{"type":"text","text":"Run the tests."}]}}),
            serde_json::json!({"type":"message","id":"p2","timestamp":"2026-09-30T11:00:10Z","message":{"role":"toolResult","toolCallId":"c1","content":[{"type":"text","text":"ok"}]}}),
        ],
    );
    let codex = transcript(
        "codex-tools.jsonl",
        &[
            codex_meta("codex-tools", serde_json::json!({})),
            codex_turn("user", 1, "Run the tests."),
            serde_json::json!({"timestamp":"2026-09-30T10:02:00Z","type":"response_item","payload":{"type":"function_call_output","call_id":"c1","output":"ok"}}),
        ],
    );
    let (v, _) = messages(&[
        "--input",
        pi.to_str().unwrap(),
        "--input",
        codex.to_str().unwrap(),
    ]);
    assert_eq!(texts(&v), ["Run the tests.", "Run the tests."]);
    assert_eq!(v["coverage"]["user_turns"], 2);
    std::fs::remove_file(pi).unwrap();
    std::fs::remove_file(codex).unwrap();
}

#[test]
fn a_codex_fork_lists_only_its_own_turns() {
    let dir = temp("codex-fork");
    std::fs::create_dir_all(&dir).unwrap();
    let history = [
        codex_turn("user", 1, "Add the parser."),
        codex_turn("assistant", 2, "Added the parser."),
        codex_turn("user", 3, "Now test it."),
        codex_turn("assistant", 4, "The tests pass."),
    ];
    let parent = dir.join("a-parent.jsonl");
    let mut rows = vec![codex_meta("codex-parent", serde_json::json!({}))];
    rows.extend(history.iter().cloned());
    write_lines(&parent, &rows);
    // A fork copies its parent's transcript, header included, behind its own
    // header, stamped with the fork time; then come its own turns.
    let fork = dir.join("b-fork.jsonl");
    let mut rows = vec![
        codex_meta(
            "codex-fork",
            serde_json::json!({"forked_from_id":"codex-parent","timestamp":"2026-09-30T10:30:00Z"}),
        ),
        codex_meta("codex-parent", serde_json::json!({})),
    ];
    rows.extend(history.iter().cloned().map(|mut r| {
        r["timestamp"] = "2026-09-30T10:30:00Z".into();
        r
    }));
    rows.push(codex_turn("user", 31, "Try a different parser."));
    write_lines(&fork, &rows);

    let (v, code) = messages(&["--input", dir.to_str().unwrap()]);
    assert_eq!(code, Some(0));
    assert_eq!(
        texts(&v),
        ["Add the parser.", "Now test it.", "Try a different parser."]
    );
    let own = &v["messages"][2];
    assert_eq!(own["session"], "codex-fork");
    assert_eq!(own["parent"], "codex-parent");
    // Its reply is the copied history's last, which the person saw.
    assert_eq!(own["reply"]["text"], "The tests pass.");
    assert_eq!(excluded(&v)["fork_copy"], 2);

    // Selected alone, the fork still needs its parent's transcript.
    let (v, _) = messages(&["--input", dir.to_str().unwrap(), "--session", "codex-fork"]);
    assert_eq!(texts(&v), ["Try a different parser."]);
    assert_eq!(v["sessions"].as_array().unwrap().len(), 1);

    // Without it, copied history cannot be told from the fork's own turns.
    let (v, code) = messages(&["--input", fork.to_str().unwrap()]);
    assert_eq!(code, Some(4));
    assert!(texts(&v).is_empty());
    assert_eq!(excluded(&v)["fork_copy"], 3);
    assert!(v["coverage"]["limitations"][0]
        .as_str()
        .unwrap()
        .contains("parent transcript not read"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_subagents_prompts_are_its_parents_and_a_person_can_write_to_it() {
    let dir = claude_family("messages-subagent", true);
    // A person writes to the running subagent: Claude Code records it in the
    // subagent's transcript, as meta, with a person's origin.
    let subagent = dir.join("claude-demo/subagents/agent-subagent-demo.jsonl");
    let mut rows: Vec<Value> = include_str!("../examples/claude-subagent.jsonl")
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    rows.push(serde_json::json!({"parentUuid":"s3","isSidechain":true,"isMeta":true,"agentId":"subagent-demo","type":"user","uuid":"s9","sessionId":"claude-demo","cwd":"/demo/widget","entrypoint":"cli","timestamp":"2026-09-30T09:12:00Z","origin":{"kind":"human"},"message":{"role":"user","content":"Only the parser tests, not the fixtures."}}));
    // A subagent copies no history: an undated message to it is still its own.
    rows.push(serde_json::json!({"parentUuid":"s9","isSidechain":true,"isMeta":true,"agentId":"subagent-demo","type":"user","uuid":"s10","sessionId":"claude-demo","cwd":"/demo/widget","entrypoint":"cli","origin":{"kind":"human"},"message":{"role":"user","content":"Skip the slow tests."}}));
    write_lines(&subagent, &rows);
    let codex = dir.join("codex-subagent.jsonl");
    write_lines(
        &codex,
        &[
            codex_meta(
                "codex-subagent",
                serde_json::json!({"source":{"subagent":{"thread_spawn":{"parent_thread_id":"codex-demo"}}}}),
            ),
            codex_turn("user", 1, "Review the parser change."),
        ],
    );
    let (v, code) = messages(&["--input", dir.to_str().unwrap()]);
    assert_eq!(code, Some(0));
    // Codex subagents are not read; Claude's are, for what a person sent.
    assert_eq!(v["coverage"]["subagent_transcripts"], 1);
    assert!(!texts(&v).contains(&"Review the parser change."));
    // The parent agent's prompt to its subagent is not a person's.
    assert!(!texts(&v).contains(&"Find the parser tests and report their names."));
    assert_eq!(excluded(&v)["subagent"], 1);
    assert_eq!(texts(&v).len(), 5);
    assert!(texts(&v).contains(&"Skip the slow tests."));
    assert!(v["coverage"]["limitations"].as_array().unwrap().is_empty());
    let sent = v["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["session"] != "claude-demo")
        .unwrap();
    assert_eq!(sent["text"], "Only the parser tests, not the fixtures.");
    assert_eq!(sent["session"], "claude-demo/subagent-demo");
    assert_eq!(sent["parent"], "claude-demo");
    assert_eq!(
        sent["reply"]["text"],
        "The parser tests live in tests/parser.rs."
    );
    let subagents: Vec<&Value> = v["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["subagent"] == true)
        .collect();
    assert_eq!(subagents.len(), 1);
    assert_eq!(subagents[0]["messages"], 2);
    // A subagent's own id selects it alone.
    let (v, code) = messages(&[
        "--input",
        dir.to_str().unwrap(),
        "--session",
        "claude-demo/subagent-demo",
    ]);
    assert_eq!(code, Some(0));
    assert_eq!(
        texts(&v),
        [
            "Only the parser tests, not the fixtures.",
            "Skip the slow tests."
        ]
    );
    // A session whose main transcript was not read is not found.
    std::fs::remove_file(dir.join("claude-demo.jsonl")).unwrap();
    let out = cli(&[
        "messages",
        "--input",
        dir.to_str().unwrap(),
        "--session",
        "claude-demo",
    ]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("its main transcript was not read"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn headless_prompts_are_not_listed_and_their_sessions_say_so() {
    let mut sdk = claude_user("s1", 0, "Summarise the diff.".into());
    sdk["entrypoint"] = "sdk-cli".into();
    let headless = transcript("headless.jsonl", &[sdk.clone()]);
    // An interactive session later resumed by a script keeps its own turns.
    let mut resumed = sdk;
    resumed["uuid"] = "s2".into();
    resumed["timestamp"] = "2026-09-30T09:05:00Z".into();
    let mixed = temp("mixed");
    std::fs::create_dir_all(&mixed).unwrap();
    write_lines(
        &mixed.join("claude-mixed.jsonl"),
        &[
            claude_user("u1", 0, "Fix the parser.".into()),
            claude_reply("a1", 0, "Fixed."),
            resumed,
        ],
    );
    let exec = transcript(
        "codex-exec.jsonl",
        &[
            codex_meta(
                "codex-exec",
                serde_json::json!({"source":"exec","originator":"codex_exec"}),
            ),
            codex_turn("user", 1, "Summarise the widget changelog."),
        ],
    );
    let (v, _) = messages(&[
        "--input",
        headless.to_str().unwrap(),
        "--input",
        exec.to_str().unwrap(),
    ]);
    assert!(texts(&v).is_empty());
    assert_eq!(excluded(&v)["headless"], 2);
    let sessions = v["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 2);
    assert!(sessions.iter().all(|s| s["headless"] == true));
    let (v, _) = messages(&["--input", mixed.to_str().unwrap()]);
    assert_eq!(texts(&v), ["Fix the parser."]);
    assert_eq!(excluded(&v)["headless"], 1);
    assert_eq!(v["sessions"][0]["headless"], false);
    std::fs::remove_file(headless).unwrap();
    std::fs::remove_file(exec).unwrap();
    std::fs::remove_dir_all(mixed).unwrap();
}

#[test]
fn a_resent_message_is_a_retry_and_one_after_a_failure_says_so() {
    let mut failure = claude_reply("a1", 0, "API Error: 500 server error");
    failure["isApiErrorMessage"] = true.into();
    let path = transcript(
        "retry.jsonl",
        &[
            claude_user("u1", 0, "Run the checks.".into()),
            failure,
            // The same request sent again, unanswered: not a new message.
            claude_user("u2", 1, "Run the checks.".into()),
            claude_user("u3", 2, "continue".into()),
            claude_reply("a2", 2, "The checks pass."),
            claude_user("u4", 3, "yes".into()),
            claude_reply("a3", 3, "Shall I commit?"),
            // Said again after a reply, it is a message of its own.
            claude_user("u5", 4, "yes".into()),
        ],
    );
    let (v, _) = messages(&["--input", path.to_str().unwrap()]);
    assert_eq!(texts(&v), ["Run the checks.", "continue", "yes", "yes"]);
    assert_eq!(excluded(&v)["retry"], 1);
    // "continue" answers a failure, not a reply.
    let after = &v["messages"][1]["reply"];
    assert_eq!(after["failed"], true);
    assert_eq!(after["text"], "API Error: 500 server error");
    assert_eq!(v["messages"][2]["reply"]["failed"], false);
    std::fs::remove_file(path).unwrap();

    // A Codex error event is a failed turn too.
    let path = transcript(
        "codex-error.jsonl",
        &[
            codex_meta("codex-error", serde_json::json!({})),
            codex_turn("user", 1, "Run the checks."),
            serde_json::json!({"timestamp":"2026-09-30T10:02:00Z","type":"event_msg","payload":{"type":"error","message":"stream disconnected"}}),
            codex_turn("user", 3, "try again"),
        ],
    );
    let (v, _) = messages(&["--input", path.to_str().unwrap()]);
    assert_eq!(v["messages"][1]["reply"]["failed"], true);
    assert_eq!(v["messages"][1]["reply"]["text"], "stream disconnected");
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_pi_session_lists_its_messages_and_a_fork_only_its_own() {
    let (v, code) = messages(&["--input", "examples/pi.jsonl"]);
    assert_eq!(code, Some(0));
    assert_eq!(texts(&v), ["Find the error and show the fix working."]);
    assert_eq!(v["messages"][0]["id"], "p1");
    assert_eq!(v["messages"][0]["cwd"], "/demo/widget");

    let session = |id: &str, parent: Option<&str>, at: &str| {
        let mut row = serde_json::json!({"type":"session","version":3,"id":id,"timestamp":at,"cwd":"/demo/widget"});
        if let Some(parent) = parent {
            row["parentSession"] = parent.into();
        }
        row
    };
    let user = |id: &str, at: &str, text: &str| serde_json::json!({"type":"message","id":id,"timestamp":at,"message":{"role":"user","content":[{"type":"text","text":text}]}});
    let path = transcript(
        "pi-fork.jsonl",
        &[
            session("pi-fork", Some("pi-demo"), "2026-09-30T12:00:00Z"),
            // Copied from the parent, before the fork.
            user(
                "p1",
                "2026-09-30T11:00:00Z",
                "Find the error and show the fix working.",
            ),
            serde_json::json!({"type":"message","id":"p9","timestamp":"2026-09-30T12:01:00Z","message":{"role":"assistant","content":[],"stopReason":"error","errorMessage":"rate limited"}}),
            user("f1", "2026-09-30T12:02:00Z", "/model"),
            user("f2", "2026-09-30T12:03:00Z", "Try the smaller model."),
        ],
    );
    let (v, _) = messages(&["--input", path.to_str().unwrap()]);
    assert_eq!(texts(&v), ["Try the smaller model."]);
    assert_eq!(v["messages"][0]["parent"], "pi-demo");
    assert_eq!(v["messages"][0]["reply"]["text"], "rate limited");
    assert_eq!(v["messages"][0]["reply"]["failed"], true);
    let rules = excluded(&v);
    assert_eq!(rules["inherited"], 1);
    assert_eq!(rules["envelope"], 1);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn messages_select_by_time_session_and_agent() {
    // The reader skips files older than --since; do not depend on checkout times.
    let dir = temp("time-selection");
    std::fs::create_dir(&dir).unwrap();
    let paths: Vec<_> = ["claude", "codex", "pi"]
        .iter()
        .map(|agent| {
            let path = dir.join(format!("{agent}.jsonl"));
            std::fs::copy(format!("examples/{agent}.jsonl"), &path).unwrap();
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_791_158_400))
                .unwrap();
            path
        })
        .collect();
    let all = [
        "--input",
        paths[0].to_str().unwrap(),
        "--input",
        paths[1].to_str().unwrap(),
        "--input",
        paths[2].to_str().unwrap(),
    ];
    let (v, _) = messages(&[&all[..], &["--since", "2026-09-30T09:01:00Z"]].concat());
    assert_eq!(texts(&v).len(), 4);
    assert_eq!(v["coverage"]["earlier"], 1);
    assert_eq!(v["coverage"]["since"], "2026-09-30T09:01:00+00:00");
    let (v, _) = messages(&[&all[..], &["--since", "2026-10-01"]].concat());
    assert!(texts(&v).is_empty());
    assert_eq!(v["coverage"]["earlier"], 5);
    let (v, _) = messages(&[&all[..], &["--since", "100000d"]].concat());
    assert_eq!(texts(&v).len(), 5);
    let (v, _) = messages(&[&all[..], &["--agent", "codex"]].concat());
    assert_eq!(
        texts(&v),
        ["Please run the existing local checks before finishing."]
    );
    let (v, _) = messages(&[&all[..], &["--session", "pi-demo"]].concat());
    assert_eq!(texts(&v), ["Find the error and show the fix working."]);

    // A message with no time cannot be placed after `--since`.
    let mut undated = claude_user("u9", 0, "When was this?".into());
    undated.as_object_mut().unwrap().remove("timestamp");
    let path = transcript("undated.jsonl", &[undated]);
    let (v, _) = messages(&["--input", path.to_str().unwrap(), "--since", "7d"]);
    assert_eq!(v["coverage"]["undated"], 1);
    // A transcript last written before `--since` is not read.
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000))
        .unwrap();
    let (v, _) = messages(&["--input", path.to_str().unwrap(), "--since", "7d"]);
    assert_eq!(v["coverage"]["unmodified_transcripts"], 1);
    assert_eq!(v["coverage"]["transcripts"], 0);
    std::fs::remove_file(path).unwrap();

    for (args, error) in [
        (
            &["--session", "missing"][..],
            "native session missing not found",
        ),
        (&["--agent", "cursor"][..], "unsupported agent cursor"),
        (&["--since", "soon"][..], "expected RFC 3339"),
    ] {
        let out = cli(&[&["messages"], &all[..], args].concat());
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(error),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// An opencode store at `db`: session `ses_main`, which a person drove, and
/// `ses_sub`, a subagent it started, which started `ses_grandchild`. A
/// person also typed into `ses_sub`.
fn opencode_store(db: &std::path::Path) {
    use serde_json::json;
    use support::at;
    // What opencode's prompt box sends: `files` and `agents` always.
    let user =
        |text: &str| json!({"text":text,"time":{"created":0},"files":[],"agents":[]}).to_string();
    // What its subagent tool sends: neither.
    let prompt = |text: &str| json!({"text":text,"time":{"created":0}}).to_string();
    let model = json!({"id":"deepseek-v4-pro","providerID":"deepseek","variant":"default"});
    let tokens = |input: u64, output: u64, reasoning: u64, read: u64| json!({"input":input,"output":output,"reasoning":reasoning,"cache":{"read":read,"write":0}});
    let reply = |text: &str, tokens: Value| {
        json!({"agent":"build","content":[{"type":"text","text":text}],"model":model,"tokens":tokens,"finish":"stop","time":{"created":0}}).to_string()
    };
    support::store(
        db,
        support::LAYOUT,
        &[
            ("ses_main", None, "/demo/widget", at(0)),
            ("ses_sub", Some("ses_main"), "/demo/widget", at(60)),
            ("ses_grandchild", Some("ses_sub"), "/demo/widget", at(70)),
        ],
        &[
            ("msg_1", "ses_main", "user", 0, at(1), user("Fix the parser please")),
            ("msg_2", "ses_main", "synthetic", 1, at(2), json!({"text":"# AGENTS.md\nRules.","description":"Loaded AGENTS.md","metadata":{},"time":{"created":0}}).to_string()),
            ("msg_3", "ses_main", "assistant", 2, at(3), json!({"agent":"build","content":[
                {"type":"reasoning","text":"Look at the parser first."},
                {"type":"text","text":"Parser fixed."},
                {"type":"tool","id":"call_1","name":"bash","executed":true,"state":{"status":"completed","input":{"command":"cargo test"},"content":[{"type":"text","text":"ok"}],"metadata":{"exit":0}},"time":{}}
            ],"model":model,"tokens":tokens(100, 20, 5, 50),"finish":"tool-calls","time":{"created":0}}).to_string()),
            ("msg_4", "ses_main", "user", 3, at(4), user("Now add a test")),
            ("msg_5", "ses_main", "assistant", 4, at(5), json!({"content":[],"model":model,"tokens":tokens(0, 0, 0, 0),"finish":"error","error":{"type":"api","message":"rate limited"},"time":{"created":0}}).to_string()),
            ("msg_6", "ses_main", "user", 5, at(6), user("try again")),
            ("msg_7", "ses_main", "compaction", 6, at(7), json!({"summary":"Parser fixed; a test is next.","model":model,"tokens":tokens(10, 3, 0, 0),"status":"done","time":{"created":0}}).to_string()),
            ("msg_8", "ses_sub", "user", 0, at(61), prompt("You are a subagent spawned by another session.\nRead the parser and report.")),
            ("msg_9", "ses_sub", "assistant", 1, at(62), reply("Report.", tokens(7, 2, 1, 3))),
            ("msg_12", "ses_sub", "user", 2, at(63), user("Use lexer.rs instead.")),
            // A subagent the tool resumes gets the bare prompt.
            ("msg_10", "ses_grandchild", "user", 0, at(71), prompt("Count the tests.")),
            ("msg_11", "ses_grandchild", "assistant", 1, at(72), reply("Three.", tokens(1, 1, 0, 0))),
        ],
    );
}

#[test]
fn opencode_sessions_are_read_from_its_store() {
    let dir = temp("opencode");
    let db = dir.join("opencode.db");
    opencode_store(&db);
    let input = db.to_str().unwrap();
    let store = db.canonicalize().unwrap().display().to_string();

    // Each model response with tokens is one request; reasoning is output,
    // and an error that recorded no tokens is no request.
    let usage = value(cli(&["sessions", "--input", input, "--json"]));
    let sessions = usage["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 3);
    let main = sessions.iter().find(|s| s["id"] == "ses_main").unwrap();
    assert_eq!(main["agent"], "opencode");
    assert_eq!(main["cwd"], "/demo/widget");
    assert_eq!(main["parent"], Value::Null);
    assert_eq!(main["started_at"], "2026-09-30T09:00:00+00:00");
    assert_eq!(main["limitations"], serde_json::json!([]));
    assert!(main.get("usage").is_none());
    let sub = sessions.iter().find(|s| s["id"] == "ses_sub").unwrap();
    assert_eq!(sub["parent"], "ses_main");
    let grandchild = sessions
        .iter()
        .find(|s| s["id"] == "ses_grandchild")
        .unwrap();
    assert_eq!(grandchild["parent"], "ses_sub");
    let headers = value(cli(&["sessions", "--headers", "--input", input, "--json"]));
    let header = headers["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "ses_sub")
        .unwrap();
    assert_eq!(
        header,
        &serde_json::json!({"agent":"opencode","id":"ses_sub","parent":"ses_main","started_at":"2026-09-30T09:01:00+00:00","cwd":"/demo/widget","source":store,"entrypoint":null,"originator":null})
    );

    // A person writes only `user` messages; what the harness added is no
    // turn, and in a subagent session neither is what an agent prompted.
    let (v, code) = messages(&["--input", input]);
    assert_eq!(code, Some(0), "{v}");
    assert_eq!(
        texts(&v),
        [
            "Fix the parser please",
            "Now add a test",
            "try again",
            "Use lexer.rs instead."
        ]
    );
    let m = v["messages"].as_array().unwrap();
    assert_eq!(m[0]["agent"], "opencode");
    assert_eq!(m[0]["session"], "ses_main");
    assert_eq!(m[0]["id"], "msg_1");
    assert_eq!(m[0]["source"], store);
    assert_eq!(m[0]["line"], 0);
    assert_eq!(m[0]["at"], "2026-09-30T09:00:01+00:00");
    assert_eq!(m[0]["reply"], Value::Null);
    assert_eq!(m[1]["reply"]["text"], "Parser fixed.");
    assert_eq!(m[1]["reply"]["line"], 2);
    assert_eq!(m[2]["reply"]["text"], "rate limited");
    assert_eq!(m[2]["reply"]["failed"], true);
    assert_eq!(m[3]["session"], "ses_sub");
    assert_eq!(m[3]["parent"], "ses_main");
    assert_eq!(m[3]["reply"]["text"], "Report.");
    assert_eq!(v["coverage"]["human"], 4);
    assert_eq!(excluded(&v)["subagent"], 2);
    assert_eq!(v["coverage"]["subagent_transcripts"], 0);

    // opencode's sessions are selected as any agent's, and each message is
    // placed in the window by its own time.
    let (v, _) = messages(&[
        "--input",
        input,
        "--agent",
        "opencode",
        "--session",
        "ses_main",
    ]);
    assert_eq!(texts(&v).len(), 4);
    let (v, code) = messages(&["--input", input, "--since", "2026-09-30T09:00:04Z"]);
    assert_eq!(code, Some(0));
    assert_eq!(texts(&v), ["try again", "Use lexer.rs instead."]);
    // A session with no message after the window starts is not read.
    let (v, code) = messages(&["--input", input, "--since", "2026-09-30T10:00:00Z"]);
    assert_eq!(code, Some(0));
    assert!(texts(&v).is_empty());
    assert_eq!(v["coverage"]["unmodified_transcripts"], 3);
    assert_eq!(v["coverage"]["transcripts"], 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn opencode_lineage_loops_forks_and_responses_without_tokens() {
    use serde_json::json;
    use support::at;
    let dir = temp("opencode-edges");
    let folder = dir.join("store");
    let db = folder.join("opencode.db");
    let said = |text: &str| json!({"text":text,"files":[],"agents":[]}).to_string();
    let answer = |input: u64| {
        json!({"content":[{"type":"text","text":"Done."}],"model":{"id":"m","providerID":"p"},"tokens":{"input":input,"output":1,"reasoning":0,"cache":{"read":0,"write":0}},"finish":"stop"}).to_string()
    };
    let tokenless = json!({"content":[],"model":{"id":"m","providerID":"p"},"tokens":{"input":0,"output":0,"reasoning":0,"cache":{"read":0,"write":0}},"finish":"error","error":{"message":"no key"}}).to_string();
    support::store(
        &db,
        support::LAYOUT,
        &[
            ("ses_err", None, "/demo", at(0)),
            ("ses_a", Some("ses_b"), "/demo", at(10)),
            ("ses_b", Some("ses_a"), "/demo", at(20)),
            ("ses_origin", None, "/demo", at(40)),
            ("ses_fork", None, "/demo", at(50)),
            ("ses_orphan", None, "/demo", at(60)),
        ],
        &[
            ("m1", "ses_err", "user", 0, at(1), said("hello")),
            ("m2", "ses_err", "assistant", 1, at(2), tokenless.clone()),
            ("m3", "ses_a", "assistant", 0, at(11), tokenless.clone()),
            ("m4", "ses_b", "assistant", 0, at(21), tokenless),
            ("o1", "ses_origin", "user", 0, at(41), said("start here")),
            ("o2", "ses_origin", "assistant", 1, at(42), answer(5)),
            // opencode copies the origin into a fork: new ids, the same seq,
            // creation time and data.
            ("f1", "ses_fork", "user", 0, at(41), said("start here")),
            ("f2", "ses_fork", "assistant", 1, at(42), answer(5)),
            ("f3", "ses_fork", "user", 2, at(51), said("forked")),
            ("f4", "ses_fork", "assistant", 3, at(52), answer(2)),
            // A fork of a session no longer in the store.
            ("g1", "ses_orphan", "user", 0, at(5), said("copied")),
            ("g2", "ses_orphan", "user", 1, at(61), said("mine")),
        ],
    );
    support::sql(
        &db,
        "UPDATE session_v2 SET fork_session_id = 'ses_origin', fork_boundary = '{\"messageID\":\"o2\",\"type\":\"after\"}' WHERE id = 'ses_fork';
         UPDATE session_v2 SET fork_session_id = 'ses_gone', fork_boundary = '{\"messageID\":\"x\",\"type\":\"after\"}' WHERE id = 'ses_orphan';",
    );
    let (db, folder) = (db.to_str().unwrap(), folder.to_str().unwrap());

    // The store in a folder given with --input is read. A response that
    // recorded no tokens is a known record with no usage, not unknown usage.
    let v = value(cli(&[
        "sessions",
        "--input",
        folder,
        "--session",
        "ses_err",
        "--json",
    ]));
    assert!(v["sessions"][0].get("usage").is_none());
    assert_eq!(v["sessions"][0]["limitations"], json!([]));

    // A lineage that loops has no root. Headers carry no limitation.
    let headers = value(cli(&["sessions", "--headers", "--input", db, "--json"]));
    let header = |id: &str| {
        headers["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(headers["sessions"].as_array().unwrap().len(), 6);
    // A fork's parent is the session it was forked from.
    assert_eq!(header("ses_fork")["parent"], "ses_origin");
    let out = cli(&["sessions", "--input", db, "--json"]);
    assert_eq!(out.status.code(), Some(4));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    let session = |id: &str| {
        v["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == id)
            .unwrap()
            .clone()
    };
    assert!(session("ses_a")["limitations"]
        .to_string()
        .contains("opencode subagent lineage loops"));
    // A fork's copies are its origin's messages, created before it.
    let (v, code) = messages(&["--input", db, "--session", "ses_fork"]);
    assert_eq!(code, Some(0), "{v}");
    assert_eq!(texts(&v), ["forked"]);
    assert_eq!(excluded(&v)["inherited"], 1);
    // Of a fork whose origin is gone, the copies are listed nowhere: said.
    let (v, code) = messages(&["--input", db, "--session", "ses_orphan"]);
    assert_eq!(code, Some(4));
    assert_eq!(texts(&v), ["mine"]);
    assert!(v["coverage"]["limitations"]
        .to_string()
        .contains("opencode fork of ses_gone, which is not in the store"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn opencode_is_read_from_the_default_sources() {
    let home = temp("home");
    for dir in [
        ".claude/projects/demo",
        ".codex/sessions",
        ".pi/agent/sessions",
    ] {
        std::fs::create_dir_all(home.join(dir)).unwrap();
    }
    std::fs::copy(
        "examples/claude.jsonl",
        home.join(".claude/projects/demo/claude-demo.jsonl"),
    )
    .unwrap();
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_vessa"))
            .args(args)
            .env("HOME", &home)
            .env_remove("XDG_DATA_HOME")
            .output()
            .unwrap();
        let v: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
        (v, out.status.code())
    };
    // No store: opencode is not installed here, which is no gap, unless it
    // is asked for.
    let (v, code) = run(&["messages", "--json"]);
    assert_eq!(code, Some(0));
    assert_eq!(texts(&v).len(), 3);
    assert_eq!(run(&["messages", "--agent", "opencode"]).1, Some(4));
    let db = home.join(".local/share/opencode/opencode.db");
    opencode_store(&db);
    let (v, code) = run(&["messages", "--json"]);
    assert_eq!(code, Some(0), "{v}");
    assert_eq!(texts(&v).len(), 7);
    assert!(v["coverage"]["gaps"].as_array().unwrap().is_empty());
    let (v, code) = run(&["messages", "--json", "--agent", "opencode"]);
    assert_eq!(code, Some(0));
    assert_eq!(texts(&v).len(), 4);
    // An XDG_DATA_HOME that is not absolute is ignored, as opencode
    // ignores it.
    let out = Command::new(env!("CARGO_BIN_EXE_vessa"))
        .args(["messages", "--json", "--agent", "opencode"])
        .env("HOME", &home)
        .env("XDG_DATA_HOME", "relative/data")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(texts(&v).len(), 4);
    // A store that is no SQLite database is unreadable, never empty...
    std::fs::write(&db, "").unwrap();
    let (v, code) = run(&["messages", "--json"]);
    assert_eq!(code, Some(4));
    assert_eq!(texts(&v).len(), 3);
    assert!(v["warnings"][0]
        .as_str()
        .unwrap()
        .contains("not a SQLite database"));
    // ...and no gap in what another agent is asked for.
    assert_eq!(run(&["messages", "--json", "--agent", "claude"]).1, Some(0));
    assert_eq!(run(&["sessions", "--json", "--agent", "claude"]).1, Some(0));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn opencode_stores_vessa_cannot_read_are_said_to_be() {
    let dir = temp("opencode-unreadable");
    std::fs::create_dir_all(&dir).unwrap();
    // The run of `command` on `db`: it is partial, and says why.
    let said = |command: &str, db: &std::path::Path, path: Option<&str>| {
        let mut run = Command::new(env!("CARGO_BIN_EXE_vessa"));
        run.args([command, "--input"]).arg(db);
        if let Some(path) = path {
            run.env("PATH", path);
        }
        let out = run.output().unwrap();
        assert_eq!(out.status.code(), Some(4), "{command} {}", db.display());
        String::from_utf8_lossy(&out.stderr).into_owned()
    };
    let empty = dir.join("empty.db");
    std::fs::write(&empty, "").unwrap();
    let unrelated = dir.join("unrelated.db");
    support::store(&unrelated, "CREATE TABLE notes (body text);", &[], &[]);
    let changed = dir.join("changed.db");
    support::store(
        &changed,
        &support::LAYOUT.replace("`data` text NOT NULL,", ""),
        &[],
        &[],
    );
    for command in ["messages", "sessions"] {
        assert!(said(command, &empty, None).contains("not a SQLite database"));
        assert!(said(command, &unrelated, None).contains("no session_v2 table"));
        assert!(said(command, &changed, None).contains("session_message has no data"));
    }
    // Without sqlite3 the store cannot be read at all.
    let db = dir.join("opencode.db");
    opencode_store(&db);
    for command in ["sessions", "messages"] {
        assert!(said(command, &db, Some("")).contains("sqlite3 not found on PATH"));
    }
    // Sessions only older opencode's table holds are in the store, unread.
    let older = dir.join("older.db");
    support::store(
        &older,
        &format!(
            "{}{}INSERT INTO session VALUES ('ses_old', '/demo', 0);",
            support::LAYOUT,
            support::OLDER
        ),
        &[("ses_new", None, "/demo", support::at(0))],
        &[],
    );
    assert!(said("sessions", &older, None).contains("1 session(s) in opencode's older layout"));
    std::fs::remove_dir_all(dir).unwrap();
}

/// Codex's question tool asking `questions` (title, options), as item `id`.
fn codex_question(id: &str, questions: &[(&str, Option<&[&str]>)]) -> Value {
    let questions: Vec<Value> = questions
        .iter()
        .map(|(title, options)| serde_json::json!({"title":title,"options":options}))
        .collect();
    serde_json::json!({"timestamp":"2026-09-30T10:03:30Z","type":"event_msg","payload":{"type":"item_completed","item":{"type":"AgentMessage","id":id,"delivery":"async","content":[],"questions":questions}}})
}
/// Codex's reply to its question tool: (item, index, question, answer), with
/// `questionItemId` a JSON string, as Codex writes it.
fn codex_reply(answers: &[(&str, u64, &str, &str)]) -> String {
    let answers: Vec<Value> = answers
        .iter()
        .map(|(item, index, question, answer)| serde_json::json!({"answer":answer,"question":question,"questionItemId":serde_json::json!(["request_user_input_async",item,index]).to_string()}))
        .collect();
    format!(
        "<send_user_message_question_reply>\n{}\n</send_user_message_question_reply>",
        Value::from(answers)
    )
}

#[test]
fn a_persons_own_answers_rejections_and_tasks_are_listed_and_picks_are_not() {
    // Codex: one question offers options and gets a pick; one offers them and
    // gets an answer of the person's own; one offers none.
    let path = transcript(
        "codex-answers.jsonl",
        &[
            codex_meta("codex-answers", serde_json::json!({})),
            codex_turn("assistant", 1, "Which parser should I keep?"),
            codex_question(
                "q1",
                &[
                    ("Which parser?", Some(&["Strict", "Lenient"])),
                    ("Keep the fixtures?", Some(&["Yes", "No"])),
                ],
            ),
            codex_question("q2", &[("Anything else?", None)]),
            // An answer worded like the message before it is still an answer.
            codex_turn("user", 3, "Name the error type."),
            codex_turn(
                "user",
                4,
                &codex_reply(&[
                    ("q1", 0, "Which parser?", "Strict"),
                    ("q1", 1, "Keep the fixtures?", "Neither; regenerate them."),
                    ("q2", 0, "Anything else?", "Name the error type."),
                ]),
            ),
            // Every answer a pick: nobody's own words.
            codex_turn(
                "user",
                5,
                &codex_reply(&[("q1", 0, "Which parser?", "Lenient")]),
            ),
        ],
    );
    let (v, code) = messages(&["--input", path.to_str().unwrap()]);
    assert_eq!(code, Some(0));
    assert_eq!(
        texts(&v),
        [
            "Name the error type.",
            "Neither; regenerate them.",
            "Name the error type."
        ]
    );
    let answer = &v["messages"][1];
    assert_eq!(answer["kind"], "answer");
    assert_eq!(v["messages"][2]["kind"], "answer");
    assert_eq!(answer["question"], "Keep the fixtures?");
    assert_eq!(answer["reply"]["text"], "Which parser should I keep?");
    assert_eq!(excluded(&v)["question_reply"], 1);
    std::fs::remove_file(path).unwrap();

    // Claude: a free-text answer to its question tool, a pick (one, and
    // several joined), and the reason given for rejecting a tool call.
    let question = |uuid: &str, answers: Value| {
        let mut row = claude_user(
            uuid,
            1,
            serde_json::json!([{"type":"tool_result","tool_use_id":uuid,"content":"Answered."}]),
        );
        row["toolUseResult"] = serde_json::json!({"questions":[
            {"question":"Which parser?","header":"Parser","multiSelect":false,"options":[{"label":"Strict","description":"s"},{"label":"Lenient","description":"l"}]},
            {"question":"Which checks?","header":"Checks","multiSelect":true,"options":[{"label":"fmt","description":"f"},{"label":"clippy","description":"c"}]}
        ],"answers":answers,"annotations":{}});
        row
    };
    let rejected = claude_user(
        "r1",
        3,
        serde_json::json!([{"type":"tool_result","tool_use_id":"x1","is_error":true,"content":"The user doesn't want to proceed with this tool use. The tool use was rejected (eg. if it was a file edit, the new_string was NOT written to the file). To tell you how to proceed, the user said:\nEdit the parser, not the tests."}]),
    );
    let refused = claude_user(
        "r2",
        4,
        serde_json::json!([{"type":"tool_result","tool_use_id":"x2","is_error":true,"content":"The user doesn't want to proceed with this tool use. The tool use was rejected (eg. if it was a file edit, the new_string was NOT written to the file). STOP what you are doing and wait for the user to tell you how to proceed."}]),
    );
    let path = transcript(
        "claude-answers.jsonl",
        &[
            question(
                "q1",
                serde_json::json!({"Which parser?":"Strict","Which checks?":"fmt, clippy"}),
            ),
            question(
                "q2",
                serde_json::json!({"Which parser?":"Write one by hand.","Which checks?":"fmt"}),
            ),
            rejected,
            refused,
            // The task a person typed into a launch prompt follows its packet.
            claude_user(
                "l1",
                5,
                "You are in a toimija session outside any Git repository (/demo). There is no session packet.\n\nTask: Write the release notes.\n".into(),
            ),
        ],
    );
    let (v, _) = messages(&["--input", path.to_str().unwrap()]);
    assert_eq!(
        texts(&v),
        [
            "Write one by hand.",
            "Edit the parser, not the tests.",
            "Write the release notes."
        ]
    );
    let kinds: Vec<&str> = v["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["answer", "rejection", "task"]);
    assert_eq!(v["messages"][0]["question"], "Which parser?");
    assert_eq!(excluded(&v)["tool_result"], 2);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_message_typed_while_the_agent_works_is_listed_once() {
    let queued = |uuid: &str, minute: u32, text: &str| serde_json::json!({"type":"attachment","uuid":uuid,"sessionId":"claude-demo","cwd":"/demo/widget","entrypoint":"cli","isSidechain":false,"timestamp":format!("2026-09-30T09:{minute:02}:10Z"),"attachment":{"type":"queued_command","commandMode":"prompt","prompt":text,"origin":{"kind":"human"}}});
    let path = transcript(
        "queued.jsonl",
        &[
            claude_user("u1", 0, "Refactor the parser.".into()),
            // Absorbed mid-turn: the attachment is its only record.
            queued("q1", 1, "Keep the public API."),
            // Queued, then delivered as a message of its own.
            queued("q2", 2, "Also update the docs."),
            claude_reply("a1", 3, "Refactored."),
            claude_user("u2", 4, "Also update the docs.".into()),
            // A notification the harness queued is no person's.
            serde_json::json!({"type":"attachment","uuid":"q3","sessionId":"claude-demo","timestamp":"2026-09-30T09:05:00Z","attachment":{"type":"queued_command","commandMode":"task-notification","prompt":"<task-notification>done</task-notification>"}}),
        ],
    );
    let (v, _) = messages(&["--input", path.to_str().unwrap()]);
    assert_eq!(
        texts(&v),
        [
            "Refactor the parser.",
            "Keep the public API.",
            "Also update the docs."
        ]
    );
    assert_eq!(v["messages"][1]["kind"], "queued");
    assert_eq!(v["messages"][2]["kind"], "message");
    assert_eq!(excluded(&v)["duplicate"], 1);
    assert_eq!(excluded(&v)["harness_origin"], 1);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn each_structural_rule_excludes_what_it_names() {
    // A message read again from a copy of its session counts once.
    let dir = temp("copies");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy("examples/claude.jsonl", dir.join("a.jsonl")).unwrap();
    std::fs::copy("examples/claude.jsonl", dir.join("b.jsonl")).unwrap();
    let (v, _) = messages(&["--input", dir.to_str().unwrap()]);
    assert_eq!(texts(&v).len(), 3);
    assert_eq!(excluded(&v)["duplicate"], 3);
    std::fs::remove_dir_all(dir).unwrap();

    let mut sidechain = claude_user("c1", 3, "Find the tests.".into());
    sidechain["isSidechain"] = true.into();
    let mut sdk = claude_user("c2", 4, "Summarise.".into());
    sdk["promptSource"] = "sdk".into();
    let mut peer = claude_user("c3", 5, "Review done.".into());
    peer["origin"] = serde_json::json!({"kind":"peer"});
    let mut system = claude_user("c4", 6, "Scheduled check.".into());
    system["promptSource"] = "system".into();
    let mut other = claude_user("c5", 7, "From elsewhere.".into());
    other["sessionId"] = "claude-other".into();
    let path = transcript(
        "structural.jsonl",
        &[
            claude_user("u1", 0, "Fix the parser.".into()),
            // An image alone has no text to read.
            claude_user(
                "e1",
                1,
                serde_json::json!([{"type":"image","source":{"type":"base64","media_type":"image/png","data":"AA=="}}]),
            ),
            sidechain,
            sdk,
            peer,
            system,
            other,
        ],
    );
    let (v, code) = messages(&["--input", path.to_str().unwrap()]);
    assert_eq!(texts(&v), ["Fix the parser."]);
    let rules = excluded(&v);
    for (rule, n) in [
        ("empty", 1),
        ("subagent", 1),
        ("headless", 1),
        ("harness_origin", 2),
        ("other_session", 1),
    ] {
        assert_eq!(rules[rule], n, "{rule}");
    }
    // A record of another session leaves this one's list partial.
    assert_eq!(code, Some(4));
    assert!(v["coverage"]["limitations"][0]
        .as_str()
        .unwrap()
        .contains("a record of another session"));
    std::fs::remove_file(path).unwrap();

    // Codex: the bare AGENTS.md heading, and a `codex exec` run in which a
    // person submitted a turn interactively.
    let path = transcript(
        "codex-exec-interactive.jsonl",
        &[
            codex_meta(
                "codex-exec-interactive",
                serde_json::json!({"source":"exec","originator":"codex_exec"}),
            ),
            codex_turn(
                "user",
                1,
                "# AGENTS.md instructions\n<INSTRUCTIONS>\nRust only.\n</INSTRUCTIONS>",
            ),
            {
                let mut turn = codex_turn("user", 2, "Now check the parser.");
                turn["payload"]["id"] = "msg_demo".into();
                turn
            },
            serde_json::json!({"timestamp":"2026-09-30T10:02:00Z","type":"event_msg","payload":{"type":"user_message","message":"Now check the parser."}}),
        ],
    );
    let (v, _) = messages(&["--input", path.to_str().unwrap()]);
    assert_eq!(texts(&v), ["Now check the parser."]);
    assert_eq!(v["messages"][0]["id"], "msg_demo");
    assert_eq!(excluded(&v)["envelope"], 1);
    assert_eq!(v["sessions"][0]["headless"], false);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_fork_of_a_fork_is_read_after_its_parents_whatever_their_paths() {
    // Path order would read the grandchild first, then the child, then the
    // parent; each needs its parent's transcript first.
    let dir = temp("fork-chain");
    std::fs::create_dir_all(&dir).unwrap();
    let parent = vec![
        codex_meta("codex-parent", serde_json::json!({})),
        codex_turn("user", 1, "Add the parser."),
        codex_turn("assistant", 2, "Added the parser."),
    ];
    let fork = |id: &str, from: &str, copied: &[Value], own: &str, minute: u32| {
        let mut rows = vec![codex_meta(
            id,
            serde_json::json!({"forked_from_id":from,"timestamp":format!("2026-09-30T10:{minute:02}:00Z")}),
        )];
        rows.extend(copied.iter().cloned());
        rows.push(codex_turn("user", minute + 1, own));
        rows.push(codex_turn("assistant", minute + 2, "Done."));
        rows
    };
    let child = fork(
        "codex-child",
        "codex-parent",
        &parent,
        "Try the strict parser.",
        20,
    );
    let grandchild = fork(
        "codex-grandchild",
        "codex-child",
        &child,
        "Try the lenient one.",
        40,
    );
    write_lines(&dir.join("a-grandchild.jsonl"), &grandchild);
    write_lines(&dir.join("b-child.jsonl"), &child);
    write_lines(&dir.join("c-parent.jsonl"), &parent);
    let (v, code) = messages(&["--input", dir.to_str().unwrap()]);
    assert_eq!(code, Some(0), "{}", v["coverage"]["limitations"]);
    let mut listed = texts(&v);
    listed.sort();
    assert_eq!(
        listed,
        [
            "Add the parser.",
            "Try the lenient one.",
            "Try the strict parser."
        ]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn since_is_exclusive_like_intakes_window_and_errors_leave_no_partial_json() {
    // A reader passes the time of the last message it handled: that message
    // is not listed again.
    let (v, _) = messages(&[
        "--input",
        "examples/claude.jsonl",
        "--since",
        "2026-09-30T09:02:00Z",
    ]);
    assert_eq!(
        texts(&v),
        ["Please run the existing local checks before finishing."]
    );
    assert_eq!(v["messages"][0]["id"], "u3");
    assert_eq!(v["coverage"]["earlier"], 2);
    let (v, _) = messages(&[
        "--input",
        "examples/claude.jsonl",
        "--since",
        "2026-09-30T09:01:59.999Z",
    ]);
    assert_eq!(texts(&v).len(), 2);

    // A run that fails before its first message writes nothing to stdout.
    let out = cli(&[
        "messages",
        "--json",
        "--input",
        "examples/claude.jsonl",
        "--session",
        "missing",
    ]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
}

/// A launch prompt as toimija composes it for `ohjaa run`: the launcher's
/// alerts, if any, then the fixed framing and the packet, then `Task:` with
/// the task, if any, then ohjaa's briefing, if any.
fn launch_prompt(alerts: bool, task: Option<&str>, briefing: Option<&str>) -> String {
    let mut prompt = String::from(
        "Your toimija session packet is below. It is your workset contract: work from it, \
         and declare any expansion (`toimija intent \"<why>\" --scope <path>`) before reading \
         outside it.\nLive packet (re-read after HEAD changes): /demo/widget/.toimija/current.md\n\n\
         # Toimija Context\n- branch: main\n- dirty: false",
    );
    prompt.push('\n');
    if let Some(task) = task {
        prompt.push_str(&format!("\nTask: {task}\n"));
    }
    if let Some(briefing) = briefing {
        prompt.push_str(&format!("\n{briefing}\n"));
    }
    if alerts {
        prompt.insert_str(
            0,
            "## Before anything else (from the launcher)\nThe gate on main is unproven.\n\n",
        );
    }
    prompt
}

/// ohjaa's briefing: its parts joined by a newline, each opening as ohjaa
/// writes it.
fn ohjaa_briefing(knowledge: bool) -> String {
    let mut parts = Vec::new();
    if knowledge {
        parts.push(
            "Knowledge (ohjaa, knowledge-node.v1): what the people you work for know and\n\
             have decided, as of the date on each entry. Follow it.\n\n\
             Ours: decided by the team, binding everywhere:\n- [rule] Rust only.\n"
                .to_owned(),
        );
    }
    parts.push(format!(
        "How this session works (ohjaa):\nIntent: demo.\nIf no concrete task is assigned, \
         acknowledge and wait.\n{}",
        "1. Before your first change, read back what you know.\n".repeat(80)
    ));
    parts.push(
        "System perimeter (derived by ohjaa at launch; re-derive with\n`ohjaa system`, \
         session observations via `ohjaa fleet`):\n\nRepositories:\n- widget — demo\n"
            .to_owned(),
    );
    parts.join("\n")
}

#[test]
fn a_launch_task_is_what_the_person_typed_without_the_briefing() {
    let briefing = ohjaa_briefing(true);
    let prompts = [
        // The briefing alone, with no task or an empty one.
        launch_prompt(false, None, Some(&briefing)),
        launch_prompt(false, Some(""), Some(&briefing)),
        launch_prompt(false, None, None),
        // A short task, alone and before a long briefing.
        launch_prompt(false, Some("fix the parser"), None),
        launch_prompt(false, Some("tidy the docs"), Some(&briefing)),
        // A task of several paragraphs keeps them, up to the briefing.
        launch_prompt(
            false,
            Some("Rename the parser.\n\nKeep the old name as an alias."),
            Some(&ohjaa_briefing(false)),
        ),
        // The launcher's alerts come before the framing.
        launch_prompt(true, Some("check the gate"), Some(&briefing)),
        // A briefing with no sentinel can be the task line itself: alone, or
        // after the typed task and a blank line.
        launch_prompt(false, Some(&briefing), None),
        launch_prompt(false, Some(&format!("ship it\n\n{briefing}")), None),
    ];
    let v = launches("launch-tasks.jsonl", &prompts);
    assert_eq!(
        texts(&v),
        [
            "fix the parser",
            "tidy the docs",
            "Rename the parser.\n\nKeep the old name as an alias.",
            "check the gate",
            "ship it"
        ]
    );
    assert!(v["messages"]
        .as_array()
        .unwrap()
        .iter()
        .all(|m| m["kind"] == "task"));
    assert_eq!(excluded(&v)["harness_prompt"], 4);
}

#[test]
fn a_launch_prompt_in_a_workspace_counts_only_its_task() {
    // toimija's prompt for a session launched in a folder that holds
    // repositories: its packet, then the task a person typed, if any.
    let workspace = |task: &str| {
        format!(
            "You are in a toimija session in a workspace, a folder that holds repositories (/demo). \
             It is not a Git repository, so the packet below is the workspace's.\n\n\
             # Toimija Workspace\n- folder: /demo\n{task}"
        )
    };
    let v = launches(
        "workspace-launch.jsonl",
        &[
            workspace(""),
            workspace("\nTask: Compare the two parsers.\n"),
            workspace(&format!(
                "\nTask: Tidy the docs.\n\n{}\n",
                ohjaa_briefing(false)
            )),
        ],
    );
    assert_eq!(texts(&v), ["Compare the two parsers.", "Tidy the docs."]);
    assert!(v["messages"]
        .as_array()
        .unwrap()
        .iter()
        .all(|m| m["kind"] == "task"));
    assert_eq!(excluded(&v)["harness_prompt"], 1);
}

#[test]
fn every_opening_of_an_older_briefing_ends_the_task() {
    // Before its sentinel, ohjaa's briefing was known only by how each of
    // its parts opens. Each opening, after a blank line, ends the task.
    let openings = [
        "FLAG: main of acme/widget is unproven.",
        "Validation here (sykli's word, asked at launch; demo):",
        "STILL RUNNING: session oh-demo-1",
        "ORPHANED: session oh-demo-2",
        "WARNING from oh-demo-3",
        "Knowledge (ohjaa, knowledge-node.v1): what the people you work for know.",
        "Last session here (oh-demo-4):",
        "How this session works (ohjaa):\nIntent: demo.",
        "Sessions in the other worktrees of this clone at launch: none",
        "System perimeter (derived by ohjaa at launch; demo):",
        // ohjaa renamed these two on 2026-12-02; transcripts keep both.
        "Sessions in the other worktrees of this clone when asked (toimija liveness): none",
        "System perimeter (derived by ohjaa when asked; demo):",
    ];
    let tasks: Vec<String> = (0..openings.len()).map(|i| format!("task {i}")).collect();
    let prompts: Vec<String> = openings
        .iter()
        .zip(&tasks)
        .map(|(part, task)| launch_prompt(false, Some(task), Some(part)))
        .collect();
    let v = launches("older-briefings.jsonl", &prompts);
    assert_eq!(texts(&v), tasks);
}

/// The legacy briefing sentinel: the opener no current ohjaa emits
/// (WP-12-V, the owner's OQ-4 answer — ohjaa writes `<!-- ohjaa:knowledge
/// begin…` block markers instead, pinned below). Still read as legacy
/// dual-read, so a transcript written against it keeps its task cut; a
/// line of any version of it ends the task.
const OHJAA_BRIEFING_SENTINEL: &str = "<!-- ohjaa-briefing v1 -->";

/// ohjaa's briefing with its sentinel: the sentinel line, the
/// unproven branch flag, then the other parts, all joined by a newline.
fn ohjaa_briefing_v1() -> String {
    [
        OHJAA_BRIEFING_SENTINEL.to_owned(),
        "FLAG: main of acme/widget is unproven since 1111111 (2 commits: ? 0000000, ✗ \
         1111111; origin/main as of a fetch at 2026-10-13 09:12 UTC). Start by running \
         `ohjaa gate` on main and fix forward what fails."
            .to_owned(),
        ohjaa_briefing(true),
    ]
    .join("\n")
}

/// `vessa messages --json` over one Claude transcript holding each prompt as
/// a person's turn, each answered.
fn launches(name: &str, prompts: &[String]) -> Value {
    let rows: Vec<Value> = prompts
        .iter()
        .enumerate()
        .flat_map(|(i, prompt)| {
            [
                claude_user(&format!("l{i}"), i as u32 * 2, prompt.clone().into()),
                claude_reply(&format!("a{i}"), i as u32 * 2, "Ready."),
            ]
        })
        .collect();
    let path = transcript(name, &rows);
    let (v, code) = messages(&["--input", path.to_str().unwrap()]);
    assert_eq!(code, Some(0));
    std::fs::remove_file(path).unwrap();
    v
}

#[test]
fn a_launch_task_ends_at_ohjaas_briefing_sentinel() {
    let briefing = ohjaa_briefing_v1();
    let v = launches(
        "sentinel-tasks.jsonl",
        &[
            // A task, then the briefing: the sentinel ends it, and neither it
            // nor the flag after it is the person's.
            launch_prompt(false, Some("tidy the docs"), Some(&briefing)),
            launch_prompt(true, Some("check the gate"), Some(&briefing)),
            // With the sentinel there, a task that opens as a part of the
            // briefing does is still typed.
            launch_prompt(false, Some("FLAG: what does it mean?"), Some(&briefing)),
            // A briefing of the sentinel line alone ends the prompt.
            launch_prompt(false, Some("fix the lexer"), Some(OHJAA_BRIEFING_SENTINEL)),
            // The briefing with no task, or an empty one, is harness text.
            launch_prompt(false, None, Some(&briefing)),
            launch_prompt(false, Some(""), Some(&briefing)),
            // A briefing with no sentinel is still cut at its first part.
            launch_prompt(false, Some("ship it"), Some(&ohjaa_briefing(true))),
        ],
    );
    assert_eq!(
        texts(&v),
        [
            "tidy the docs",
            "check the gate",
            "FLAG: what does it mean?",
            "fix the lexer",
            "ship it"
        ]
    );
    assert!(v["messages"]
        .as_array()
        .unwrap()
        .iter()
        .all(|m| m["kind"] == "task"));
    assert_eq!(excluded(&v)["harness_prompt"], 2);
}

#[test]
fn any_ohjaa_briefing_sentinel_line_ends_the_task() {
    // ohjaa's own line, then lines another version or another writer could
    // give: each ends the task, and none of the briefing is the person's.
    let lines = [
        OHJAA_BRIEFING_SENTINEL,
        "<!-- ohjaa-briefing v2 -->",
        "  <!-- ohjaa-briefing v1 -->",
        "<!-- ohjaa-briefing v1 --> ",
        "<!-- ohjaa-briefing v1 -->\r",
    ];
    // A plain task, and one with a paragraph of its own that opens as a part
    // of ohjaa's briefing does, which the sentences alone would cut short.
    let tasks = [
        "tidy the docs",
        "Quote the launch's warning in the notes:\n\nFLAG: main is unproven.",
    ];
    let prompts: Vec<String> = lines
        .iter()
        .flat_map(|line| {
            let briefing = ohjaa_briefing_v1().replacen(OHJAA_BRIEFING_SENTINEL, line, 1);
            tasks.map(|task| launch_prompt(false, Some(task), Some(&briefing)))
        })
        .collect();
    let v = launches("sentinel-lines.jsonl", &prompts);
    assert_eq!(texts(&v), tasks.repeat(lines.len()));
    assert!(v["messages"]
        .as_array()
        .unwrap()
        .iter()
        .all(|m| m["kind"] == "task"));
}

#[test]
fn only_the_first_whole_sentinel_line_ends_the_task() {
    // A sentinel quoted again later in the briefing does not move the end.
    let quoted = format!(
        "{}\nThe briefing opens with:\n{OHJAA_BRIEFING_SENTINEL}\n",
        ohjaa_briefing_v1()
    );
    // A sentinel inside a line of the task, at its start or at its end, is
    // the person's words, not the briefing.
    let task = "Explain the launch's first line:\n\
                ohjaa writes <!-- ohjaa-briefing v1 -->\n\
                <!-- ohjaa-briefing v1 --> is where its words begin.";
    let v = launches(
        "sentinel-first.jsonl",
        &[
            launch_prompt(false, Some("tidy the docs"), Some(&quoted)),
            launch_prompt(false, Some(task), Some(&ohjaa_briefing_v1())),
        ],
    );
    assert_eq!(texts(&v), ["tidy the docs", task]);
}

/// ohjaa's own begin lines, verbatim from ohjaa src/knowledge.rs
/// (BLOCK_BEGIN at :1212, INSTRUCTIONS_BEGIN at :1218): what `brief
/// --write` and `ohjaa apply` write to open a block they own, both
/// opening BLOCK_PREFIX (`<!-- ohjaa:knowledge begin`). WP-12-V pins
/// vessa's sentinel matching against these real strings (the owner's
/// OQ-4 answer: vessa follows ohjaa's actual markers).
const OHJAA_BLOCK_BEGIN: &str = "<!-- ohjaa:knowledge begin: generated by `ohjaa brief --write`; edit the nodes, not this block -->";
const OHJAA_INSTRUCTIONS_BEGIN: &str = "<!-- ohjaa:knowledge begin: mine and machine, written by `ohjaa apply` and after each decision, removed by `ohjaa apply --undo`; edit the nodes (`ohjaa list`), not this block -->";

#[test]
fn a_launch_task_ends_at_ohjaas_own_knowledge_block_markers() {
    // The markers ohjaa actually writes end the task: what follows them
    // is ohjaa's, not the person's, whatever the marker's own words.
    let prompts: Vec<String> = [OHJAA_BLOCK_BEGIN, OHJAA_INSTRUCTIONS_BEGIN]
        .iter()
        .flat_map(|marker| {
            let briefing = format!("{marker}\n{}", ohjaa_briefing(true));
            [
                launch_prompt(false, Some("tidy the docs"), Some(&briefing)),
                // A task that opens as a part of the briefing does is
                // still typed, the marker being there.
                launch_prompt(false, Some("FLAG: what does it mean?"), Some(&briefing)),
                // The marker line with no task is harness text.
                launch_prompt(false, None, Some(&briefing)),
            ]
        })
        .collect();
    let v = launches("knowledge-marker-tasks.jsonl", &prompts);
    assert_eq!(
        texts(&v),
        ["tidy the docs", "FLAG: what does it mean?"].repeat(2)
    );
    assert!(v["messages"]
        .as_array()
        .unwrap()
        .iter()
        .all(|m| m["kind"] == "task"));
    assert_eq!(excluded(&v)["harness_prompt"], 2);
}

#[test]
fn only_the_first_whole_knowledge_marker_line_ends_the_task() {
    // A marker quoted again later in the briefing does not move the end.
    let quoted = format!(
        "{OHJAA_BLOCK_BEGIN}\nThe briefing opens with:\n{OHJAA_INSTRUCTIONS_BEGIN}\n{}",
        ohjaa_briefing(false)
    );
    // A marker inside a line of the task, at its start or with words
    // after its close, is the person's words, not the briefing.
    let task = format!(
        "Explain the launch's first line:\nohjaa writes {OHJAA_BLOCK_BEGIN}\n{OHJAA_INSTRUCTIONS_BEGIN} is where its words begin."
    );
    let briefing = format!("{OHJAA_BLOCK_BEGIN}\n{}", ohjaa_briefing(false));
    let v = launches(
        "knowledge-marker-first.jsonl",
        &[
            launch_prompt(false, Some("tidy the docs"), Some(&quoted)),
            launch_prompt(false, Some(&task), Some(&briefing)),
        ],
    );
    assert_eq!(texts(&v), ["tidy the docs", task.as_str()]);
}

// ---- secrets ----------------------------------------------------------------

/// Secret-shaped strings, put together at run time so that none sits in the
/// source for a scanner to find. None is a real credential.
fn fake(parts: &[&str]) -> String {
    parts.concat()
}
/// An id and a secret joined by a dot, in the shape Z.ai issues its keys:
/// `<32 hex>.<16 letters and digits>`.
fn fake_zai() -> String {
    fake(&[
        "3f9a1c0b7e2d4f6a",
        "8b1c3d5e7f9a0b2c",
        ".",
        "Xk9Qm2Lp7RtA4nWz",
    ])
}
fn fake_github() -> String {
    fake(&["gh", "p_", "Ab3dE5gH7jK9mN1pQ3sT5vW7yZ9bC1dF3hJ5"])
}
fn fake_anthropic() -> String {
    fake(&[
        "s",
        "k-ant-api03-",
        "Ab3dE5gH7jK9mN1pQ3sT5vW7yZ9bC1dF3hJ5kL7",
    ])
}
/// A signed evidence token: an evidence export's JSON in hex (`7b22` is `{"`), a dot, and a 64-byte signature in
/// hex. Evidence, not a secret.
fn evidence_token() -> String {
    let export = r#"{"anomalies":[],"effects":[],"evidence":[],"exported_at":1793000000500,"lease_generation":1,"operation_id":"op-demo","results":[],"status":"active","version":1}"#;
    let payload: String = export.bytes().map(|b| format!("{b:02x}")).collect();
    format!("{payload}.{}", "5e0f".repeat(32))
}

#[test]
fn messages_redact_secret_looking_tokens_by_default() {
    let (zai, github, anthropic) = (fake_zai(), fake_github(), fake_anthropic());
    let evidence = evidence_token();
    // The access key id AWS's own documentation uses: no secret.
    let example = "AKIAIOSFODNN7EXAMPLE";
    let path = transcript(
        "secrets.jsonl",
        &[
            claude_user(
                "u1",
                0,
                format!("Use {zai} for the model, and {github}.").into(),
            ),
            claude_reply(
                "a1",
                0,
                &format!("Set ANTHROPIC_API_KEY={anthropic} and retry."),
            ),
            claude_user(
                "u2",
                1,
                format!("The evidence is {evidence}; the docs use {example}.").into(),
            ),
        ],
    );
    let input = path.to_str().unwrap();
    let (v, code) = messages(&["--input", input]);
    assert_eq!(code, Some(0));
    assert_eq!(v["schema"], "vessa-messages.v1");
    let kept = format!("The evidence is {evidence}; the docs use {example}.");
    assert_eq!(
        texts(&v),
        [
            "Use [redacted] for the model, and [redacted].",
            kept.as_str()
        ]
    );
    assert_eq!(
        v["messages"][1]["reply"]["text"],
        "Set ANTHROPIC_API_KEY=[redacted] and retry."
    );
    assert_eq!(v["redacted"], 3);
    assert_eq!(
        v["redacted_by_rule"],
        serde_json::json!({"anthropic":1,"github":1,"id_and_secret":1})
    );
    let document = v.to_string();
    for secret in [&zai, &github, &anthropic] {
        assert!(!document.contains(secret.as_str()), "{document}");
    }

    // The plain form prints a message's words, scrubbed, and says on stderr
    // how many tokens it redacted.
    let out = cli(&["messages", "--input", input]);
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8(out.stdout).unwrap();
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(
        stdout.contains("\n  Use [redacted] for the model, and [redacted].\n"),
        "{stdout}"
    );
    assert!(stdout.contains(&kept), "{stdout}");
    for secret in [&zai, &github, &anthropic] {
        assert!(!stdout.contains(secret.as_str()), "{stdout}");
        assert!(!stderr.contains(secret.as_str()), "{stderr}");
    }
    assert_eq!(
        stderr,
        "vessa: 2 secret-looking tokens redacted (github 1, id_and_secret 1)\n"
    );
    // Nothing to redact, nothing said.
    let out = cli(&["messages", "--input", "examples/claude.jsonl"]);
    assert_eq!(String::from_utf8(out.stderr).unwrap(), "");
    let (v, _) = messages(&["--input", "examples/claude.jsonl"]);
    assert_eq!(v["redacted"], 0);
    assert_eq!(v["redacted_by_rule"], serde_json::json!({}));
    std::fs::remove_file(path).unwrap();
}

#[test]
fn text_paths_redact_secret_looking_fields_not_only_words() {
    // Third independent review, blocking: escape alone left a vendor key
    // embedded in a cwd printed raw by `sessions` and by the `messages`
    // header. The text forms now scrub each untrusted field as it is
    // printed; the JSON forms stay data-only per the documented owner
    // decision (tracked by the data-only JSON safeguard follow-up).
    let key = fake_github();
    let cwd = format!("/work/{key}");
    let row = |uuid: &str, minute: u32| {
        serde_json::json!({"type":"user","uuid":uuid,"sessionId":"claude-demo","cwd":cwd,
            "entrypoint":"cli","isSidechain":false,
            "timestamp":format!("2026-09-30T09:{minute:02}:00Z"),
            "message":{"role":"user","content":"hi"}})
    };
    let path = transcript("fields.jsonl", &[row("u1", 0), row("u2", 1)]);
    let input = path.to_str().unwrap();

    // sessions: the cwd is redacted in the text form and the redaction said.
    let out = cli(&["sessions", "--input", input]);
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8(out.stdout).unwrap();
    let stderr = String::from_utf8(out.stderr).unwrap();
    // The scrub judges a path as one token run, so the whole cwd is
    // replaced — more redaction than a piece-wise cut, never less.
    assert!(stdout.contains("[redacted]"), "{stdout}");
    assert!(!stdout.contains(&key), "{stdout}");
    assert!(!stderr.contains(&key), "{stderr}");
    assert!(stderr.contains("redacted"), "{stderr}");

    // messages: the header's cwd is redacted too.
    let out = cli(&["messages", "--input", input]);
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8(out.stdout).unwrap();
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(stdout.contains("[redacted]"), "{stdout}");
    assert!(!stdout.contains(&key), "{stdout}");
    assert!(!stderr.contains(&key), "{stderr}");

    // --raw still prints as written, and says so.
    let out = cli(&["messages", "--raw", "--input", input]);
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8(out.stdout).unwrap();
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(stdout.contains(&cwd), "{stdout}");
    assert!(stderr.contains("--raw"), "{stderr}");
    std::fs::remove_file(path).unwrap();
}

#[test]
fn raw_prints_secrets_as_written_and_says_so() {
    let (zai, github) = (fake_zai(), fake_github());
    let said = format!("Use {zai} and {github}.");
    let path = transcript("raw.jsonl", &[claude_user("u1", 0, said.clone().into())]);
    let input = path.to_str().unwrap();
    let notice = "vessa: --raw: secret-looking tokens are printed as written, not redacted\n";
    let out = cli(&["messages", "--json", "--raw", "--input", input]);
    assert_eq!(out.status.code(), Some(0));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(texts(&v), [said.as_str()]);
    assert!(v["redacted"].is_null());
    assert!(v["redacted_by_rule"].is_null());
    assert_eq!(String::from_utf8(out.stderr).unwrap(), notice);
    let out = cli(&["messages", "--raw", "--input", input]);
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains(&format!("\n  {said}\n")), "{stdout}");
    assert_eq!(String::from_utf8(out.stderr).unwrap(), notice);
    // Nothing else turns the scrub off: no other command takes --raw.
    for command in ["sessions", "usage", "status", "receipt"] {
        let out = cli(&[command, "--raw", "--input", input]);
        assert_eq!(out.status.code(), Some(2), "{command}");
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn what_messages_says_of_its_sources_carries_no_secret() {
    // A source that cannot be read is said by its path, here one whose name
    // holds a key.
    let key = fake_github();
    let missing = temp(&format!("{key}.jsonl"));
    let (v, code) = messages(&[
        "--input",
        "examples/claude.jsonl",
        "--input",
        missing.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(4));
    let warning = v["warnings"][0].as_str().unwrap();
    assert!(warning.contains(REDACTED_TOKEN), "{warning}");
    assert!(!v.to_string().contains(&key));
    assert_eq!(v["redacted"], 1);
    let out = cli(&[
        "messages",
        "--input",
        "examples/claude.jsonl",
        "--input",
        missing.to_str().unwrap(),
    ]);
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(!stderr.contains(&key), "{stderr}");
    assert!(stderr.contains(REDACTED_TOKEN), "{stderr}");
    // Why exit is 4 is still the last line.
    assert!(
        stderr
            .lines()
            .last()
            .unwrap()
            .starts_with("vessa: partial message list (exit 4)"),
        "{stderr}"
    );
}

#[test]
fn leon_reports_json_usage_without_polluting_stdout() {
    let run = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_vessa"))
            .args(args)
            .output()
            .unwrap()
    };
    let out = run(&["not-a-command", "--json"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(error["code"], 2);
    assert_eq!(error["message"], "wrong usage");
    assert!(error["cause"].as_str().unwrap().contains("not-a-command"));
    assert_eq!(error.as_object().unwrap().len(), 3);
    let help = run(&["--help"]);
    assert!(String::from_utf8(help.stdout)
        .unwrap()
        .contains("Exit codes: 0 done; 1 failed; 2 wrong usage; 3 refused; 4 partial; 75 busy."));
}

const REDACTED_TOKEN: &str = "[redacted]";

#[test]
fn linked_records_never_export_their_contents() {
    let path = temp("linked.json");
    let key = fake_github();
    let data = serde_json::json!({"schema":"ohjaa-sessions.v1","sessions":[{"id":"linked","intent":key,"usage":[{"agent":"pi","session_id":"pi-demo","entries":[{"input_tokens":88}]}]}],"unreadable":[key]});
    std::fs::write(&path, data.to_string()).unwrap();
    let out = cli(&[
        "sessions",
        "--json",
        "--input",
        "examples/pi.jsonl",
        "--input",
        path.to_str().unwrap(),
    ]);
    assert_eq!(out.status.code(), Some(4));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        v["sessions"][0]["ohjaa"],
        serde_json::json!([{"id":"linked"}])
    );
    assert!(!v.to_string().contains(&key));
    assert!(!String::from_utf8_lossy(&out.stderr).contains(&key));
    std::fs::remove_file(path).unwrap();
}
fn at_second(mut row: Value, n: u32) -> Value {
    row["timestamp"] = format!(
        "2026-09-30T{:02}:{:02}:{:02}Z",
        9 + n / 3600,
        n / 60 % 60,
        n % 60
    )
    .into();
    row
}

#[test]
fn a_reply_cut_through_a_secret_prints_no_part_of_it() {
    // A reply travels as its last 600 characters. Wherever that cut falls,
    // in a key or in the word that names one, no part of the secret is
    // printed: the whole turn is scrubbed before it is cut, and the kept
    // tail never starts inside a token or a [redacted].
    let value = "Ab3dE5gH7jK9mN1pQ3sT5vW7".to_owned();
    let cases = [
        (fake_zai(), fake_zai()),
        (fake_github(), fake_github()),
        (format!("api_key={value}"), value),
    ];
    let pad = " and the reply goes on".repeat(30);
    // From a cut before the prefix to one after what is said, every offset.
    let lengths = |said: &str| (600 - said.len() - 10)..=600;
    let mut rows = Vec::new();
    let mut n = 0;
    for (said, _) in &cases {
        for rest in lengths(said) {
            n += 1;
            let reply = format!("Set it to {said}{}", &pad[..rest]);
            rows.push(at_second(claude_reply(&format!("a{n}"), 0, &reply), n));
            n += 1;
            let next = claude_user(&format!("u{n}"), 0, format!("Next {n}.").into());
            rows.push(at_second(next, n));
        }
    }
    let path = transcript("cut-replies.jsonl", &rows);
    let (v, code) = messages(&["--input", path.to_str().unwrap()]);
    assert_eq!(code, Some(0));
    let replies: Vec<&str> = v["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["reply"]["text"].as_str().unwrap())
        .collect();
    assert_eq!(replies.len(), rows.len() / 2);
    let mut replies = replies.into_iter();
    let mut held = 0;
    for (said, secret) in &cases {
        let mut whole = 0;
        for rest in lengths(said) {
            let reply = replies.next().unwrap();
            assert!(reply.chars().count() <= 600, "{rest}: {reply}");
            for piece in secret.as_bytes().windows(6) {
                let piece = std::str::from_utf8(piece).unwrap();
                assert!(!reply.contains(piece), "{rest}: {reply}");
            }
            let markers = reply.matches("[redacted]").count();
            assert_eq!(reply.matches("redacted").count(), markers, "{reply}");
            whole += markers;
        }
        assert!(whole > 0, "{said}");
        held += whole;
    }
    // What is counted is what the kept tails hold.
    assert_eq!(v["redacted"], held);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_key_split_by_a_character_a_terminal_hides_is_not_printed_joined() {
    let key = fake_github();
    let (a, b) = key.split_at(20);
    let path = transcript(
        "hidden-split.jsonl",
        &[
            claude_user("u1", 0, format!("use {a}\u{7}{b} now").into()),
            claude_user("u2", 1, format!("then {a}\u{202E}{b}").into()),
        ],
    );
    let input = path.to_str().unwrap();
    let out = cli(&["messages", "--input", input]);
    let stdout = String::from_utf8(out.stdout).unwrap();
    for piece in [key.as_str(), a, b] {
        assert!(!stdout.contains(piece), "{stdout}");
    }
    assert!(stdout.contains("\n  use [redacted] now\n"), "{stdout}");
    assert!(stdout.contains("\n  then [redacted]\n"), "{stdout}");
    let (v, _) = messages(&["--input", input]);
    assert_eq!(texts(&v), ["use [redacted] now", "then [redacted]"]);
    assert_eq!(v["redacted"], 2);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn an_error_vessa_prints_carries_no_secret() {
    let key = fake_github();
    for command in ["sessions", "messages"] {
        let out = cli(&[
            command,
            "--input",
            "examples/claude.jsonl",
            "--session",
            &key,
        ]);
        assert_eq!(out.status.code(), Some(1), "{command}");
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert!(!stderr.contains(&key), "{command}: {stderr}");
        assert!(
            stderr.contains("native session [redacted] not found"),
            "{command}: {stderr}"
        );
    }
    // --raw prints what messages reads as written, its errors too.
    let out = cli(&[
        "messages",
        "--raw",
        "--input",
        "examples/claude.jsonl",
        "--session",
        &key,
    ]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(
        stderr.contains(&format!("native session {key} not found")),
        "{stderr}"
    );
}

/// WP-00 finding V1 companion pin, for the ratified D-07 id grammar: legitimate
/// session ids — an ordinary one, and a Claude Code subagent's compound
/// `<session>/<agentId>` that vessa itself writes — must keep flowing
/// through the listings as they are, unredacted and unrejected, so a future
/// grammar does not refuse them. Synthetic fixtures only; both id shapes
/// are ones vessa currently accepts and writes.
#[test]
fn legitimate_ordinary_and_compound_session_ids_are_listed_as_they_are() {
    let dir = temp("v1-legitimate-ids");
    std::fs::create_dir_all(&dir).unwrap();
    // An ordinary session id, UUID-shaped as Claude Code writes them.
    let ordinary = "a1b2c3d4-5e6f-7a8b-9c0d-1e2f3a4b5c6d";
    // A Claude Code subagent: its session's id and its own agentId; vessa
    // names the subagent `<session>/<agentId>`.
    let session = "b2c3d4e5-6f7a-8b9c-0d1e-2f3a4b5c6d7e";
    let agent = "9f86d081884c7d659a2feaa0c55ad015";
    let compound = format!("{session}/{agent}");
    let reply = |uuid: &str, sid: &str, extra: Value| {
        let mut row = serde_json::json!({"type":"assistant","uuid":uuid,"requestId":format!("req-{uuid}"),
            "sessionId":sid,"cwd":"/demo/widget","timestamp":"2026-09-30T09:00:30Z",
            "message":{"id":format!("msg-{uuid}"),"role":"assistant","model":"demo-model",
                "content":[{"type":"text","text":"Done."}],
                "usage":{"input_tokens":1,"output_tokens":1}}});
        if let Value::Object(extra) = extra {
            row.as_object_mut().unwrap().extend(extra);
        }
        row
    };
    write_lines(
        &dir.join("ordinary.jsonl"),
        &[
            serde_json::json!({"type":"user","uuid":"u1","sessionId":ordinary,"cwd":"/demo/widget",
                "entrypoint":"cli","isSidechain":false,"timestamp":"2026-09-30T09:00:00Z",
                "message":{"role":"user","content":"Run the checks."}}),
            reply("a1", ordinary, Value::Null),
        ],
    );
    let subagents = dir.join(session).join("subagents");
    std::fs::create_dir_all(&subagents).unwrap();
    write_lines(
        &subagents.join(format!("agent-{agent}.jsonl")),
        &[
            serde_json::json!({"type":"user","uuid":"u2","sessionId":session,"agentId":agent,
                "isSidechain":true,"isMeta":true,"cwd":"/demo/widget","entrypoint":"cli",
                "timestamp":"2026-09-30T09:01:00Z","origin":{"kind":"human"},
                "message":{"role":"user","content":"Count the tests."}}),
            reply(
                "a2",
                session,
                serde_json::json!({"agentId":agent,"isSidechain":true}),
            ),
        ],
    );
    write_lines(
        &dir.join(format!("{session}.jsonl")),
        &[
            serde_json::json!({"type":"user","uuid":"u3","sessionId":session,"cwd":"/demo/widget",
                "entrypoint":"cli","isSidechain":false,"timestamp":"2026-09-30T09:02:00Z",
                "message":{"role":"user","content":"Delegate it."}}),
            reply("a3", session, Value::Null),
        ],
    );
    // The sessions listing holds both ids as they are.
    let out = cli(&["sessions", "--input", dir.to_str().unwrap(), "--json"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let listed: Value = serde_json::from_slice(&out.stdout).unwrap();
    let ids: Vec<&str> = listed["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap())
        .collect();
    assert!(ids.contains(&ordinary), "{ids:?}");
    assert!(ids.contains(&compound.as_str()), "{ids:?}");
    assert!(listed["warnings"].as_array().unwrap().is_empty());
    // What a person typed carries the same ids, the subagent's compound
    // with its session as parent.
    let (v, code) = messages(&["--input", dir.to_str().unwrap()]);
    assert_eq!(code, Some(0), "{v}");
    let by_text = |text: &str| {
        v["messages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["text"] == text)
            .unwrap_or_else(|| panic!("no message {text:?} in {v}"))
    };
    assert_eq!(by_text("Run the checks.")["session"], ordinary);
    assert_eq!(by_text("Delegate it.")["session"], session);
    let sent = by_text("Count the tests.");
    assert_eq!(sent["session"], compound.as_str());
    assert_eq!(sent["parent"], session);
    // Nothing secret-looking in these ids was scrubbed out of the listings.
    let printed = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&cli(&["messages", "--input", dir.to_str().unwrap()]).stdout)
    );
    assert!(!printed.contains("[redacted]"), "{printed}");
    std::fs::remove_dir_all(dir).unwrap();
}

/// CUR-007 (WP-10): a global selector that line, collect and digest do not
/// honor is refused with a usage error, never silently ignored; `--input`
/// stays honored, as it names the transcripts to read.
#[test]
fn selectors_that_do_not_apply_are_refused_with_usage_exit_2() {
    for args in [
        &["digest", "--agent", "claude"][..],
        &["digest", "--session", "abc"][..],
        &["collect", "--agent", "claude"][..],
        &["collect", "--session", "abc"][..],
        &["line", "--agent", "claude"][..],
        &["line", "--session", "abc"][..],
    ] {
        let out = cli(args);
        assert_eq!(
            out.status.code(),
            Some(2),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            err.contains("do not apply"),
            "{args:?}: the refusal says why: {err}"
        );
    }
}
