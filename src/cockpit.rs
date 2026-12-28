//! A point-in-time local view, not a collection, control plane or proof.
mod view;

use crate::{digest::output_within, occurrence::activity};
use anyhow::{Context, Result};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

#[derive(Default)]
struct Snapshot {
    repos: Vec<String>,
    sessions: BTreeMap<String, Session>,
    branches: Vec<Branch>,
    attention: Vec<Item>,
    events: Vec<activity::Event>,
    gaps: Vec<String>,
}

struct Session {
    program: String,
    active: bool,
    work: Option<String>,
    repos: Vec<String>,
}

struct Branch {
    repo: String,
    name: String,
    commit: String,
    proof: String,
    review: String,
    approval: String,
    current: bool,
}

struct Item {
    title: String,
    subject: String,
    command: &'static str,
    urgent: bool,
}

pub(crate) fn run(mut paths: Vec<PathBuf>, output: Option<PathBuf>) -> Result<i32> {
    if paths.is_empty() {
        paths.push(PathBuf::from("."));
    }
    let mut snapshot = Snapshot::default();
    let mut seen = HashSet::new();
    for path in paths {
        let Some((root, common)) = clone_dirs(&path) else {
            snapshot.gaps.push(format!(
                "{}: git could not identify a worktree",
                path.display()
            ));
            continue;
        };
        if !seen.insert(common.clone()) {
            continue;
        }
        let repo = basename(&root).unwrap_or("repository");
        let mut name = repo.to_owned();
        let mut index = 1;
        while snapshot.repos.contains(&name) {
            index += 1;
            name = format!("{repo} ({index})");
        }
        snapshot.report(
            &root,
            &name,
            "toimija",
            &["sessions", "--json"],
            Snapshot::sessions,
        );
        snapshot.report(
            &root,
            &name,
            "sykli",
            &["status", "--json"],
            Snapshot::checks,
        );
        snapshot.history(&name, activity::local(&common, &name));
        snapshot.repos.push(name);
    }
    snapshot.report(
        Path::new("."),
        "Machine",
        "ohjaa",
        &["review", "--list", "--json"],
        Snapshot::decisions,
    );
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|p| !p.is_empty())
                .map(|p| PathBuf::from(p).join(".config"))
        });
    match config {
        Some(dir) => snapshot.history("Ohjaa", activity::knowledge(&dir.join("ohjaa"))),
        None => snapshot
            .gaps
            .push("Ohjaa: no configuration directory".into()),
    }
    snapshot.attention.sort_by_key(|item| !item.urgent);
    snapshot.events.sort_by_key(|e| std::cmp::Reverse(e.at));
    let page = view::html(&snapshot);
    if let Some(path) = output {
        let mut options = std::fs::OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options
            .open(&path)
            .with_context(|| format!("cannot create {}", path.display()))?
            .write_all(page.as_bytes())?;
    } else {
        std::io::stdout().lock().write_all(page.as_bytes())?;
    }
    if snapshot.gaps.is_empty() {
        Ok(0)
    } else {
        eprintln!("vessa cockpit: partial coverage; see source warnings in the report");
        Ok(4)
    }
}

fn basename(path: &Path) -> Option<&str> {
    path.file_name()?.to_str()
}

fn local(cwd: &Path, program: &str, args: &[&str]) -> Result<std::process::Output, String> {
    let mut cmd = Command::new(program);
    cmd.current_dir(cwd).args(args);
    for key in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_INDEX_FILE",
    ] {
        cmd.env_remove(key);
    }
    output_within(cmd, Duration::from_secs(30))
}

fn clone_dirs(path: &Path) -> Option<(PathBuf, PathBuf)> {
    let output = local(
        path,
        "git",
        &[
            "rev-parse",
            "--path-format=absolute",
            "--show-toplevel",
            "--git-common-dir",
        ],
    )
    .ok()?;
    if !output.status.success() {
        return None;
    }
    let mut lines = std::str::from_utf8(&output.stdout).ok()?.lines();
    let root = PathBuf::from(lines.next()?);
    let common = PathBuf::from(lines.next()?);
    (lines.next().is_none() && root.is_absolute() && common.is_absolute()).then_some((root, common))
}

impl Snapshot {
    fn history(&mut self, place: &str, (events, partial): (Vec<activity::Event>, bool)) {
        self.events.extend(events);
        if partial {
            self.gaps.push(format!(
                "{place}: unreadable events or missing or ambiguous trace links"
            ));
        }
    }

    fn report(
        &mut self,
        cwd: &Path,
        place: &str,
        program: &str,
        args: &[&str],
        read: fn(&mut Self, &str, &Value) -> Option<()>,
    ) {
        let source = format!("{place} · {program}");
        let output = match local(cwd, program, args) {
            Ok(out) => out,
            Err(error) => {
                self.gaps.push(format!("{source}: {error}"));
                return;
            }
        };
        if !output.status.success() {
            self.gaps.push(format!(
                "{source}: {} · {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            ));
            if output.status.code() != Some(4) {
                return;
            }
        }
        if serde_json::from_slice(&output.stdout)
            .ok()
            .and_then(|v| read(self, place, &v))
            .is_none()
        {
            self.gaps
                .push(format!("{source}: incomplete or unrecognized report"));
        }
    }

    // A broken sibling is not evidence that the rest of the queue is empty.
    fn rows(
        &mut self,
        place: &str,
        kind: &str,
        rows: &Value,
        mut read: impl FnMut(&mut Self, &Value) -> Option<()>,
    ) {
        let Some(rows) = rows.as_array() else {
            self.gaps
                .push(format!("{place}: missing or invalid {kind} list"));
            return;
        };
        for (index, row) in rows.iter().enumerate() {
            if read(self, row).is_none() {
                self.gaps
                    .push(format!("{place}: unreadable {kind} row {}", index + 1));
            }
        }
    }

    fn sessions(&mut self, repo: &str, v: &Value) -> Option<()> {
        // E-11, the owner's OQ-5 answer (WP-12-V): `toimija sessions
        // --json` is unversioned today; the versioned form names itself
        // `"schema": "toimija-sessions.v1"`. Both are read; a document
        // naming any other schema is one vessa cannot read — the caller
        // says so as a gap, and no field is parsed from it.
        if let Some(schema) = v.get("schema") {
            if schema != "toimija-sessions.v1" {
                return None;
            }
        }
        if v["coverage"]["status"] != "available" {
            let reason = v["coverage"]["reason"]
                .as_str()
                .unwrap_or("incomplete session scan");
            self.gaps.push(format!("{repo} · toimija: {reason}"));
        }
        self.rows(
            repo,
            "Toimija warning",
            &v["warnings"],
            |snapshot, warning| {
                snapshot.attention.push(Item {
                    title: format!("{repo} · Session notice"),
                    subject: warning["message"].as_str()?.into(),
                    command: "toimija sessions",
                    urgent: false,
                });
                Some(())
            },
        );
        for rows in std::iter::once(&v["sessions"]).chain(v.get("elsewhere")) {
            self.rows(repo, "Toimija session", rows, |snapshot, s| {
                let active = match s["liveness"].as_str()? {
                    "active" => true,
                    "stale" => false,
                    _ => return None,
                };
                let program = basename(Path::new(s["agent"][0].as_str()?))?;
                let session = snapshot
                    .sessions
                    .entry(s["id"].as_str()?.into())
                    .or_insert_with(|| Session {
                        program: program.into(),
                        active,
                        work: s["work"].as_str().map(String::from),
                        repos: vec![],
                    });
                session.repos.push(repo.into());
                Some(())
            });
        }
        Some(())
    }

    fn decisions(&mut self, place: &str, v: &Value) -> Option<()> {
        if v["schema"] != "ohjaa-pending.v1" {
            return None;
        }
        self.rows(
            place,
            "Ohjaa warning",
            &v["unreadable"],
            |snapshot, error| {
                snapshot.gaps.push(format!("Ohjaa: {}", error.as_str()?));
                Some(())
            },
        );
        self.rows(place, "Ohjaa proposal", &v["waiting"], |snapshot, w| {
            snapshot.attention.push(Item {
                title: format!("Review {} · {}", w["kind"].as_str()?, w["id"].as_str()?),
                subject: format!(
                    "Ohjaa · {} scope · machine-wide queue",
                    w["scope"].as_str()?
                ),
                command: "ohjaa review --list",
                urgent: false,
            });
            Some(())
        });
        Some(())
    }

    fn checks(&mut self, repo: &str, v: &Value) -> Option<()> {
        if v["schema"] != "sykli-branch-status.v1" {
            return None;
        }
        self.rows(
            repo,
            "Sykli warning",
            &v["warnings"],
            |snapshot, warning| {
                snapshot
                    .gaps
                    .push(format!("{repo} · sykli: {}", warning.as_str()?));
                Some(())
            },
        );
        self.rows(repo, "Sykli branch", &v["branches"], |snapshot, b| {
            snapshot.branch(repo, b)
        });
        Some(())
    }

    fn branch(&mut self, repo: &str, b: &Value) -> Option<()> {
        let current = b["current"].as_bool()?;
        let ahead = b["ahead"].as_u64();
        if !current && ahead == Some(0) {
            return Some(());
        }
        let name = b["branch"].as_str()?;
        let commit = b["commit"].as_str()?;
        let proof = b["proof"].as_str().unwrap_or("unknown");
        let review = b["review"].as_str().unwrap_or("unknown");
        let approval = b["land"]["approval"].as_str().unwrap_or("unknown");
        let subject = format!("{repo} / {name}");
        let behind = b["behind"].as_u64();
        let standing_known = match (ahead, behind) {
            (Some(0), Some(_)) => approval == "-" && review == "-",
            (Some(_), Some(0)) => {
                b["land"]["needs"]["review"].is_boolean()
                    && matches!(approval, "needed" | "stale" | "not-needed" | "approved")
                    && review != "-"
            }
            (Some(_), Some(_)) => approval == "behind",
            _ => false,
        };
        if !standing_known
            || !matches!(proof, "proven" | "none" | "failed" | "conflict" | "pending")
            || !matches!(
                review,
                "fine" | "look" | "blocking" | "overruled" | "stale" | "no-evidence" | "none" | "-"
            )
        {
            self.gaps
                .push(format!("{subject}: incomplete branch status"));
        }
        let mut item = |title: &str, urgent| {
            self.attention.push(Item {
                title: title.into(),
                subject: subject.clone(),
                command: "sykli status",
                urgent,
            })
        };
        match proof {
            "failed" => item("Checks failed", true),
            "conflict" => item("Conflicting checks", true),
            _ => (),
        }
        if ahead.is_some_and(|n| n > 0) {
            match review {
                "blocking" => item("Blocking review", true),
                "look" => item("Review flagged for a look", false),
                "stale" | "no-evidence" | "none" if b["land"]["needs"]["review"] == true => {
                    item("Review required", false)
                }
                _ => (),
            }
            if matches!(approval, "needed" | "stale") {
                item("Person’s approval needed", false);
            }
        }
        self.branches.push(Branch {
            repo: repo.into(),
            name: name.into(),
            commit: commit.into(),
            proof: proof.into(),
            review: review.into(),
            approval: approval.into(),
            current,
        });
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_bad_row_does_not_hide_other_work_or_leak_free_text() {
        let mut s = Snapshot::default();
        let v = json!({"coverage":{"status":"degraded"},"warnings":[{"message":"overlap <script>"}],
            "sessions":[{}],"elsewhere":[{"id":"100-42","liveness":"active","work":"fix&test",
            "agent":["/private/tool","not-for-display"],"intent":"not-for-display"}]});
        s.sessions("example", &v);
        s.sessions("another", &v);
        s.decisions(
            "Machine",
            &json!({"schema":"ohjaa-pending.v1","unreadable":["one gap"],
            "waiting":[{"kind":"lesson","scope":"mine","id":"tip","title":"not-for-display"}]}),
        )
        .unwrap();
        let page = view::html(&s);
        assert!(page.contains("Partial coverage") && page.contains("one gap"));
        assert!(page.contains("example, another") && page.contains("fix&amp;test"));
        assert_eq!(page.matches("Session 100-42").count(), 1);
        assert!(page.contains("Review lesson · tip") && page.contains("overlap &lt;script&gt;"));
        assert!(
            !page.contains("not-for-display")
                && !page.contains("/private")
                && !page.contains("<script>")
        );
    }

    #[test]
    fn incomplete_warning_lists_do_not_swallow_results() {
        let mut s = Snapshot::default();
        s.sessions(
            "repo",
            &json!({"coverage":{"status":"available"},"warnings":false,
            "sessions":[{"id":"100-42","liveness":"active","agent":["demo"]}]}),
        );
        s.checks(
            "repo",
            &json!({"schema":"sykli-branch-status.v1","branches":[
            {"current":true,"branch":"main","commit":"abc","proof":"failed","review":"-",
            "land":{"approval":"-"},"ahead":0,"behind":0}]}),
        );
        s.decisions(
            "Machine",
            &json!({"schema":"ohjaa-pending.v1",
            "waiting":[{"kind":"lesson","id":"tip","scope":"mine"}]}),
        );
        assert_eq!(s.sessions.len(), 1);
        assert_eq!(s.attention.len(), 2);
        assert_eq!(s.gaps.len(), 3);
    }

    #[test]
    fn an_unknown_review_requirement_is_not_a_clear_queue() {
        let mut s = Snapshot::default();
        s.branch(
            "repo",
            &json!({"current":true,"branch":"task","commit":"abc","proof":"proven",
            "review":"none","ahead":1,"behind":0,"land":{"approval":"not-needed","needs":null}}),
        )
        .unwrap();
        assert!(!s.gaps.is_empty());
    }

    #[test]
    fn only_status_not_history_or_branch_age_requests_attention() {
        let mut s = Snapshot::default();
        assert!(s
            .checks("repo", &json!({"schema":"other","branches":[]}))
            .is_none());
        let mut b = json!({"branch":"fix","current":true,"commit":"abcdef","proof":"failed",
            "review":"none","ahead":1,"behind":0,"land":{"approval":"needed","needs":{"review":true}}});
        let mut rows = vec![b.clone()];
        b["current"] = false.into();
        b["ahead"] = 0.into();
        rows.push(b.clone());
        b["ahead"] = 1.into();
        b["behind"] = 1.into();
        b["land"] = json!({"approval":"behind","needs":null});
        b["proof"] = "proven".into();
        rows.push(b);
        s.checks(
            "repo",
            &json!({"schema":"sykli-branch-status.v1","warnings":[],"branches":rows}),
        )
        .unwrap();
        assert_eq!(s.branches.len(), 2);
        assert_eq!(s.attention.len(), 3);
        assert!(s.attention[0].urgent);
        assert!(s.gaps.is_empty());
    }

    #[test]
    fn sessions_dual_reads_the_unversioned_and_v1_documents() {
        // E-11, the owner's OQ-5 answer (WP-12-V): the unversioned
        // document toimija emits today and the versioned
        // `toimija-sessions.v1` one are both read; any other schema
        // name — or a schema that is not a string — is refused, never
        // parsed field by field.
        let row = || {
            json!({"coverage":{"status":"available"},"warnings":[],
            "sessions":[{"id":"100-42","liveness":"active","agent":["demo"]}]})
        };
        let mut s = Snapshot::default();
        assert!(s.sessions("repo", &row()).is_some());
        let mut versioned = row();
        versioned["schema"] = json!("toimija-sessions.v1");
        assert!(s.sessions("repo", &versioned).is_some());
        assert_eq!(s.sessions.len(), 1);
        assert!(s.gaps.is_empty());
        for schema in [json!("toimija-sessions.v2"), json!("other"), json!(42)] {
            let mut foreign = row();
            foreign["schema"] = schema;
            let mut s = Snapshot::default();
            assert!(s.sessions("repo", &foreign).is_none());
            assert!(s.sessions.is_empty() && s.gaps.is_empty());
        }
    }
}
