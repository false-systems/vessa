use std::{fs, process::Command};

#[test]
fn offline_snapshot_is_private_partial_and_never_clobbers_a_file() {
    let dir = std::env::temp_dir().join(format!("vessa-cockpit-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let output = dir.join("report.html");
    let mut command = Command::new(env!("CARGO_BIN_EXE_vessa"));
    command
        .current_dir(&dir)
        .env("PATH", &dir)
        .env("XDG_CONFIG_HOME", &dir)
        .args(["cockpit", "--output", "report.html", "<unknown>"]);
    let result = command.output().unwrap();
    assert_eq!(result.status.code(), Some(4), "{result:?}");
    let page = fs::read_to_string(&output).unwrap();
    assert!(page.contains("Partial coverage") && page.contains("&lt;unknown&gt;"));
    assert!(page.contains("ohjaa") && !page.contains("<script"));
    assert!(result.stdout.is_empty());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(output.metadata().unwrap().permissions().mode() & 0o077, 0);
    }
    fs::write(&output, "mine").unwrap();
    assert_eq!(command.output().unwrap().status.code(), Some(1));
    assert_eq!(fs::read_to_string(output).unwrap(), "mine");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn snapshot_is_not_a_json_or_conversation_command() {
    for args in [vec!["--json"], vec!["--input", "ignored"]] {
        let out = Command::new(env!("CARGO_BIN_EXE_vessa"))
            .arg("cockpit")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
    }
}

#[cfg(unix)]
#[test]
fn history_separates_stores_and_never_guesses_a_trace() {
    let dir = std::env::temp_dir().join(format!("vessa-history-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let common = dir.join(".git");
    let events = common.join("false/occurrences");
    let knowledge = dir.join("ohjaa/occurrences");
    fs::create_dir_all(&events).unwrap();
    fs::create_dir_all(&knowledge).unwrap();
    let record = |id: &str, source: &str, kind: &str, data: serde_json::Value| {
        serde_json::json!({
            "id":id,"source":source,"type":kind,"data":data,"timestamp":"2026-01-01T12:00:00Z",
            "severity":"info","schema_id":format!("sdlc.{kind}"),"schema_version":"1"
        })
    };
    let save = |path: &std::path::Path, event: &serde_json::Value| {
        fs::write(
            path.join(format!("{}.json", event["id"].as_str().unwrap())),
            event.to_string(),
        )
        .unwrap();
    };
    let mut accepted = record(
        "accepted-1",
        "ohjaa",
        "knowledge.accepted",
        serde_json::json!({"scope":"mine","kind":"fact","id":"original","body":"secret-body"}),
    );
    save(&knowledge, &accepted);
    accepted["data"]["id"] = "wrong-store".into();
    save(&events, &accepted);
    let run = "a".repeat(64);
    let commit = "b".repeat(40);
    let key = "123-45";
    let mut start = record(
        "work-123-45",
        "toimija",
        "work.started",
        serde_json::json!({"session":key}),
    );
    start["correlation_keys"] = serde_json::json!([key]);
    save(&events, &start);
    let mut check = record(
        &"c".repeat(64),
        "sykli",
        "check.finished",
        serde_json::json!({"run":run,"commit":commit,"dirty":false,"outcome":"failed"}),
    );
    check["correlation_keys"] = serde_json::json!([key]);
    check["causation_id"] = start["id"].clone();
    save(&events, &check);
    let mut traced = record(
        &format!("demo-one-{commit}"),
        "vessa",
        "session.traced",
        serde_json::json!({"agent":"demo","session":"one","operation":key,"commit":commit,"run":run}),
    );
    traced["correlation_keys"] = serde_json::json!([key, "one"]);
    traced["causation_id"] = check["id"].clone();
    save(&events, &traced);
    assert!(Command::new("git")
        .current_dir(&dir)
        .args(["init", "-q"])
        .status()
        .unwrap()
        .success());
    // Keep the installed workflow tools and their real state out of the fixture.
    let git = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|path| path.join("git"))
        .find(|path| path.is_file())
        .unwrap();
    std::os::unix::fs::symlink(git, dir.join("git")).unwrap();
    let snapshot = || {
        let out = Command::new(env!("CARGO_BIN_EXE_vessa"))
            .current_dir(&dir)
            .env("PATH", &dir)
            .env("XDG_CONFIG_HOME", &dir)
            .env("XDG_STATE_HOME", &dir)
            .args(["cockpit", ".", "."])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(4));
        String::from_utf8(out.stdout).unwrap()
    };
    let page = snapshot();
    assert!(page.contains("Knowledge accepted") && page.contains("original"));
    assert!(!page.contains("secret-body") && !page.contains("wrong-store"));
    // An unreadable record could conceal a second check of this run.
    assert!(page.contains("Session one · Check link unavailable"));
    assert!(!page.contains("Session one · failed · Run"));
    fs::rename(events.join("accepted-1.json"), dir.join("rejected.json")).unwrap();
    let page = snapshot();
    assert_eq!(page.matches("Session one · failed · Run").count(), 1);
    assert!(!page.contains("Checks failed"));
    check["id"] = "d".repeat(64).into();
    save(&events, &check);
    let ambiguous = snapshot();
    assert!(!ambiguous.contains("Session one · failed · Run"));
    assert!(ambiguous.contains("Session one · Check link unavailable"));
    assert!(ambiguous.contains("missing or ambiguous trace links"));
    fs::remove_dir_all(dir).unwrap();
}
