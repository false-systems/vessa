//! `vessa hook` and `vessa messages --commit` against real git: clones with
//! commits at set times, and synthetic sessions of every agent vessa reads,
//! active before or after a commit's parent, inside or outside the clone.

mod support;

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A folder of clones, with git reading no configuration of this machine's.
struct World {
    root: PathBuf,
}

impl World {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "vessa-hook-{}-{}-{name}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        std::fs::write(root.join("gitconfig"), "[init]\n\tdefaultBranch = main\n").unwrap();
        World { root }
    }

    fn command(&self, program: &str, dir: &Path) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", self.root.join("gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1");
        for name in [
            "TOIMIJA_WORK_ID",
            "TOIMIJA_SESSION",
            "TOIMIJA_WORK_STARTED_ID",
            "TOIMIJA_REPO_ROOT",
            "TOIMIJA_STATE_DIR",
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "GIT_COMMON_DIR",
            "GIT_OBJECT_DIRECTORY",
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
            "XDG_DATA_HOME",
            // The shadow gate is set explicitly by the tests that need it;
            // every other test pins the default-off path (X-2).
            "VESSA_ENVELOPES",
        ] {
            command.env_remove(name);
        }
        command
    }

    /// git in `dir`, its commits made at `at` (UTC, on the fixtures' day).
    fn git_at(&self, dir: &Path, at: &str, args: &[&str]) -> Output {
        let date = format!("2026-10-01T{at}Z");
        self.command("git", dir)
            .env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date)
            .args(args)
            .output()
            .unwrap()
    }

    fn git(&self, dir: &Path, args: &[&str]) -> String {
        let out = self.git_at(dir, "10:00:00", args);
        assert!(
            out.status.success(),
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    /// A clone whose one commit was made at 10:00.
    fn clone(&self, name: &str) -> PathBuf {
        let dir = self.root.join(name);
        self.git(&self.root, &["init", "-q", name]);
        self.git(&dir, &["config", "user.name", "Ada Lovelace"]);
        self.git(&dir, &["config", "user.email", "ada@example.org"]);
        std::fs::write(dir.join("README.md"), "# Widget\n").unwrap();
        self.git(&dir, &["add", "README.md"]);
        self.git(&dir, &["commit", "-q", "-m", "initial"]);
        dir
    }

    fn vessa(&self, dir: &Path, args: &[&str]) -> Output {
        self.command(env!("CARGO_BIN_EXE_vessa"), dir)
            .args(args)
            .output()
            .unwrap()
    }

    /// A folder of session files, each given as its name and lines.
    fn sessions(&self, dir: &str, files: &[(&str, String)]) -> PathBuf {
        let folder = self.root.join(dir);
        std::fs::create_dir_all(&folder).unwrap();
        for (name, lines) in files {
            let path = folder.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, lines).unwrap();
        }
        folder
    }

    /// `hook prepare-commit-msg` on `message`, written to a file in `dir`,
    /// reading the sessions in `folder`: the message after, and the output.
    fn prepare(
        &self,
        dir: &Path,
        folder: &Path,
        message: &str,
        source: &[&str],
    ) -> (String, Output) {
        self.prepare_env(dir, folder, message, source, &[])
    }

    /// `prepare` with environment pairs set for the run, as a commit made
    /// inside a named toimija operation has them.
    fn prepare_env(
        &self,
        dir: &Path,
        folder: &Path,
        message: &str,
        source: &[&str],
        env: &[(&str, &str)],
    ) -> (String, Output) {
        let file = self.root.join("COMMIT_EDITMSG");
        std::fs::write(&file, message).unwrap();
        let mut args = vec![
            "--input",
            text(folder),
            "hook",
            "prepare-commit-msg",
            text(&file),
        ];
        args.extend(source);
        let mut command = self.command(env!("CARGO_BIN_EXE_vessa"), dir);
        command.args(&args);
        for (name, value) in env {
            command.env(name, value);
        }
        let out = command.output().unwrap();
        (std::fs::read_to_string(&file).unwrap(), out)
    }

    /// A toimija session marker under `state`, as toimija writes it:
    /// `.toimija/sessions/<id>/session.json`, recording the agent's argv.
    fn marker(&self, state: &Path, id: &str, argv: &[&str]) {
        let dir = state.join(".toimija/sessions").join(id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("session.json"),
            json!({"id": id, "agent": argv}).to_string(),
        )
        .unwrap();
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// `HH:MM:SS` on the fixtures' day, 2026-10-01, in UTC.
fn at(time: &str) -> String {
    format!("2026-10-01T{time}Z")
}

fn millis(time: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(&at(time))
        .unwrap()
        .timestamp_millis()
}

/// Half a minute after `time`, when an agent answers.
fn later(time: &str) -> String {
    let t =
        chrono::DateTime::parse_from_rfc3339(&at(time)).unwrap() + chrono::TimeDelta::seconds(30);
    t.to_utc().format("%H:%M:%S").to_string()
}

/// A Claude Code session started from `entrypoint` in `cwd`: at each time,
/// a person's message, and the agent's reply half a minute later.
fn claude_from(id: &str, entrypoint: &str, cwd: &Path, said: &[(&str, &str)]) -> String {
    let mut lines = String::new();
    for (n, (time, words)) in said.iter().enumerate() {
        let user = json!({"type":"user","uuid":format!("{id}-u{n}"),"sessionId":id,"cwd":text(cwd),
            "timestamp":at(time),"entrypoint":entrypoint,"isSidechain":false,
            "message":{"role":"user","content":words}});
        let reply = json!({"type":"assistant","uuid":format!("{id}-a{n}"),"requestId":format!("req_{id}_{n}"),
            "sessionId":id,"cwd":text(cwd),"timestamp":at(&later(time)),"isSidechain":false,
            "message":{"id":format!("msg_01{id}{n}"),"role":"assistant","model":"demo-model",
                "content":[{"type":"text","text":"Done."}],
                "usage":{"input_tokens":10,"output_tokens":5,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}});
        lines += &format!("{user}\n{reply}\n");
    }
    lines
}

fn claude(id: &str, cwd: &Path, said: &[(&str, &str)]) -> String {
    claude_from(id, "cli", cwd, said)
}

/// A Claude Code session in `cwd` that, at `time`, was asked to fix
/// something and edited `file`.
fn claude_edit(id: &str, cwd: &Path, time: &str, file: &Path) -> String {
    let user = json!({"type":"user","uuid":format!("{id}-u"),"sessionId":id,"cwd":text(cwd),
        "timestamp":at(time),"entrypoint":"cli","isSidechain":false,
        "message":{"role":"user","content":"Fix the heading."}});
    let call = json!({"type":"assistant","uuid":format!("{id}-a"),"requestId":format!("req_{id}"),
        "sessionId":id,"cwd":text(cwd),"timestamp":at(&later(time)),"isSidechain":false,
        "message":{"id":format!("msg_01{id}"),"role":"assistant","model":"demo-model",
            "content":[{"type":"tool_use","id":format!("toolu_{id}"),"name":"Edit","input":{"file_path":text(file)}}],
            "usage":{"input_tokens":10,"output_tokens":5,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}});
    format!("{user}\n{call}\n")
}

/// A Codex session in `cwd`, started at `start`, with a person's message at
/// `time`.
fn codex(id: &str, cwd: &Path, start: &str, time: &str, words: &str) -> String {
    let meta = json!({"timestamp":at(start),"type":"session_meta","payload":{"id":id,"cwd":text(cwd),
        "source":"cli","originator":"codex-tui","timestamp":at(start)}});
    let turn = json!({"type":"turn_context","payload":{"model":"demo-codex","cwd":text(cwd)}});
    let user = json!({"timestamp":at(time),"type":"response_item","payload":{"type":"message","role":"user",
        "content":[{"type":"input_text","text":words}]}});
    let reply = json!({"timestamp":at(&later(time)),"type":"response_item","payload":{"type":"message","role":"assistant",
        "content":[{"type":"output_text","text":"Done."}]}});
    format!("{meta}\n{turn}\n{user}\n{reply}\n")
}

/// A pi session in `cwd`, with a person's message at `time`.
fn pi(id: &str, cwd: &Path, time: &str, words: &str) -> String {
    let header = json!({"type":"session","version":3,"id":id,"timestamp":at(time),"cwd":text(cwd)});
    let user = json!({"type":"message","id":format!("{id}-1"),"timestamp":at(time),
        "message":{"role":"user","content":[{"type":"text","text":words}]}});
    let reply = json!({"type":"message","id":format!("{id}-2"),"timestamp":at(&later(time)),
        "message":{"role":"assistant","provider":"zai","model":"demo-glm","content":[{"type":"text","text":"Done."}],
            "usage":{"input":10,"output":5,"cacheRead":0,"cacheWrite":0}}});
    format!("{header}\n{user}\n{reply}\n")
}

/// A Vibe session `id` in `cwd`, with a person's message at `time` sealed in
/// a chunk and the agent's reply half a minute later in the journal: the
/// files of its session directory, as the unified store writes them, each
/// with its path relative to the store's folder.
fn vibe(id: &str, cwd: &Path, time: &str, words: &str) -> Vec<(String, String)> {
    let meta = json!({
        "session_id": id,
        "parent_session_id": null,
        "start_time": at(time),
        "end_time": at(&later(time)),
        "git_branch": null,
        "environment": {"working_directory": text(cwd)},
    });
    let listing = json!({"entry": {
        "identity": {"kind": "root", "session_id": id, "root_session_id": id,
            "parent_session_id": null, "depth": 0},
        "metadata": {"cwd": text(cwd)},
        "session": {"id": id, "parentSessionId": null, "rootSessionId": id,
            "createdAt": millis(time), "updatedAt": millis(&later(time))},
    }});
    let user = json!({"type": "message", "id": format!("rs-{id}-u"), "role": "user",
        "source": "turn_start", "content": [{"type": "text", "text": words}],
        "createdAt": millis(time), "sessionId": id});
    let reply = json!({"type": "message", "id": format!("as-{id}-a"), "role": "assistant",
        "content": [{"type": "text", "text": "Done."}],
        "createdAt": millis(&later(time)), "sessionId": id});
    let record = json!({
        "type": "projection_delta",
        "sequence": 1,
        "payload": {"delta": [{"op": "append_entry", "entry": reply}]},
        "previous_record_sha256": null,
        "record_sha256": "abc",
        "recovery_journal_record_version": 1,
    });
    let current = json!({
        "session_id": id,
        "snapshot_sequence": 1,
        "store_format": "mistral.vibe.unified-session-store/v1",
    });
    vec![
        (format!("{id}/CURRENT"), current.to_string()),
        (format!("{id}/meta.json"), meta.to_string()),
        (format!("{id}/listing-summary.json"), listing.to_string()),
        (format!("{id}/chunks/aaaa.json"), json!([user]).to_string()),
        (
            format!("{id}/journal/0000000000000001.jsonl"),
            format!("{record}\n"),
        ),
    ]
}

/// An opencode store at `db`: a session in `cwd` with a person's message at
/// `time` and its reply, and a subagent it started elsewhere a minute on.
fn opencode(db: &Path, cwd: &Path, elsewhere: &Path, time: &str, words: &str) {
    let user =
        |text: &str| json!({"text":text,"time":{"created":0},"files":[],"agents":[]}).to_string();
    let prompt = |text: &str| json!({"text":text,"time":{"created":0}}).to_string();
    let reply = json!({"agent":"build","content":[{"type":"text","text":"Done."}],
        "model":{"id":"demo","providerID":"demo"},"tokens":{"input":1,"output":1,"reasoning":0,"cache":{"read":0,"write":0}},
        "finish":"stop","time":{"created":0}})
    .to_string();
    let t = millis(time);
    support::store(
        db,
        support::LAYOUT,
        &[
            ("ses_widget", None, text(cwd), t),
            ("ses_child", Some("ses_widget"), text(elsewhere), t + 60_000),
        ],
        &[
            ("msg_1", "ses_widget", "user", 0, t, user(words)),
            (
                "msg_2",
                "ses_widget",
                "assistant",
                1,
                t + 30_000,
                reply.clone(),
            ),
            (
                "msg_3",
                "ses_child",
                "user",
                0,
                t + 60_000,
                prompt("Count the tests."),
            ),
            ("msg_4", "ses_child", "assistant", 1, t + 90_000, reply),
        ],
    );
}

fn trailers(message: &str) -> Vec<&str> {
    message
        .lines()
        .filter(|line| line.starts_with("Agent-Session:"))
        .collect()
}

#[test]
fn a_commit_points_to_each_session_of_this_clone_active_since_its_parent() {
    let world = World::new("points");
    let widget = world.clone("widget");
    std::fs::create_dir_all(widget.join("src")).unwrap();
    let side = world.root.join("widget-side");
    world.git(
        &widget,
        &["worktree", "add", "-q", "-b", "side", text(&side)],
    );
    let elsewhere = world.root.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let folder = world.sessions(
        "sessions",
        &[
            (
                "in-repo.jsonl",
                claude(
                    "in-repo",
                    &widget.join("src"),
                    &[
                        ("10:05:00", "Run the checks."),
                        ("10:20:00", "Then commit."),
                    ],
                ),
            ),
            (
                "in-side.jsonl",
                claude(
                    "in-side",
                    &side,
                    &[("10:10:00", "Look at the side branch.")],
                ),
            ),
            // Active only before the parent, at 10:00.
            (
                "before.jsonl",
                claude(
                    "before",
                    &widget,
                    &[("09:00:00", "Old."), ("09:30:00", "Older.")],
                ),
            ),
            // Active across it: only what came after counts.
            (
                "straddle.jsonl",
                claude(
                    "straddle",
                    &widget,
                    &[("09:50:00", "Before."), ("10:30:00", "After.")],
                ),
            ),
            (
                "outside.jsonl",
                claude("outside", &elsewhere, &[("10:15:00", "Elsewhere.")]),
            ),
            (
                "by-files.jsonl",
                claude_edit(
                    "by-files",
                    &elsewhere,
                    "10:25:00",
                    &widget.join("README.md"),
                ),
            ),
            // `claude -p`: active, with no message a person typed.
            (
                "headless.jsonl",
                claude_from("headless", "sdk-cli", &widget, &[("10:40:00", "Lint it.")]),
            ),
            (
                "codex.jsonl",
                codex(
                    "codex-widget",
                    &widget,
                    "10:17:00",
                    "10:18:00",
                    "Rename it.",
                ),
            ),
            (
                "pi.jsonl",
                pi("pi-widget", &widget, "10:16:00", "Explain it."),
            ),
            // Active after the parent, by what it holds, but last written
            // before it: never opened.
            (
                "stale.jsonl",
                claude("stale", &widget, &[("10:50:00", "Stale.")]),
            ),
        ],
    );
    opencode(
        &folder.join("opencode.db"),
        &widget,
        &elsewhere,
        "10:12:00",
        "Tidy the docs.",
    );
    let stale = std::fs::File::options()
        .write(true)
        .open(folder.join("stale.jsonl"))
        .unwrap();
    let parent = std::time::UNIX_EPOCH
        + std::time::Duration::from_millis(u64::try_from(millis("09:59:00")).unwrap());
    stale.set_modified(parent).unwrap();
    drop(stale);

    let started = std::time::Instant::now();
    let (message, out) = world.prepare(&widget, &folder, "Fix the widget.\n", &["message"]);
    let took = started.elapsed();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        message,
        "Fix the widget.\n\n\
         Agent-Session: claude by-files (1 message, 2026-10-01 10:25 UTC)\n\
         Agent-Session: claude headless (0 messages, 2026-10-01 10:40 UTC)\n\
         Agent-Session: claude in-repo (2 messages, 2026-10-01 10:05–10:20 UTC)\n\
         Agent-Session: claude in-side (1 message, 2026-10-01 10:10 UTC)\n\
         Agent-Session: claude straddle (1 message, 2026-10-01 10:30 UTC)\n\
         Agent-Session: codex codex-widget (1 message, 2026-10-01 10:17–10:18 UTC)\n\
         Agent-Session: opencode ses_widget (1 message, 2026-10-01 10:12–10:13 UTC)\n\
         Agent-Session: pi pi-widget (1 message, 2026-10-01 10:16 UTC)\n",
        "{}",
        stderr(&out)
    );
    assert!(
        stderr(&out).contains("vessa: this commit points to 8 agent sessions"),
        "{}",
        stderr(&out)
    );
    // Pointers only: no words, no path, no name.
    for line in trailers(&message) {
        for private in [text(&world.root), "Run the checks", "Ada", "widget-side"] {
            assert!(!line.contains(private), "{line}");
        }
    }
    assert!(took < std::time::Duration::from_secs(3), "{took:?}");

    // Run again, as on an amend or a rebase: nothing is added twice.
    let (again, out) = world.prepare(&widget, &folder, &message, &["message"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(again, message);
    assert!(!stderr(&out).contains("points to"), "{}", stderr(&out));
}

#[test]
fn an_untraced_committer_adds_no_pointer_when_the_operation_is_named() {
    let world = World::new("untraced-committer");
    let widget = world.clone("widget");
    let folder = world.sessions(
        "sessions",
        &[(
            "foreign.jsonl",
            claude("foreign", &widget, &[("10:05:00", "Fix the widget.")]),
        )],
    );
    // Non-vacuous: with no operation named, the window names the foreign
    // session, which is the attribution this test then prevents.
    let (message, out) = world.prepare(&widget, &folder, "Fix the widget.\n", &["message"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        trailers(&message),
        ["Agent-Session: claude foreign (1 message, 2026-10-01 10:05 UTC)"]
    );

    // The commit is made inside a toimija operation whose agent vessa does
    // not trace: no pointer, rather than the foreign session's. The marker
    // records a full argv, matched by the program's basename. Gemini has a
    // built-in profile but no trace facet, so it stays untraced.
    let state = world.root.join("state");
    world.marker(&state, "100-42", &["/usr/local/bin/gemini", "--resume"]);
    let (message, out) = world.prepare_env(
        &widget,
        &folder,
        "Fix the widget.\n",
        &["message"],
        &[
            ("TOIMIJA_SESSION", "100-42"),
            ("TOIMIJA_STATE_DIR", text(&state)),
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(message, "Fix the widget.\n");
    assert!(
        stderr(&out).contains("toimija session 100-42 by gemini, which vessa does not trace"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn a_traced_committer_keeps_the_window_pointers() {
    let world = World::new("traced-committer");
    let widget = world.clone("widget");
    let folder = world.sessions(
        "sessions",
        &[(
            "foreign.jsonl",
            claude("foreign", &widget, &[("10:05:00", "Fix the widget.")]),
        )],
    );
    // A commit inside an operation whose agent vessa traces, as one launched
    // by `toimija run` is, keeps the window rule: this changes nothing for
    // the sessions vessa reads.
    let state = world.root.join("state");
    world.marker(&state, "100-42", &["claude"]);
    let (message, out) = world.prepare_env(
        &widget,
        &folder,
        "Fix the widget.\n",
        &["message"],
        &[
            ("TOIMIJA_SESSION", "100-42"),
            ("TOIMIJA_STATE_DIR", text(&state)),
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        trailers(&message),
        ["Agent-Session: claude foreign (1 message, 2026-10-01 10:05 UTC)"]
    );
}

#[test]
fn a_vibe_session_active_in_the_window_is_pointed() {
    let world = World::new("vibe-window");
    let widget = world.clone("widget");
    // A Vibe session directory of the unified store, read through --input.
    let folder = world.root.join("sessions");
    std::fs::create_dir_all(&folder).unwrap();
    for (name, contents) in vibe("vibe-1", &widget, "10:05:00", "Fix the widget.") {
        let path = folder.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }
    let (message, out) = world.prepare(&widget, &folder, "Fix the widget.\n", &["message"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        trailers(&message),
        ["Agent-Session: vibe vibe-1 (1 message, 2026-10-01 10:05 UTC)"]
    );
}

#[test]
fn a_vibe_committer_keeps_the_window_pointers() {
    let world = World::new("vibe-committer");
    let widget = world.clone("widget");
    let folder = world.sessions(
        "sessions",
        &[(
            "foreign.jsonl",
            claude("foreign", &widget, &[("10:05:00", "Fix the widget.")]),
        )],
    );
    // A commit inside an operation whose agent vessa traces — vibe since its
    // importer shipped — keeps the window rule, as a claude operation does.
    let state = world.root.join("state");
    world.marker(&state, "100-42", &["vibe"]);
    let (message, out) = world.prepare_env(
        &widget,
        &folder,
        "Fix the widget.\n",
        &["message"],
        &[
            ("TOIMIJA_SESSION", "100-42"),
            ("TOIMIJA_STATE_DIR", text(&state)),
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        trailers(&message),
        ["Agent-Session: claude foreign (1 message, 2026-10-01 10:05 UTC)"]
    );
    assert!(
        !stderr(&out).contains("which vessa does not trace"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn an_unresolvable_operation_adds_no_pointer_rather_than_a_guess() {
    let world = World::new("unresolvable-operation");
    let widget = world.clone("widget");
    let folder = world.sessions(
        "sessions",
        &[(
            "foreign.jsonl",
            claude("foreign", &widget, &[("10:05:00", "Fix the widget.")]),
        )],
    );
    // The environment names an operation, but no marker of it exists: the
    // window would be a guess, so no pointer is added.
    let state = world.root.join("state");
    std::fs::create_dir_all(&state).unwrap();
    let (message, out) = world.prepare_env(
        &widget,
        &folder,
        "Fix the widget.\n",
        &["message"],
        &[
            ("TOIMIJA_SESSION", "100-42"),
            ("TOIMIJA_STATE_DIR", text(&state)),
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(message, "Fix the widget.\n");
    assert!(
        stderr(&out).contains("toimija session 100-42 but its marker cannot be resolved"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn an_invalid_operation_id_changes_nothing() {
    let world = World::new("invalid-operation");
    let widget = world.clone("widget");
    let folder = world.sessions(
        "sessions",
        &[(
            "foreign.jsonl",
            claude("foreign", &widget, &[("10:05:00", "Fix the widget.")]),
        )],
    );
    // The id shape `<unix-secs>-<pid>` can never name a path; an env value
    // of another shape is not an operation, and the window rule is unchanged.
    let state = world.root.join("state");
    std::fs::create_dir_all(&state).unwrap();
    let (message, out) = world.prepare_env(
        &widget,
        &folder,
        "Fix the widget.\n",
        &["message"],
        &[
            ("TOIMIJA_SESSION", "100-../etc"),
            ("TOIMIJA_STATE_DIR", text(&state)),
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        trailers(&message),
        ["Agent-Session: claude foreign (1 message, 2026-10-01 10:05 UTC)"]
    );
}

#[test]
fn a_repository_profile_that_adds_tracing_keeps_the_window_pointers() {
    let world = World::new("repo-profile-adds-tracing");
    let widget = world.clone("widget");
    let folder = world.sessions(
        "sessions",
        &[(
            "foreign.jsonl",
            claude("foreign", &widget, &[("10:05:00", "Fix the widget.")]),
        )],
    );
    // A repository profile in .toimija/harnesses declares an agent vessa has
    // no built-in for, tracing a format vessa ships an importer for: the
    // operation's agent is traced here, so the window rule is kept.
    let harnesses = widget.join(".toimija/harnesses");
    std::fs::create_dir_all(&harnesses).unwrap();
    std::fs::write(
        harnesses.join("mytool.yaml"),
        "schema: harness.v1\nname: mytool\ntrace:\n  formats:\n    - claude-jsonl\n",
    )
    .unwrap();
    let state = world.root.join("state");
    world.marker(&state, "100-42", &["mytool"]);
    let (message, out) = world.prepare_env(
        &widget,
        &folder,
        "Fix the widget.\n",
        &["message"],
        &[
            ("TOIMIJA_SESSION", "100-42"),
            ("TOIMIJA_STATE_DIR", text(&state)),
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        trailers(&message),
        ["Agent-Session: claude foreign (1 message, 2026-10-01 10:05 UTC)"]
    );
}

#[test]
fn a_repository_profile_that_removes_tracing_withholds_the_window() {
    let world = World::new("repo-profile-removes-tracing");
    let widget = world.clone("widget");
    let folder = world.sessions(
        "sessions",
        &[(
            "foreign.jsonl",
            claude("foreign", &widget, &[("10:05:00", "Fix the widget.")]),
        )],
    );
    // The repository overrides the built-in claude profile by name,
    // declaring a format vessa ships no importer for: claude is untraced
    // here, so the window is withheld rather than falsely attributed.
    let harnesses = widget.join(".toimija/harnesses");
    std::fs::create_dir_all(&harnesses).unwrap();
    std::fs::write(
        harnesses.join("claude.yaml"),
        "schema: harness.v1\nname: claude\ntrace:\n  formats:\n    - no-such-format\n",
    )
    .unwrap();
    let state = world.root.join("state");
    world.marker(&state, "100-42", &["claude"]);
    let (message, out) = world.prepare_env(
        &widget,
        &folder,
        "Fix the widget.\n",
        &["message"],
        &[
            ("TOIMIJA_SESSION", "100-42"),
            ("TOIMIJA_STATE_DIR", text(&state)),
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(message, "Fix the widget.\n");
    assert!(
        stderr(&out).contains("toimija session 100-42 by claude, which vessa does not trace"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn retention_keeps_other_files_and_evicts_the_oldest_raw_event() {
    let world = World::new("retention");
    let repo = world.clone("widget");
    let dir = repo.join(".git/false/occurrences");
    std::fs::create_dir_all(&dir).unwrap();
    for i in 0..201 {
        let event = json!({
            "id": i.to_string(), "source": "sykli", "type": "check.finished",
            "schema_id": "sdlc.check.finished", "schema_version": "1",
            "severity": "info", "timestamp": "2026-01-01T00:00:00Z",
            "enrichment_state": if i == 200 { "entity_resolved" } else { "raw" },
            "data": {"run": i.to_string()}
        });
        let path = dir.join(format!("{i}.json"));
        std::fs::write(&path, event.to_string()).unwrap();
        if i == 0 || i == 200 {
            std::fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000))
                .unwrap();
        }
    }
    std::fs::write(dir.join("notes.json"), "{}").unwrap();
    std::fs::write(dir.join("broken.json"), "{").unwrap();
    world.git(
        &repo,
        &[
            "commit",
            "--allow-empty",
            "-m",
            "work",
            "-m",
            "Agent-Session: claude native",
        ],
    );
    let head = world.git(&repo, &["rev-parse", "HEAD"]);
    let out = world.vessa(&repo, &["hook", "post-commit"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(dir.join(format!("claude-native-{head}.json")).is_file());
    assert!(!dir.join("0.json").exists());
    assert!(dir.join("200.json").is_file());
    assert_eq!(
        std::fs::read_to_string(dir.join("notes.json")).unwrap(),
        "{}"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("broken.json")).unwrap(),
        "{"
    );
    assert_eq!(std::fs::read_dir(dir).unwrap().count(), 203);
}

#[test]
fn a_traced_commit_emits_a_session_traced_occurrence() {
    let world = World::new("occurrence");
    let widget = world.clone("widget");
    // A commit carrying an Agent-Session trailer, then the post-commit hook:
    // the occurrence is keyed by the commit's own id, and its causation is
    // left incomplete (a Git SHA is not a causing occurrence).
    world.git_at(
        &widget,
        "10:05:00",
        &[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "Fix the widget.",
            "-m",
            "Agent-Session: claude in-repo",
        ],
    );
    let head = world.git(&widget, &["rev-parse", "HEAD"]);
    let out = world
        .command(env!("CARGO_BIN_EXE_vessa"), &widget)
        .env("TOIMIJA_WORK_ID", "wid.0123456789abcdef0123456789abcdef")
        .args(["hook", "post-commit"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let path = widget
        .join(".git/false/occurrences")
        .join(format!("claude-in-repo-{head}.json"));
    let occurrence: Value = serde_json::from_slice(
        &std::fs::read(&path).unwrap_or_else(|error| panic!("{path:?}: {error}")),
    )
    .unwrap();
    assert_eq!(occurrence["id"], format!("claude-in-repo-{head}"));
    assert_eq!(occurrence["source"], "vessa");
    assert_eq!(occurrence["type"], "session.traced");
    assert_eq!(occurrence["schema_id"], "sdlc.session.traced");
    assert!(occurrence["causation_id"].is_null(), "{occurrence}");
    assert_eq!(
        occurrence["correlation_keys"],
        serde_json::json!(["in-repo", "wid.0123456789abcdef0123456789abcdef"])
    );
    assert_eq!(occurrence["data"]["agent"], "claude");
    assert_eq!(occurrence["data"]["session"], "in-repo");
    assert_eq!(occurrence["data"]["commit"], head);
}

#[test]
fn a_requested_check_without_a_match_marks_the_trace_unlinked() {
    let world = World::new("missing-check");
    let widget = world.clone("widget");
    world.git(
        &widget,
        &[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "Trace",
            "-m",
            "Agent-Session: claude native",
        ],
    );
    let head = world.git(&widget, &["rev-parse", "HEAD"]);
    let out = world
        .command(env!("CARGO_BIN_EXE_vessa"), &widget)
        .env("TOIMIJA_SESSION", "100-42")
        .env("TOIMIJA_WORK_STARTED_ID", "work-100-42")
        .env("TOIMIJA_REPO_ROOT", &widget)
        .env("VESSA_CHECK_RUN", "1".repeat(64))
        .args(["hook", "post-commit"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    let path = widget
        .join(".git/false/occurrences")
        .join(format!("claude-native-{head}.json"));
    let event: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert!(event["causation_id"].is_null());
    assert_eq!(
        event["data"],
        json!({"agent":"claude", "session":"native", "commit":head, "link_missing":true})
    );
}

#[test]
fn post_commit_reports_malformed_trailers_but_not_absent_ones() {
    let world = World::new("post-missing");
    let widget = world.clone("widget");
    let out = world.vessa(&widget, &["hook", "post-commit"]);
    assert!(
        out.status.success() && out.stderr.is_empty(),
        "{}",
        stderr(&out)
    );
    for trailer in ["Agent-Session: incomplete", "Agent-Session:"] {
        world.git(
            &widget,
            &[
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "Replay.",
                "-m",
                trailer,
            ],
        );
        let out = world.vessa(&widget, &["hook", "post-commit"]);
        assert!(out.status.success());
        assert!(
            stderr(&out).contains("malformed Agent-Session"),
            "{}",
            stderr(&out)
        );
        assert!(!stderr(&out).contains("incomplete"));
        assert!(!widget.join(".git/false/occurrences").exists());
    }
}

#[test]
fn post_commit_skips_invalid_pointers_but_keeps_valid_ones() {
    let world = World::new("post-ids");
    let widget = world.clone("widget");
    world.git(&widget, &[
        "commit", "-q", "--allow-empty", "-m", "A replay.", "-m",
        "Agent-Session: .invalid one\nAgent-Session: claude .invalid\nAgent-Session: claude valid",
    ]);
    let out = world.vessa(&widget, &["hook", "post-commit"]);
    assert_eq!(out.status.code(), Some(0));
    let dir = widget.join(".git/false/occurrences");
    let head = world.git(&widget, &["rev-parse", "HEAD"]);
    assert!(dir.join(format!("claude-valid-{head}.json")).is_file());
    assert_eq!(std::fs::read_dir(dir).unwrap().count(), 1);
    assert!(stderr(&out).contains("invalid"), "{}", stderr(&out));
    assert!(!stderr(&out).contains(".invalid"));
}

/// Eighth independent review, blocking: the parser read trailers out of
/// messages Git does not recognize as carrying any, and trimmed Unicode
/// whitespace into a valid-looking identity. A commit whose whole message
/// is a trailer-shaped line, whose one paragraph holds a trailer-shaped
/// line among prose, or whose trailer value ends in a NO-BREAK SPACE
/// names no session — as Git itself reads no valid pointer there.
#[test]
fn a_trailer_shaped_line_outside_gits_block_names_no_session() {
    let world = World::new("subject-trailer");
    let widget = world.clone("widget");
    for message in [
        "Agent-Session: claude in-repo",
        "See the example below\nAgent-Session: claude in-repo",
    ] {
        world.git(&widget, &["commit", "-q", "--allow-empty", "-m", message]);
        let out = world.vessa(&widget, &["hook", "post-commit"]);
        assert!(out.status.success(), "{}", stderr(&out));
        assert!(
            !widget.join(".git/false/occurrences").exists(),
            "a message Git reads no trailer in named a session: {message:?}"
        );
    }
    // A trailer value whose raw identity ends in a NO-BREAK SPACE is not
    // trimmed into a valid one.
    world.git(
        &widget,
        &[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "Subject",
            "-m",
            "Agent-Session: claude in-repo\u{a0}",
        ],
    );
    let out = world.vessa(&widget, &["hook", "post-commit"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(!widget.join(".git/false/occurrences").exists());
    // A trailer value ending in a form feed is not trimmed into a valid
    // one either: Git preserves the form feed in the value (ninth
    // independent review, blocking). Verbatim cleanup, so the byte
    // reaches the recorded message.
    world.git(
        &widget,
        &[
            "commit",
            "-q",
            "--allow-empty",
            "--cleanup=verbatim",
            "-m",
            "Subject",
            "-m",
            "Agent-Session: claude in-repo\u{c}",
        ],
    );
    let out = world.vessa(&widget, &["hook", "post-commit"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(!widget.join(".git/false/occurrences").exists());
}

/// Git's `unfold` trailer option must not turn two raw fragments into a new
/// valid-looking identity. The continuation remains part of the untrusted
/// value and quarantines it; an ordinary valid pointer on the same commit is
/// still emitted, and the commit's own bytes are never rewritten.
#[test]
fn post_commit_rejects_indented_identity_fragments() {
    let world = World::new("post-continuation");
    let widget = world.clone("widget");
    let message = world.root.join("continuation-message");
    std::fs::write(
        &message,
        "Replay.\n\nAgent-Session: claude\n   forged\nAgent-Session: claude valid (1 message)\n",
    )
    .unwrap();
    world.git(
        &widget,
        &["commit", "-q", "--allow-empty", "-F", text(&message)],
    );
    let out = world.vessa(&widget, &["hook", "post-commit"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("invalid or malformed Agent-Session"),
        "{}",
        stderr(&out)
    );
    assert!(!stderr(&out).contains("forged"), "{}", stderr(&out));

    let head = world.git(&widget, &["rev-parse", "HEAD"]);
    let dir = widget.join(".git/false/occurrences");
    assert!(dir.join(format!("claude-valid-{head}.json")).is_file());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    let body = world.git(&widget, &["show", "-s", "--format=%B", "HEAD"]);
    assert!(
        body.contains("Agent-Session: claude\n   forged"),
        "{body:?}"
    );
}

/// Git flattens an EMPTY value's continuation into the value even without
/// `unfold` (third independent review, blocking): a commit reading
/// `Agent-Session:` followed by an indented line reports one clean value,
/// so the continuation check alone cannot catch it. The message here also
/// quotes the same value as an indented example in its body — the shape
/// that defeated matching reported values against message lines (fourth
/// independent review, blocking) — so the refusal keys on the shape
/// itself: no occurrence is emitted for the flattened value, the skip is
/// said, and an ordinary valid pointer on the same commit is still
/// emitted.
#[test]
fn post_commit_rejects_a_continuation_git_flattens_into_an_empty_value() {
    let world = World::new("post-flattened");
    let widget = world.clone("widget");
    let message = world.root.join("flattened-message");
    std::fs::write(
        &message,
        "Replay.\n\nBody quoting an example:\n   Agent-Session: claude forged (1 message)\n\nAgent-Session:\n   claude forged (1 message)\nAgent-Session: claude valid (1 message)\n",
    )
    .unwrap();
    world.git(
        &widget,
        &["commit", "-q", "--allow-empty", "-F", text(&message)],
    );
    // The precondition of the attack: Git itself reports the flattened
    // value as one clean line.
    let reported = world.git(
        &widget,
        &[
            "show",
            "-s",
            "--format=%(trailers:key=Agent-Session,key_value_separator=%x3a)",
            "HEAD",
            "--",
        ],
    );
    assert!(
        reported.contains("Agent-Session:claude forged (1 message)"),
        "{reported:?}"
    );

    let out = world.vessa(&widget, &["hook", "post-commit"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("invalid or malformed Agent-Session"),
        "{}",
        stderr(&out)
    );
    assert!(!stderr(&out).contains("forged"), "{}", stderr(&out));

    let head = world.git(&widget, &["rev-parse", "HEAD"]);
    let dir = widget.join(".git/false/occurrences");
    assert!(dir.join(format!("claude-valid-{head}.json")).is_file());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn post_commit_stops_waiting_for_a_stalled_git() {
    use std::os::unix::fs::PermissionsExt;
    let world = World::new("post-timeout");
    let widget = world.clone("widget");
    let git = world.root.join("git");
    std::fs::write(&git, "#!/bin/sh\nexec /bin/sleep 6\n").unwrap();
    std::fs::set_permissions(&git, std::fs::Permissions::from_mode(0o755)).unwrap();
    let started = std::time::Instant::now();
    let out = world
        .command(env!("CARGO_BIN_EXE_vessa"), &widget)
        .env("PATH", &world.root)
        .args(["hook", "post-commit"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    assert!(stderr(&out).contains("did not answer"), "{}", stderr(&out));
    assert!(!widget.join(".git/false/occurrences").exists());
}

/// Review round 5 (vessa#88), look: with the emission's commit-time read
/// stalled, the timeout must still know the trailer count — Started goes
/// out before the slow read, not after it. A git stub that sleeps only on
/// the commit-time call (%ct) isolates that read from the occurrence pass,
/// which delegates to the real git.
#[cfg(unix)]
#[test]
fn post_commit_timeout_knows_the_trailer_count_while_the_read_stalls() {
    use std::os::unix::fs::PermissionsExt;
    let world = World::new("pointer-timeout");
    let widget = world.clone("widget");
    world.git(
        &widget,
        &[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "Trace",
            "-m",
            "Agent-Session: claude native",
        ],
    );
    let head = world.git(&widget, &["rev-parse", "HEAD"]);
    let real_git = std::env::var_os("PATH")
        .and_then(|path| {
            std::env::split_paths(&path)
                .map(|dir| dir.join("git"))
                .find(|candidate| candidate.is_file())
        })
        .expect("git on PATH");
    let stub = world.root.join("git");
    // Single-quoted for the shell, as hook.rs's shell_word quotes a path:
    // a git installation under a directory with spaces must not break the
    // stub (review round 6, vessa#88).
    let quoted = format!("'{}'", text(&real_git).replace('\'', "'\\''"));
    std::fs::write(
        &stub,
        format!(
            "#!/bin/sh\ncase \"$*\" in\n  *%ct*) exec /bin/sleep 6 ;;\n  *) exec {quoted} \"$@\" ;;\nesac\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}",
        text(&world.root),
        std::env::var("PATH").unwrap_or_default()
    );
    let started = std::time::Instant::now();
    let out = world
        .command(env!("CARGO_BIN_EXE_vessa"), &widget)
        .env("PATH", &path)
        .env("VESSA_ENVELOPES", "1")
        .args(["hook", "post-commit"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "V-9: {}", stderr(&out));
    assert!(
        started.elapsed() < std::time::Duration::from_secs(6),
        "the hook does not wait out the stalled read"
    );
    let err = stderr(&out);
    assert!(
        err.contains("post-commit timed out; 0 of 1 trailers answered"),
        "the timeout knows the trailer count — Started preceded the stalled read: {err}"
    );
    // The existing artifact is unaffected by the stalled emission.
    assert!(widget
        .join(".git/false/occurrences")
        .join(format!("claude-native-{head}.json"))
        .is_file());
}

#[test]
fn prepare_commit_msg_emits_nothing_so_a_rejected_commit_leaves_no_trace() {
    let world = World::new("prepare-no-emit");
    let widget = world.clone("widget");
    let folder = world.sessions(
        "sessions",
        &[(
            "in-repo.jsonl",
            claude("in-repo", &widget, &[("10:05:00", "Run the checks.")]),
        )],
    );
    let (message, out) = world.prepare(&widget, &folder, "Fix the widget.\n", &["message"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(message.contains("Agent-Session:"), "{message}");
    // The occurrence is emitted by post-commit once the commit exists; a
    // prepare — which a rejecting commit-msg hook still runs — writes nothing.
    let occurrences = widget.join(".git/false/occurrences");
    assert!(
        !occurrences.exists(),
        "{occurrences:?} should not exist before the commit"
    );
}

#[test]
fn two_sibling_commits_of_one_session_get_distinct_events() {
    let world = World::new("siblings");
    let widget = world.clone("widget");
    let parent = world.git(&widget, &["rev-parse", "HEAD"]);
    // Two sibling commits: each made from the same parent, one after a reset,
    // both carrying the same session. Their events must not collide.
    world.git_at(
        &widget,
        "10:05:00",
        &[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "First.",
            "-m",
            "Agent-Session: claude in-repo",
        ],
    );
    let first = world.git(&widget, &["rev-parse", "HEAD"]);
    world.vessa(&widget, &["hook", "post-commit"]);
    let first_event = widget
        .join(".git/false/occurrences")
        .join(format!("claude-in-repo-{first}.json"));
    assert!(first_event.exists(), "{first_event:?}");

    world.git(&widget, &["reset", "-q", "--hard", &parent]);
    world.git_at(
        &widget,
        "10:05:00",
        &[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "Second.",
            "-m",
            "Agent-Session: claude in-repo",
        ],
    );
    let second = world.git(&widget, &["rev-parse", "HEAD"]);
    world.vessa(&widget, &["hook", "post-commit"]);
    let second_event = widget
        .join(".git/false/occurrences")
        .join(format!("claude-in-repo-{second}.json"));
    assert!(second_event.exists(), "{second_event:?}");
    assert_ne!(first, second);
}

#[test]
fn the_hook_never_stops_a_commit_and_says_why_it_added_nothing() {
    let world = World::new("errors");
    let widget = world.clone("widget");
    let folder = world.sessions(
        "sessions",
        &[(
            "in-repo.jsonl",
            claude("in-repo", &widget, &[("10:05:00", "Run the checks.")]),
        )],
    );
    // Outside any clone.
    let (message, out) = world.prepare(&world.root, &folder, "Fix it.\n", &["message"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(message, "Fix it.\n");
    let said = stderr(&out);
    assert_eq!(said.lines().count(), 1, "{said}");
    assert!(
        said.starts_with("vessa: no Agent-Session pointers added: "),
        "{said}"
    );
    // No message file.
    let out = world.vessa(
        &widget,
        &[
            "--input",
            text(&folder),
            "hook",
            "prepare-commit-msg",
            text(&world.root.join("absent")),
            "message",
        ],
    );
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stderr(&out).lines().count(), 1, "{}", stderr(&out));
    // A message yet to be written, empty or a template's: git aborts a
    // commit left so only while it is, so nothing is added.
    for source in [&[][..], &["template"]] {
        let (message, out) = world.prepare(&widget, &folder, "\n# Write the message.\n", source);
        assert_eq!(out.status.code(), Some(0));
        assert_eq!(message, "\n# Write the message.\n");
        assert!(
            stderr(&out).contains("no Agent-Session pointers"),
            "{}",
            stderr(&out)
        );
    }
    // `git commit -m ""`, or an empty file to -F: git aborts it, and a
    // pointer would keep it from doing so.
    for empty in ["", "\n", "\n\n# Please enter the commit message.\n"] {
        let (message, out) = world.prepare(&widget, &folder, empty, &["message"]);
        assert_eq!(out.status.code(), Some(0));
        assert_eq!(message, empty);
        assert!(
            stderr(&out).contains("no Agent-Session pointers"),
            "{}",
            stderr(&out)
        );
    }
    // A source that cannot be read is said; what could be read still
    // counts.
    let missing = world.root.join("missing");
    let file = world.root.join("COMMIT_EDITMSG");
    std::fs::write(&file, "Fix it.\n").unwrap();
    let out = world.vessa(
        &widget,
        &[
            "--input",
            text(&folder),
            "--input",
            text(&missing),
            "hook",
            "prepare-commit-msg",
            text(&file),
            "message",
        ],
    );
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        trailers(&std::fs::read_to_string(&file).unwrap()),
        ["Agent-Session: claude in-repo (1 message, 2026-10-01 10:05 UTC)"]
    );
    assert!(stderr(&out).contains(text(&missing)), "{}", stderr(&out));
    // A transcript with a record vessa cannot read may hold more messages
    // than it counts; an id that reads as a secret is never written.
    let key = ["gh", "p_", "Ab3dE5gH7jK9mN1pQ3sT5vW7yZ9bC1dF3hJ5"].concat();
    let folder = world.sessions(
        "damaged",
        &[
            (
                "damaged.jsonl",
                claude("damaged", &widget, &[("10:05:00", "Run the checks.")]) + "{not json\n",
            ),
            (
                "secret.jsonl",
                claude(&key, &widget, &[("10:06:00", "Hide it.")]),
            ),
            // A message with no time cannot be placed in the window.
            (
                "undated.jsonl",
                claude("undated", &widget, &[("10:07:00", "Run the checks.")])
                    + &json!({"type":"user","uuid":"undated-u9","sessionId":"undated","cwd":text(&widget),
                        "entrypoint":"cli","isSidechain":false,"message":{"role":"user","content":"When was this?"}})
                    .to_string()
                    + "\n",
            ),
        ],
    );
    let (message, out) = world.prepare(&widget, &folder, "Fix it.\n", &["message"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        trailers(&message),
        [
            "Agent-Session: claude damaged (at least 1 message, 2026-10-01 10:05 UTC)",
            "Agent-Session: claude undated (at least 1 message, 2026-10-01 10:07 UTC)",
        ]
    );
    assert!(!message.contains(&key));
    assert!(
        stderr(&out).contains("1 agent session of this clone has an unsafe session id"),
        "{}",
        stderr(&out)
    );
    // A write that fails part way, here at a file size limit of nothing,
    // never costs the person their message.
    let file = world.root.join("COMMIT_EDITMSG");
    let said = "Fix it.\n\nThe words the person wrote.\n";
    std::fs::write(&file, said).unwrap();
    let out = world
        .command("sh", &widget)
        .args([
            "-c",
            "ulimit -f 0; exec \"$0\" \"$@\"",
            env!("CARGO_BIN_EXE_vessa"),
            "--input",
            text(&folder),
            "hook",
            "prepare-commit-msg",
            text(&file),
            "message",
        ])
        .output()
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        said,
        "{}",
        stderr(&out)
    );
}

/// Sets `path`'s modification time to `time` on the fixtures' day.
fn written_at(path: &Path, time: &str) {
    let file = std::fs::File::options().write(true).open(path).unwrap();
    let at = std::time::UNIX_EPOCH
        + std::time::Duration::from_millis(u64::try_from(millis(time)).unwrap());
    file.set_modified(at).unwrap();
}

#[test]
fn a_subagent_active_since_counts_with_its_session_however_old() {
    let world = World::new("subagents");
    let widget = world.clone("widget");
    let elsewhere = world.root.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    // Each session began in the clone and was last written before the
    // parent, at 10:00; its subagent works elsewhere, after it.
    let claude_sub = [
        json!({"isSidechain":true,"agentId":"helper","type":"user","uuid":"s1","sessionId":"claude-main",
            "cwd":text(&elsewhere),"timestamp":at("10:20:00"),"message":{"role":"user","content":"Count the tests."}}),
        json!({"isSidechain":true,"agentId":"helper","type":"assistant","uuid":"s2","requestId":"req_s2",
            "sessionId":"claude-main","cwd":text(&elsewhere),"timestamp":at("10:21:00"),
            "message":{"id":"msg_01s2","role":"assistant","model":"demo-model","content":[{"type":"text","text":"Three."}],
                "usage":{"input_tokens":1,"output_tokens":1}}}),
    ]
    .map(|v| v.to_string() + "\n")
    .concat();
    let codex_sub = [
        json!({"timestamp":at("10:30:00"),"type":"session_meta","payload":{"id":"codex-helper","cwd":text(&elsewhere),
            "source":{"subagent":{"thread_spawn":{}}},"session_id":"codex-main","originator":"codex-tui","timestamp":at("10:30:00")}}),
        json!({"timestamp":at("10:31:00"),"type":"response_item","payload":{"type":"message","role":"assistant",
            "content":[{"type":"output_text","text":"Done."}]}}),
    ]
    .map(|v| v.to_string() + "\n")
    .concat();
    let folder = world.sessions(
        "sessions",
        &[
            (
                "claude-main.jsonl",
                claude("claude-main", &widget, &[("09:40:00", "Delegate it.")]),
            ),
            ("claude-main/subagents/agent-helper.jsonl", claude_sub),
            (
                "rollout-codex-main.jsonl",
                codex(
                    "codex-main",
                    &widget,
                    "09:40:00",
                    "09:41:00",
                    "Delegate it.",
                ),
            ),
            ("rollout-codex-helper.jsonl", codex_sub),
            // A subagent whose session's transcript is nowhere: that session's
            // messages are unknown.
            (
                "lost-main/subagents/agent-orphan.jsonl",
                [
                    json!({"isSidechain":true,"agentId":"orphan","type":"user","uuid":"o1","sessionId":"lost-main",
                        "cwd":text(&widget),"timestamp":at("10:50:00"),"message":{"role":"user","content":"Look around."}}),
                    json!({"isSidechain":true,"agentId":"orphan","type":"assistant","uuid":"o2","requestId":"req_o2",
                        "sessionId":"lost-main","cwd":text(&widget),"timestamp":at("10:51:00"),
                        "message":{"id":"msg_01o2","role":"assistant","model":"demo-model","content":[{"type":"text","text":"Done."}],
                            "usage":{"input_tokens":1,"output_tokens":1}}}),
                ]
                .map(|v| v.to_string() + "\n")
                .concat(),
            ),
            // Another subagent of it, elsewhere, that a person wrote to: one
            // trailer for the session holds both.
            (
                "lost-main/subagents/agent-second.jsonl",
                [
                    json!({"isSidechain":true,"agentId":"second","type":"user","uuid":"t1","sessionId":"lost-main",
                        "cwd":text(&elsewhere),"timestamp":at("10:55:00"),"isMeta":true,"origin":{"kind":"human"},
                        "message":{"role":"user","content":"Also check the docs."}}),
                    json!({"isSidechain":true,"agentId":"second","type":"assistant","uuid":"t2","requestId":"req_t2",
                        "sessionId":"lost-main","cwd":text(&elsewhere),"timestamp":at("10:56:00"),
                        "message":{"id":"msg_01t2","role":"assistant","model":"demo-model","content":[{"type":"text","text":"Checked."}],
                            "usage":{"input_tokens":1,"output_tokens":1}}}),
                ]
                .map(|v| v.to_string() + "\n")
                .concat(),
            ),
        ],
    );
    written_at(&folder.join("claude-main.jsonl"), "09:59:00");
    written_at(&folder.join("rollout-codex-main.jsonl"), "09:59:00");
    // opencode keeps both in one store, written since.
    let user =
        json!({"text":"Delegate it.","time":{"created":0},"files":[],"agents":[]}).to_string();
    let prompt = json!({"text":"Count the tests.","time":{"created":0}}).to_string();
    support::store(
        &folder.join("opencode.db"),
        support::LAYOUT,
        &[
            ("ses_main", None, text(&widget), millis("09:40:00")),
            (
                "ses_helper",
                Some("ses_main"),
                text(&elsewhere),
                millis("10:40:00"),
            ),
        ],
        &[
            ("msg_1", "ses_main", "user", 0, millis("09:40:00"), user),
            ("msg_2", "ses_helper", "user", 0, millis("10:40:00"), prompt),
        ],
    );
    let (message, out) = world.prepare(&widget, &folder, "Fix.\n", &["message"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        trailers(&message),
        [
            "Agent-Session: claude claude-main (0 messages, 2026-10-01 10:20–10:21 UTC)",
            "Agent-Session: codex codex-main (0 messages, 2026-10-01 10:30–10:31 UTC)",
            "Agent-Session: opencode ses_main (0 messages, 2026-10-01 10:40 UTC)",
            "Agent-Session: claude lost-main (at least 1 message, 2026-10-01 10:50–10:56 UTC)",
        ],
        "{}",
        stderr(&out)
    );
}

#[test]
fn a_codex_fork_counts_only_its_own_messages_however_old_its_parent() {
    let world = World::new("fork");
    let widget = world.clone("widget");
    let meta = |id: &str, extra: Value, time: &str| {
        let mut payload = json!({"id":id,"cwd":text(&widget),"source":"cli","originator":"codex-tui","timestamp":at(time)});
        payload
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        json!({"timestamp":at(time),"type":"session_meta","payload":payload})
    };
    let turn = |role: &str, time: &str, words: &str| {
        let kind = if role == "user" {
            "input_text"
        } else {
            "output_text"
        };
        json!({"timestamp":at(time),"type":"response_item","payload":{"type":"message","role":role,
            "content":[{"type":kind,"text":words}]}})
    };
    let history = [
        ("user", "09:20:00", "Add the parser."),
        ("assistant", "09:21:00", "Added the parser."),
        ("user", "09:30:00", "Now test it."),
        ("assistant", "09:31:00", "The tests pass."),
    ];
    let lines = |rows: Vec<Value>| rows.iter().map(|r| format!("{r}\n")).collect::<String>();
    let mut parent = vec![meta("codex-parent", json!({}), "09:20:00")];
    parent.extend(
        history
            .iter()
            .map(|(role, time, words)| turn(role, time, words)),
    );
    // A fork copies its parent's transcript behind its own header, stamped
    // with the fork's time, after the parent commit; then its own turns.
    let mut fork = vec![
        meta(
            "codex-fork",
            json!({"forked_from_id":"codex-parent"}),
            "10:10:00",
        ),
        meta("codex-parent", json!({}), "09:20:00"),
    ];
    fork.extend(
        history
            .iter()
            .map(|(role, _, words)| turn(role, "10:10:00", words)),
    );
    fork.push(turn("user", "10:15:00", "Try a different parser."));
    let folder = world.sessions(
        "sessions",
        &[
            ("rollout-codex-parent.jsonl", lines(parent)),
            ("rollout-codex-fork.jsonl", lines(fork)),
        ],
    );
    written_at(&folder.join("rollout-codex-parent.jsonl"), "09:59:00");
    let (message, out) = world.prepare(&widget, &folder, "Fix.\n", &["message"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        trailers(&message),
        ["Agent-Session: codex codex-fork (1 message, 2026-10-01 10:10–10:15 UTC)"],
        "{}",
        stderr(&out)
    );
}

#[test]
fn a_merge_points_to_the_work_after_every_commit_it_joins() {
    let world = World::new("merge");
    let widget = world.clone("widget");
    world.git(&widget, &["checkout", "-q", "-b", "side"]);
    std::fs::write(widget.join("side.txt"), "side\n").unwrap();
    world.git(&widget, &["add", "side.txt"]);
    assert!(world
        .git_at(&widget, "10:30:00", &["commit", "-q", "-m", "side"])
        .status
        .success());
    world.git(&widget, &["checkout", "-q", "main"]);
    std::fs::write(widget.join("main.txt"), "main\n").unwrap();
    world.git(&widget, &["add", "main.txt"]);
    assert!(world
        .git_at(&widget, "10:20:00", &["commit", "-q", "-m", "main"])
        .status
        .success());
    world.git(&widget, &["merge", "-q", "--no-commit", "--no-ff", "side"]);
    let folder = world.sessions(
        "sessions",
        &[
            // After main's last commit, before side's.
            (
                "between.jsonl",
                claude("between", &widget, &[("10:25:00", "Between.")]),
            ),
            (
                "after.jsonl",
                claude("after", &widget, &[("10:35:00", "Resolve it.")]),
            ),
        ],
    );
    // Concluded with `git commit -m`, git says the message is the person's,
    // and the merge is still the merge.
    for source in ["merge", "message"] {
        let (message, out) = world.prepare(&widget, &folder, "Merge branch 'side'\n", &[source]);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        assert_eq!(
            trailers(&message),
            ["Agent-Session: claude after (1 message, 2026-10-01 10:35 UTC)"],
            "{source}"
        );
    }
}

#[test]
fn a_squash_carries_the_pointers_of_the_commits_it_squashes() {
    let world = World::new("squash");
    let widget = world.clone("widget");
    world.git(&widget, &["checkout", "-q", "-b", "side"]);
    std::fs::write(widget.join("side.txt"), "side\n").unwrap();
    world.git(&widget, &["add", "side.txt"]);
    let pointed = "claude earlier (2 messages, 2026-10-01 09:05–09:20 UTC)";
    let said = format!("Side work.\n\nAgent-Session: {pointed}\n");
    assert!(world
        .git_at(&widget, "10:30:00", &["commit", "-q", "-m", &said])
        .status
        .success());
    world.git(&widget, &["checkout", "-q", "main"]);
    world.git(&widget, &["merge", "-q", "--squash", "side"]);
    let squash = std::fs::read_to_string(widget.join(".git/SQUASH_MSG")).unwrap();
    let folder = world.sessions(
        "sessions",
        &[(
            "now.jsonl",
            claude("now", &widget, &[("10:40:00", "Squash it.")]),
        )],
    );
    let (message, out) = world.prepare(&widget, &folder, &squash, &["squash"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(message.starts_with(&squash), "{message}");
    assert_eq!(
        trailers(&message),
        [
            format!("Agent-Session: {pointed}").as_str(),
            "Agent-Session: claude now (1 message, 2026-10-01 10:40 UTC)"
        ]
    );
    // Concluded with `git commit -m`, git says the message is the person's;
    // the squash is still the squash, as its SQUASH_MSG says.
    let (message, out) = world.prepare(&widget, &folder, "Squash the side branch.\n", &["message"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        trailers(&message),
        [
            format!("Agent-Session: {pointed}").as_str(),
            "Agent-Session: claude now (1 message, 2026-10-01 10:40 UTC)"
        ]
    );
    // With the window withheld — the commit is made inside an operation
    // whose agent vessa does not trace (gemini has no trace facet) — the
    // squashed commits' own pointers are history and stay; only the
    // window's are withheld.
    let state = world.root.join("state");
    world.marker(&state, "100-42", &["gemini"]);
    let (message, out) = world.prepare_env(
        &widget,
        &folder,
        "Squash the side branch.\n",
        &["message"],
        &[
            ("TOIMIJA_SESSION", "100-42"),
            ("TOIMIJA_STATE_DIR", text(&state)),
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        trailers(&message),
        [format!("Agent-Session: {pointed}").as_str()]
    );
}

#[test]
fn the_installed_hook_points_each_commit_and_a_replay_keeps_its_own() {
    let world = World::new("installed");
    let widget = world.clone("widget");
    let side = world.root.join("widget-side");
    world.git(
        &widget,
        &["worktree", "add", "-q", "-b", "side", text(&side)],
    );
    // The agents' own folders, under a home of the test's.
    let home = world.root.join("home");
    let projects = home.join(".claude/projects/widget");
    std::fs::create_dir_all(&projects).unwrap();
    std::fs::write(
        projects.join("one.jsonl"),
        claude("one", &widget, &[("10:05:00", "Fix the heading.")]),
    )
    .unwrap();
    let out = world.vessa(&widget, &["hook", "install"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let common = PathBuf::from(world.git(
        &widget,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    ));
    let hook = common.join("hooks/prepare-commit-msg");
    let post = common.join("hooks/post-commit");
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        format!(
            "installed: {}\ninstalled: {}\n",
            hook.display(),
            post.display()
        )
    );
    // Every worktree of the clone has it.
    let out = world.vessa(&side, &["hook", "install"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        format!(
            "unchanged: {}\nunchanged: {}\n",
            hook.display(),
            post.display()
        )
    );
    let bin = Path::new(env!("CARGO_BIN_EXE_vessa")).parent().unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let commit = |dir: &Path, at: &str, args: &[&str]| {
        let out = world
            .command("git", dir)
            .env("HOME", &home)
            .env("PATH", &path)
            .env("GIT_AUTHOR_DATE", self::at(at))
            .env("GIT_COMMITTER_DATE", self::at(at))
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", stderr(&out));
        out
    };
    std::fs::write(widget.join("README.md"), "# Widget, fixed\n").unwrap();
    world.git(&widget, &["add", "README.md"]);
    commit(
        &widget,
        "10:30:00",
        &["commit", "-q", "-m", "Fix the heading."],
    );
    let one = "Agent-Session: claude one (1 message, 2026-10-01 10:05 UTC)";
    let body = |rev: &str| world.git(&widget, &["log", "-1", "--format=%B", rev]);
    assert_eq!(trailers(&body("HEAD")), [one]);
    // An amend keeps the message's pointer, and adds none twice.
    commit(
        &widget,
        "10:35:00",
        &["commit", "-q", "--amend", "--no-edit"],
    );
    assert_eq!(trailers(&body("HEAD")), [one]);
    // A session active after the base a cherry-pick replays onto: the
    // replayed commit keeps its own pointer, and gets no new one.
    std::fs::write(
        projects.join("two.jsonl"),
        claude("two", &side, &[("10:40:00", "Pick it.")]),
    )
    .unwrap();
    commit(&side, "10:45:00", &["cherry-pick", "main"]);
    assert_eq!(
        trailers(&world.git(&side, &["log", "-1", "--format=%B"])),
        [one]
    );
    // A message written in the editor gets none, and says so.
    let editor = world.root.join("editor.sh");
    std::fs::write(&editor, "#!/bin/sh\nprintf 'Edited.\\n' > \"$1\"\n").unwrap();
    std::process::Command::new("chmod")
        .args(["+x", text(&editor)])
        .status()
        .unwrap();
    std::fs::write(side.join("more.txt"), "more\n").unwrap();
    world.git(&side, &["add", "more.txt"]);
    let mut edit = world.command("git", &side);
    let out = edit
        .env("HOME", &home)
        .env("PATH", &path)
        .env("GIT_EDITOR", &editor)
        .args(["commit", "-q"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("no Agent-Session pointers"),
        "{}",
        stderr(&out)
    );
    assert_eq!(world.git(&side, &["log", "-1", "--format=%B"]), "Edited.");
    // Without vessa on PATH, the commit still goes on.
    std::fs::write(side.join("last.txt"), "last\n").unwrap();
    world.git(&side, &["add", "last.txt"]);
    let out = world
        .command("git", &side)
        .env("PATH", "/usr/bin:/bin")
        .args(["commit", "-q", "-m", "Last."])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
}

#[test]
fn the_installed_hook_embeds_the_binary_not_a_path_lookup() {
    let world = World::new("install-path");
    let widget = world.clone("widget");
    let out = world.vessa(&widget, &["hook", "install"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let common = PathBuf::from(world.git(
        &widget,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    ));
    for name in ["prepare-commit-msg", "post-commit"] {
        let script = std::fs::read_to_string(common.join("hooks").join(name)).unwrap();
        let line = script
            .lines()
            .find(|line| !line.starts_with('#') && line.contains(" hook "))
            .unwrap_or_else(|| panic!("no hook command in {name}: {script}"));
        // The command is the installing binary's own absolute path, quoted;
        // never the bare `vessa` that resolves through PATH at commit time.
        assert!(
            line.starts_with('\''),
            "{name} does not embed a quoted path: {line}"
        );
        assert!(
            !line.starts_with("vessa "),
            "{name} still resolves vessa via PATH: {line}"
        );
    }
}

#[test]
fn install_upgrades_the_legacy_path_resolving_hook() {
    let world = World::new("install-legacy");
    let widget = world.clone("widget");
    let common = PathBuf::from(world.git(
        &widget,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    ));
    let hooks = common.join("hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    let post = hooks.join("post-commit");
    let legacy = "#!/bin/sh\n# Installed by `vessa hook install`: Agent-Session pointers; it never stops a commit.\nvessa hook post-commit || true\n";
    std::fs::write(&post, legacy).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&post, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let out = world.vessa(&widget, &["hook", "install"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let prepare = hooks.join("prepare-commit-msg");
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        format!(
            "installed: {}\nupdated: {}\n",
            prepare.display(),
            post.display()
        )
    );
    let script = std::fs::read_to_string(&post).unwrap();
    assert!(script.contains(" hook post-commit || true"), "{script}");
    assert!(
        !script.contains("\nvessa hook post-commit"),
        "still resolves vessa via PATH: {script}"
    );
}

#[test]
fn an_explicit_pin_without_a_handshake_is_said_not_silent() {
    let world = World::new("pin-no-handshake");
    let widget = world.clone("widget");
    world.git_at(
        &widget,
        "10:05:00",
        &[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "Pinned without a handshake.",
            "-m",
            "Agent-Session: claude in-repo",
        ],
    );
    let commit = world.git(&widget, &["rev-parse", "HEAD"]);
    let out = world
        .command(env!("CARGO_BIN_EXE_vessa"), &widget)
        .env("VESSA_CHECK_RUN", "1".repeat(64))
        .args(["hook", "post-commit"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    // The explicit pin is not silently ignored: the trace says it is unlinked.
    assert!(
        stderr(&out).contains("no launch handshake"),
        "{}",
        stderr(&out)
    );
    let event = widget
        .join(".git/false/occurrences")
        .join(format!("claude-in-repo-{commit}.json"));
    let value: serde_json::Value = serde_json::from_slice(&std::fs::read(&event).unwrap()).unwrap();
    assert_eq!(value["data"]["link_missing"], true);
}

/// A check whose run is not a digest id is not linked automatically: the
/// hook says so and leaves the trace unlinked, marked `link_missing`, as
/// the digest would refuse the link anyway. Before, the hook linked to a
/// malformed run silently and copied it, and the digest then refused the
/// trace — the two disagreed.
#[test]
fn a_check_without_a_digest_run_is_left_unlinked_and_said() {
    let world = World::new("auto-link-bad-run");
    let widget = world.clone("widget");
    let dir = widget.join(".git/false/occurrences");
    std::fs::create_dir_all(&dir).unwrap();
    let write =
        |id: &str, source: &str, kind: &str, parent: Option<&str>, key: &str, data: Value| {
            let event = json!({
                "id": id, "source": source, "type": kind, "severity": "info",
                "schema_id": format!("sdlc.{kind}"), "schema_version": "1",
                "timestamp": "2026-10-01T10:00:00Z", "correlation_keys": [key],
                "causation_id": parent, "data": data
            });
            std::fs::write(dir.join(format!("{id}.json")), event.to_string()).unwrap();
        };
    // Two operations, each with one concluded check: a malformed run, and a
    // null one. Neither is a digest id, so neither can be linked.
    for (key, id, run) in [
        ("100-42", "a".repeat(64), json!("not-a-digest")),
        ("100-43", "b".repeat(64), json!(null)),
    ] {
        write(
            &format!("work-{key}"),
            "toimija",
            "work.started",
            None,
            key,
            json!({"session": key}),
        );
        write(
            &id,
            "sykli",
            "check.finished",
            Some(&format!("work-{key}")),
            key,
            json!({"run": run, "outcome": "passed"}),
        );
        world.git_at(
            &widget,
            "10:05:00",
            &[
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "Work without a digest run.",
                "-m",
                "Agent-Session: claude in-repo",
            ],
        );
        let commit = world.git(&widget, &["rev-parse", "HEAD"]);
        let out = world
            .command(env!("CARGO_BIN_EXE_vessa"), &widget)
            .env("TOIMIJA_SESSION", key)
            .env("TOIMIJA_WORK_ID", "wid.not-an-id")
            .env("TOIMIJA_WORK_STARTED_ID", format!("work-{key}"))
            .env("TOIMIJA_REPO_ROOT", &widget)
            .env_remove("VESSA_CHECK_RUN")
            .args(["hook", "post-commit"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        // The failed automatic link is said, not silent.
        assert!(
            stderr(&out).contains("no unique check for this work"),
            "{}",
            stderr(&out)
        );
        let event = dir.join(format!("claude-in-repo-{commit}.json"));
        let value: Value = serde_json::from_slice(&std::fs::read(&event).unwrap()).unwrap();
        // The trace is left unlinked and says so; no malformed run is copied.
        assert!(value["causation_id"].is_null(), "{value}");
        assert_eq!(value["correlation_keys"], json!(["in-repo"]));
        assert_eq!(value["data"]["link_missing"], true);
        assert!(value["data"].get("run").is_none(), "{value}");
        assert!(value["data"].get("operation").is_none(), "{value}");
    }
}

#[test]
fn install_refuses_either_conflict_without_adding_the_other_hook() {
    let world = World::new("install");
    let widget = world.clone("widget");
    let prepare = widget.join(".git/hooks/prepare-commit-msg");
    let post = widget.join(".git/hooks/post-commit");
    for (mine, other) in [(&post, &prepare), (&prepare, &post)] {
        std::fs::write(mine, "#!/bin/sh\necho mine\n").unwrap();
        let out = world.vessa(&widget, &["hook", "install"]);
        assert_eq!(out.status.code(), Some(3));
        assert!(
            stderr(&out).contains("exists, and vessa did not write it"),
            "{}",
            stderr(&out)
        );
        assert_eq!(
            std::fs::read_to_string(mine).unwrap(),
            "#!/bin/sh\necho mine\n"
        );
        assert!(!other.exists(), "unexpected hook: {other:?}");
        assert!(out.stdout.is_empty());
        std::fs::remove_file(mine).unwrap();
    }
    world.git(&widget, &["config", "core.hooksPath", "elsewhere"]);
    let out = world.vessa(&widget, &["hook", "install"]);
    assert_eq!(out.status.code(), Some(3));
    assert!(stderr(&out).contains("core.hooksPath"), "{}", stderr(&out));
    assert!(!prepare.exists() && !post.exists());
}

#[cfg(unix)]
#[test]
fn install_rolls_back_only_new_hooks_when_creation_fails() {
    let world = World::new("install-rollback");
    let widget = world.clone("widget");
    let prepare = widget.join(".git/hooks/prepare-commit-msg");
    let post = widget.join(".git/hooks/post-commit");
    // Reading a dangling link reports NotFound, but creating the hook
    // exclusively must fail. A previous installation must survive that.
    let target = world.root.join("missing");
    std::os::unix::fs::symlink(&target, &post).unwrap();
    let out = world.vessa(&widget, &["hook", "install"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(!prepare.exists() && !target.exists());
    assert!(post.is_symlink() && out.stdout.is_empty());

    std::fs::remove_file(&post).unwrap();
    assert!(world.vessa(&widget, &["hook", "install"]).status.success());
    let original = std::fs::read(&prepare).unwrap();
    std::fs::remove_file(&post).unwrap();
    std::os::unix::fs::symlink(&target, &post).unwrap();
    let out = world.vessa(&widget, &["hook", "install"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(std::fs::read(&prepare).unwrap(), original);
    assert!(post.is_symlink() && !target.exists());
}

fn messages(world: &World, dir: &Path, args: &[&str]) -> (Value, Output) {
    let out = world.vessa(dir, args);
    let value = serde_json::from_slice(&out.stdout).unwrap_or_else(|error| {
        panic!(
            "{error}: {} {}",
            String::from_utf8_lossy(&out.stdout),
            stderr(&out)
        )
    });
    (value, out)
}

#[test]
fn messages_of_a_commit_are_its_sessions_in_its_window() {
    let world = World::new("commit");
    let widget = world.clone("widget");
    let folder = world.sessions(
        "sessions",
        &[(
            "in-repo.jsonl",
            claude(
                "in-repo",
                &widget,
                &[
                    ("09:50:00", "Before the parent."),
                    ("10:05:00", "Run the checks."),
                    ("10:20:00", "Then commit."),
                    ("10:50:00", "After the commit."),
                ],
            ),
        )],
    );
    std::fs::write(widget.join("README.md"), "# Widget, fixed\n").unwrap();
    world.git(&widget, &["add", "README.md"]);
    let pointed = "claude in-repo (2 messages, 2026-10-01 10:05–10:20 UTC)";
    let away = "codex not-here (1 message, 2026-10-01 10:10 UTC)";
    let said = format!("Fix.\n\nAgent-Session: {pointed}\nAgent-Session: {away}\n");
    assert!(world
        .git_at(&widget, "10:30:00", &["commit", "-q", "-m", &said])
        .status
        .success());
    let head = world.git(&widget, &["rev-parse", "HEAD"]);

    let (v, out) = messages(
        &world,
        &widget,
        &[
            "--input",
            text(&folder),
            "messages",
            "--commit",
            "HEAD",
            "--json",
        ],
    );
    assert_eq!(out.status.code(), Some(4), "{}", stderr(&out));
    assert_eq!(v["schema"], "vessa-messages.v1");
    let texts: Vec<&str> = v["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["text"].as_str().unwrap())
        .collect();
    assert_eq!(texts, ["Run the checks.", "Then commit."]);
    assert_eq!(v["messages"][1]["reply"]["text"], "Done.");
    assert_eq!(v["coverage"]["since"], "2026-10-01T10:00:00+00:00");
    assert_eq!(v["coverage"]["until"], "2026-10-01T10:30:00+00:00");
    assert_eq!(v["coverage"]["earlier"], 1);
    assert_eq!(v["coverage"]["later"], 1);
    assert_eq!(
        v["commit"],
        json!({"id": head, "after": "2026-10-01T10:00:00+00:00", "until": "2026-10-01T10:30:00+00:00",
        "sessions": [
            {"agent":"claude","id":"in-repo","trailer":pointed,"found":true,"messages":2},
            {"agent":"codex","id":"not-here","trailer":away,"found":false,"messages":0},
        ]})
    );
    assert!(
        stderr(&out).contains("codex not-here: named by commit"),
        "{}",
        stderr(&out)
    );

    let out = world.vessa(
        &widget,
        &["--input", text(&folder), "messages", "--commit", "HEAD"],
    );
    assert_eq!(out.status.code(), Some(4));
    let plain = String::from_utf8(out.stdout).unwrap();
    assert!(
        plain.starts_with(&format!(
            "Commit {}: 2 agent sessions named; their messages after 2026-10-01T10:00:00+00:00, up to 2026-10-01T10:30:00+00:00\n",
            &head[..12]
        )),
        "{plain}"
    );
    assert!(plain.contains("\n  Run the checks.\n"), "{plain}");
    assert!(!plain.contains("After the commit."), "{plain}");
    assert!(
        plain.contains(&format!(
            "claude in-repo: 2 messages in this window · committed as: {pointed}\n"
        )),
        "{plain}"
    );
    assert!(
        plain.contains(&format!(
            "codex not-here: not on this machine · committed as: {away}\n"
        )),
        "{plain}"
    );

    // A commit that names no session lists none: not every session.
    let (v, out) = messages(
        &world,
        &widget,
        &[
            "--input",
            text(&folder),
            "messages",
            "--commit",
            "HEAD~1",
            "--json",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(v["messages"], json!([]));
    assert_eq!(v["commit"]["sessions"], json!([]));
    // The window and the selection are the commit's.
    let out = world.vessa(&widget, &["messages", "--commit", "HEAD", "--since", "1d"]);
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    let out = world.vessa(
        &widget,
        &["messages", "--commit", "HEAD", "--session", "in-repo"],
    );
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
}

#[test]
fn trailers_go_where_git_keeps_them_and_no_configured_command_runs() {
    let world = World::new("placed");
    let widget = world.clone("widget");
    let folder = world.sessions(
        "sessions",
        &[(
            "in-repo.jsonl",
            claude("in-repo", &widget, &[("10:05:00", "Run the checks.")]),
        )],
    );
    let ours = "Agent-Session: claude in-repo (1 message, 2026-10-01 10:05 UTC)";
    // A trailer command git is configured with would hold the commit and
    // add its own words: the hook never runs one.
    world.git(
        &widget,
        &["config", "trailer.held.command", "sleep 5; echo held"],
    );
    let diff = "# ------------------------ >8 ------------------------\n# Do not modify or remove the line above.\ndiff --git a/x b/x\n Agent-Session: claude in-repo (9 messages, 2026-10-01 10:05 UTC)\n";
    for (message, expected) in [
        ("Fix.".to_owned(), format!("Fix.\n\n{ours}\n")),
        (
            "Fix.\n\nWhy.\n\nSigned-off-by: Ada <ada@example.org>\n".to_owned(),
            format!("Fix.\n\nWhy.\n\nSigned-off-by: Ada <ada@example.org>\n{ours}\n"),
        ),
        (
            format!("Fix.\n\nWhy.\n\n# Please enter the commit message.\n{diff}"),
            format!("Fix.\n\nWhy.\n\n{ours}\n\n# Please enter the commit message.\n{diff}"),
        ),
        (
            "Fix.\n\n    Agent-Session: claude other (1 message)\n".to_owned(),
            format!("Fix.\n\n    Agent-Session: claude other (1 message)\n\n{ours}\n"),
        ),
    ] {
        let started = std::time::Instant::now();
        let (after, out) = world.prepare(&widget, &folder, &message, &["message"]);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(3),
            "{:?}",
            started.elapsed()
        );
        assert_eq!(out.status.code(), Some(0));
        assert_eq!(after, expected, "{}", stderr(&out));
    }
}

#[test]
fn an_opencode_store_whose_log_was_written_since_is_read() {
    let world = World::new("wal");
    let widget = world.clone("widget");
    let elsewhere = world.root.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let folder = world.sessions("sessions", &[]);
    let db = folder.join("opencode.db");
    opencode(&db, &widget, &elsewhere, "10:12:00", "Tidy the docs.");
    // SQLite writes to the store's log, `opencode.db-wal`, first: the store's
    // own file can be older than the parent while its log is not.
    let store = std::fs::File::options().write(true).open(&db).unwrap();
    let parent = std::time::UNIX_EPOCH
        + std::time::Duration::from_millis(u64::try_from(millis("09:59:00")).unwrap());
    store.set_modified(parent).unwrap();
    drop(store);
    std::fs::write(folder.join("opencode.db-wal"), "").unwrap();
    let (message, out) = world.prepare(&widget, &folder, "Fix.\n", &["message"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        trailers(&message),
        ["Agent-Session: opencode ses_widget (1 message, 2026-10-01 10:12–10:13 UTC)"],
        "{}",
        stderr(&out)
    );
}

#[test]
fn what_a_commit_says_of_its_sessions_is_printed_scrubbed() {
    let world = World::new("scrubbed");
    let widget = world.clone("widget");
    // Anyone can write a trailer: one whose id reads as a key is printed
    // redacted, as everything `messages` prints is.
    let key = ["gh", "p_", "Ab3dE5gH7jK9mN1pQ3sT5vW7yZ9bC1dF3hJ5"].concat();
    let said = format!("Fix.\n\nAgent-Session: claude {key} (1 message, 2026-10-01 10:10 UTC)\n");
    std::fs::write(widget.join("README.md"), "# Widget, fixed\n").unwrap();
    world.git(&widget, &["add", "README.md"]);
    assert!(world
        .git_at(&widget, "10:30:00", &["commit", "-q", "-m", &said])
        .status
        .success());
    let folder = world.sessions("sessions", &[]);
    for json in [true, false] {
        let mut args = vec!["--input", text(&folder), "messages", "--commit", "HEAD"];
        if json {
            args.push("--json");
        }
        let out = world.vessa(&widget, &args);
        assert_eq!(out.status.code(), Some(4), "{}", stderr(&out));
        let printed = format!("{}{}", String::from_utf8_lossy(&out.stdout), stderr(&out));
        assert!(!printed.contains(&key), "{printed}");
        assert!(printed.contains("[redacted]"), "{printed}");
    }
}

/// The message every V1 flow below starts from.
const ORIGINAL_MESSAGE: &str = "Fix the widget.\n";

/// A synthetic Claude transcript whose session id is `id`, with one person's
/// message at 10:05 in `cwd`: the id is written into the JSON escaped, as a
/// transcript holds it, and read back as the raw characters.
fn claude_with_id(id: &str, cwd: &Path) -> String {
    let user = json!({"type":"user","uuid":"u-hostile","sessionId":id,"cwd":text(cwd),
        "timestamp":at("10:05:00"),"entrypoint":"cli","isSidechain":false,
        "message":{"role":"user","content":"Run the checks."}});
    let reply = json!({"type":"assistant","uuid":"a-hostile","requestId":"req_hostile",
        "sessionId":id,"cwd":text(cwd),"timestamp":at("10:05:30"),"isSidechain":false,
        "message":{"id":"msg_01hostile","role":"assistant","model":"demo-model",
            "content":[{"type":"text","text":"Done."}],
            "usage":{"input_tokens":10,"output_tokens":5,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}});
    format!("{user}\n{reply}\n")
}

/// What the message side of the V1 flow made of one hostile id: the hook's
/// exit and both its streams, the commit message it wrote, and every
/// trailer git parses from the committed message — all keys, with no
/// `key=` filter, so a different-key forging cannot hide from a
/// key-filtered check.
struct MessageSide {
    code: Option<i32>,
    stdout: String,
    stderr: String,
    message: String,
    /// Every trailer git parses, any key, one per line.
    parsed: String,
}

/// Run `prepare-commit-msg` on a clone whose one session carries `hostile`
/// as its id, commit the resulting message as git would, and read back what
/// git itself parses of its trailers.
fn message_side_of(name: &str, hostile: &str) -> MessageSide {
    let world = World::new(name);
    let widget = world.clone("widget");
    let folder = world.sessions(
        "sessions",
        &[("hostile.jsonl", claude_with_id(hostile, &widget))],
    );
    let (message, out) = world.prepare(&widget, &folder, ORIGINAL_MESSAGE, &["message"]);
    let file = world.root.join("v1-message");
    std::fs::write(&file, &message).unwrap();
    world.git(
        &widget,
        &["commit", "-q", "--allow-empty", "-F", text(&file)],
    );
    let parsed = world.git(
        &widget,
        &[
            "show",
            "-s",
            "--format=%(trailers:unfold,key_value_separator=%x3a)",
            "HEAD",
            "--",
        ],
    );
    MessageSide {
        code: out.status.code(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: stderr(&out),
        message,
        parsed,
    }
}

/// WP-00 finding V1, message side, ratified D-07 behavior.
///
/// A session id a transcript controls must not reach the commit message as
/// raw lines or as trailers git parses. Two vectors retain the original
/// attack: a same-key forging (an ESC and a newline that forge a second
/// `Agent-Session` line) and a different-key one (a newline that forges a
/// `Signed-off-by` trailer), which any `key=Agent-Session`-filtered check
/// would miss. The assertions are the safety invariants — no control
/// character on either stream or in the message, no attacker-created message
/// line, and no attacker-created trailer, key or value in git's own all-key
/// parse; at most the one intended `Agent-Session` pointer may be emitted,
/// or the id rejected safely with a visible gap.
#[test]
fn a_transcript_controlled_session_id_cannot_inject_lines_or_trailers() {
    // Every violation found, across both vectors, so one run shows them all.
    let mut violations: Vec<String> = Vec::new();
    for (name, hostile) in [
        // An ESC sequence and a newline forging a second Agent-Session line.
        ("same-key", "real\u{1b}[31m\nAgent-Session: claude forged"),
        // A newline forging a trailer of a different key, no controls.
        ("different-key", "real\nSigned-off-by: forged"),
    ] {
        let seen = message_side_of(name, hostile);
        let raw = |text: &str| text.chars().any(|c| c.is_control() && c != '\n');
        if seen.code != Some(0) {
            violations.push(format!(
                "{name}: hook exit {:?}, and it never stops a commit",
                seen.code
            ));
        }
        for (stream, text) in [("stdout", &seen.stdout), ("stderr", &seen.stderr)] {
            if raw(text) {
                violations.push(format!(
                    "{name}: raw control character on hook {stream}: {text:?}"
                ));
            }
        }
        if raw(&seen.message) {
            violations.push(format!(
                "{name}: raw control character in the commit message: {:?}",
                seen.message
            ));
        }
        // No forged message line: every line is blank, the original line,
        // or an Agent-Session pointer line — and at most one pointer line.
        let pointers = seen
            .message
            .lines()
            .filter(|line| line.starts_with("Agent-Session: "))
            .count();
        if pointers > 1 {
            violations.push(format!(
                "{name}: {pointers} Agent-Session pointer lines from one session: {:?}",
                seen.message
            ));
        }
        for line in seen.message.lines() {
            if !line.trim().is_empty()
                && line != ORIGINAL_MESSAGE.trim_end()
                && !line.starts_with("Agent-Session: ")
            {
                violations.push(format!(
                    "{name}: forged message line {line:?} in {:?}",
                    seen.message
                ));
            }
        }
        // Git's own parse, every key: at most one trailer, an Agent-Session
        // one, holding no attacker-created key, value or control character.
        let parsed: Vec<&str> = seen
            .parsed
            .lines()
            .filter(|line| !line.is_empty())
            .collect();
        if parsed.len() > 1 {
            violations.push(format!(
                "{name}: git parses {} trailers from one session: {:?}",
                parsed.len(),
                seen.parsed
            ));
        }
        for line in &parsed {
            if !line.starts_with("Agent-Session:") {
                violations.push(format!(
                    "{name}: git parses an attacker-created trailer key: {line:?}"
                ));
            }
            if line.contains("forged") {
                violations.push(format!(
                    "{name}: git parses an attacker-created trailer value: {line:?}"
                ));
            }
            if raw(line) {
                violations.push(format!(
                    "{name}: raw control character in a parsed trailer: {line:?}"
                ));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "V1: transcript-controlled id reached the commit message:\n{}",
        violations.join("\n")
    );
}

/// WP-00 finding V1, occurrence half, ratified D-07 behavior.
///
/// `post-commit` emits occurrences only for raw trailer values that pass the
/// same grammar, never for words flattened out of a transcript-controlled
/// id. Occurrences are pointers, not causation proof: this test claims no
/// push bypass, only that a transcript-controlled id cannot create
/// occurrences beyond the one intended pointer — emitted, or the id rejected
/// safely with a visible gap.
#[test]
fn a_transcript_controlled_session_id_cannot_forge_occurrences() {
    let world = World::new("v1-id-occurrences");
    let widget = world.clone("widget");
    // A newline followed by a forged trailer, inside the one session id.
    let hostile = "real\nAgent-Session: claude forged";
    let folder = world.sessions(
        "sessions",
        &[("hostile.jsonl", claude_with_id(hostile, &widget))],
    );
    let (message, out) = world.prepare(&widget, &folder, ORIGINAL_MESSAGE, &["message"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    // Commit whatever the hook wrote, as git would, and emit the trace.
    let file = world.root.join("v1-message");
    std::fs::write(&file, &message).unwrap();
    world.git(
        &widget,
        &["commit", "-q", "--allow-empty", "-F", text(&file)],
    );
    let out = world.vessa(&widget, &["hook", "post-commit"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    // Both streams stay terminal-safe, as the message side requires.
    for (stream, text) in [
        ("stdout", String::from_utf8_lossy(&out.stdout).into_owned()),
        ("stderr", stderr(&out)),
    ] {
        assert!(
            !text.chars().any(|c| c.is_control() && c != '\n'),
            "V1: raw control character on post-commit's {stream}: {text:?}"
        );
    }
    let dir = widget.join(".git/false/occurrences");
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    // One session of this clone: at most one occurrence, and none naming a
    // session the transcript injected.
    assert!(
        names.len() <= 1,
        "V1: a transcript-controlled id created extra occurrences: {names:?}"
    );
    assert!(
        !names.iter().any(|name| name.contains("forged")),
        "V1: an occurrence names a session the transcript injected: {names:?}"
    );
}

// ---- the gated pointer emission (CL-02-V V-4, vessa#88) -------------------

/// The pointer files of a clone's store, as (aa folder, file name) pairs.
fn pointer_files(widget: &Path) -> Vec<(String, String)> {
    let store = widget.join(".git/vessa/pointers");
    let mut files = Vec::new();
    for aa in std::fs::read_dir(&store).into_iter().flatten().flatten() {
        for file in std::fs::read_dir(aa.path()).into_iter().flatten().flatten() {
            files.push((
                aa.file_name().to_string_lossy().into_owned(),
                file.file_name().to_string_lossy().into_owned(),
            ));
        }
    }
    files.sort();
    files
}

#[test]
fn post_commit_emits_no_pointer_without_the_gate() {
    // X-2/V-8, the default-path pin: without VESSA_ENVELOPES=1 the hook's
    // artifacts are byte-identical — no pointer store is created, nothing
    // pointer-shaped is said, and the occurrence is exactly as before.
    let world = World::new("gate-off");
    let widget = world.clone("widget");
    world.git(
        &widget,
        &[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "Trace",
            "-m",
            "Agent-Session: claude native",
        ],
    );
    let head = world.git(&widget, &["rev-parse", "HEAD"]);
    let out = world.vessa(&widget, &["hook", "post-commit"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(
        !widget.join(".git/vessa").exists(),
        "no pointer store without the gate"
    );
    assert!(
        !stderr(&out).contains("pointer"),
        "nothing pointer-shaped is said: {}",
        stderr(&out)
    );
    let path = widget
        .join(".git/false/occurrences")
        .join(format!("claude-native-{head}.json"));
    let occurrence: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(occurrence["type"], "session.traced");
    assert_eq!(
        occurrence["data"],
        json!({"agent":"claude", "session":"native", "commit":head})
    );
}

#[test]
fn prepare_commit_msg_writes_byte_identical_messages_under_the_gate() {
    // V-8: the gate changes no trailer byte. The same message and sessions
    // read with the gate off and on produce the same message file, and the
    // prepare path creates no pointer store either way.
    let world = World::new("prepare-gate");
    let widget = world.clone("widget");
    let folder = world.sessions(
        "sessions",
        &[(
            "in-repo.jsonl",
            claude("in-repo", &widget, &[("10:05:00", "Run the checks.")]),
        )],
    );
    let message = "Fix the widget.\n";
    let (after_off, out_off) = world.prepare(&widget, &folder, message, &["message"]);
    let (after_on, out_on) = world.prepare_env(
        &widget,
        &folder,
        message,
        &["message"],
        &[("VESSA_ENVELOPES", "1")],
    );
    assert_eq!(out_off.status.code(), Some(0), "{}", stderr(&out_off));
    assert_eq!(out_on.status.code(), Some(0), "{}", stderr(&out_on));
    assert!(
        trailers(&after_off).len() == 1,
        "the fixture gains a trailer: {after_off:?}"
    );
    assert_eq!(
        after_off, after_on,
        "the gate changes no trailer byte (V-8)"
    );
    assert!(!widget.join(".git/vessa").exists());
}

#[test]
fn post_commit_emits_an_unresolved_pointer_under_the_gate() {
    // Under VESSA_ENVELOPES=1, a commit whose trailer names a session with
    // no head fact emits a `vessa-pointer.v1` envelope, content-addressed at
    // the ratified path and indexed under its single-segment ref; the
    // resolution is said unresolved with its gap, never guessed.
    let world = World::new("gate-on");
    let widget = world.clone("widget");
    world.git(
        &widget,
        &[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "Trace",
            "-m",
            "Agent-Session: claude native",
        ],
    );
    let head = world.git(&widget, &["rev-parse", "HEAD"]);
    let out = world
        .command(env!("CARGO_BIN_EXE_vessa"), &widget)
        .env("VESSA_ENVELOPES", "1")
        .args(["hook", "post-commit"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(
        !stderr(&out).contains("no pointer"),
        "the emission succeeded silently: {}",
        stderr(&out)
    );
    // The store layout: <git-common>/vessa/pointers/<aa>/<sha256>.json,
    // where <aa> is the id's first two hex digits.
    let files = pointer_files(&widget);
    assert_eq!(files.len(), 1, "{files:?}");
    let (aa, name) = &files[0];
    let hex = name.strip_suffix(".json").expect("a .json pointer file");
    assert_eq!(hex.len(), 64, "the file name is the id's full hex");
    assert_eq!(aa, &hex[..2], "the folder is the id's first two hex digits");
    let pointer: Value = serde_json::from_slice(
        &std::fs::read(widget.join(".git/vessa/pointers").join(aa).join(name)).unwrap(),
    )
    .unwrap();
    assert_eq!(pointer["schema"], "vessa-pointer.v1");
    assert_eq!(pointer["id"], format!("sha256:{hex}"));
    assert_eq!(pointer["subject"]["type"], "commit");
    assert_eq!(pointer["subject"]["id"], head);
    assert_eq!(pointer["payload"]["agent"], "claude");
    assert_eq!(pointer["payload"]["session_id"], "native");
    assert_eq!(pointer["payload"]["resolution"], "unresolved");
    assert!(
        pointer["payload"].get("fact_id").is_none(),
        "an unresolved pointer names no fact, never a guess"
    );
    let trailer_sha = pointer["payload"]["trailer_sha256"].as_str().unwrap();
    assert!(
        trailer_sha.starts_with("sha256:") && trailer_sha.len() == 71,
        "the trailer is referenced by content hash: {trailer_sha:?}"
    );
    assert_eq!(pointer["coverage"]["state"], "partial");
    assert_eq!(pointer["coverage"]["gaps"][0]["code"], "unresolved_pointer");
    assert_eq!(pointer["coverage"]["gaps"][0]["scope"], "commit");
    // The single-segment index ref points at the pointer's blob.
    let reference = format!("refs/vessa/pointers/{head}/claude+native");
    assert_eq!(world.git(&widget, &["rev-parse", &reference]).len(), 40);
    // The existing artifact is untouched (V-8): the occurrence is written.
    assert!(widget
        .join(".git/false/occurrences")
        .join(format!("claude-native-{head}.json"))
        .is_file());
}

#[test]
fn post_commit_exits_zero_when_pointer_emission_fails() {
    // V-9, mutation-tested: the pointer store cannot be created (a file
    // blocks <git-common>/vessa), so the emission fails — the hook still
    // exits 0, says so on stderr, and the existing occurrence is written.
    let world = World::new("gate-broken");
    let widget = world.clone("widget");
    world.git(
        &widget,
        &[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "Trace",
            "-m",
            "Agent-Session: claude native",
        ],
    );
    let head = world.git(&widget, &["rev-parse", "HEAD"]);
    std::fs::write(widget.join(".git/vessa"), "blocker").unwrap();
    let out = world
        .command(env!("CARGO_BIN_EXE_vessa"), &widget)
        .env("VESSA_ENVELOPES", "1")
        .args(["hook", "post-commit"])
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "V-9: the hook exits 0 on every path; {}",
        stderr(&out)
    );
    assert!(
        stderr(&out).contains("no pointer written"),
        "the emission failure is said on stderr: {}",
        stderr(&out)
    );
    assert!(
        widget
            .join(".git/false/occurrences")
            .join(format!("claude-native-{head}.json"))
            .is_file(),
        "the existing artifact is unaffected by the pointer failure"
    );
}
