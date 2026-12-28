//! `vessa line`: what happened, for the person at a terminal's opening.
//!
//! The human view ohjaa once kept moved here (ohjaa's 0.9.0 cut removed it;
//! its step 5 names vessa as the home), built only from what vessa owns:
//! the sessions the agents left on disk. A line
//! reads nothing else — no git, no network, no other tool's state — and it
//! starts nothing.
//!
//! A line is for a person. It prints only when stdout is a terminal and no
//! agent session's marker is set (an agent's shell reads `~/.zshrc` too),
//! once a day or when what it says changes, and it always exits 0: a
//! terminal that cannot say what happened still opens. What could not be
//! read is part of the line, said as that, never an all-clear over a gap.
//!
//! `--always` prints now, whatever the cursor and stdout say — still never
//! under an agent marker — and counts as shown. `--json` prints the
//! `vessa-line.v2` record and changes nothing: inspection moves no cursor.
//!
//! What was shown is kept: the cursor in `$XDG_STATE_HOME/vessa/line.json`
//! (or `~/.local/state/vessa/line.json`), and one record per shown line in
//! `vessa/line-log.jsonl`, the log the human view once wrote, owned here.

use std::ffi::OsString;
use std::io::IsTerminal;
use std::path::PathBuf;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::model;

/// The shells an agent runs its tools in carry these, each set by the agent
/// (or by `toimija run` around it), never by a person's own startup files.
/// A variable a person may set (such as `CODEX_HOME`) is not one. The list
/// ohjaa's human view kept, carried over as it was.
pub const AGENT_MARKERS: [&str; 16] = [
    "TOIMIJA_SESSION",
    "TOIMIJA_RUN",
    // Claude Code.
    "CLAUDECODE",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_SESSION_ID",
    // Codex: its thread and session, its CI mode and sandbox, and the
    // launcher npm installs.
    "CODEX_THREAD_ID",
    "CODEX_SESSION_ID",
    "CODEX_CI",
    "CODEX_SANDBOX",
    "CODEX_SANDBOX_NETWORK_DISABLED",
    "CODEX_MANAGED_BY_NPM",
    // pi.
    "PI_SESSION_ID",
    "PI_CODING_AGENT",
    // opencode.
    "OPENCODE",
    "OPENCODE_SESSION_ID",
    // What Claude Code, pi and opencode set for any tool to read.
    "AI_AGENT",
];

/// The marker an agent's shell carries, when one does.
fn agent_marker(var: impl Fn(&str) -> Option<OsString>) -> Option<&'static str> {
    AGENT_MARKERS
        .iter()
        .find(|marker| var(marker).is_some())
        .copied()
}

/// Whether a person is watching: no agent session's marker is set. Whether
/// stdout is a terminal is the caller's to judge.
pub(crate) fn person_watching(var: impl Fn(&str) -> Option<OsString>) -> bool {
    agent_marker(var).is_none()
}

/// The day's line, as `--json` prints it.
#[derive(Serialize)]
struct Line {
    schema: &'static str,
    /// The UTC day the line speaks for.
    day: String,
    /// Sessions of the day, as `vessa stats` counts them: roots, and
    /// subagents with them.
    sessions: usize,
    subagents: usize,
    /// The gaps the reading said: sources that could not be listed, looked
    /// at or read, and what a reader could not settle, of all that may hold
    /// a session of the day.
    warnings: usize,
    /// Sessions of the day read with limitations.
    limited: usize,
    /// What a terminal shows.
    text: String,
}

/// The cursor: what the person was last shown, and when.
#[derive(Serialize, Deserialize)]
struct Cursor {
    schema: String,
    day: String,
    line: String,
    shown_at: String,
}

const CURSOR_SCHEMA: &str = "vessa-line-cursor.v1";
const LINE_SCHEMA: &str = "vessa-line.v2";
/// How long a collect's word on what waits still rides the line.
const WAITING_WITHIN: chrono::TimeDelta = chrono::TimeDelta::seconds(12 * 3_600);

/// Now, as a UTC time, when the system clock can say one: the crate's
/// clock-less chrono builds `now` from the system clock, as `--since` does.
/// A clock before the epoch or out of range is unknown, never a panic —
/// every caller says the gap instead (CUR-008).
pub(crate) fn now() -> Option<chrono::DateTime<chrono::Utc>> {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs();
    chrono::DateTime::from_timestamp(i64::try_from(seconds).ok()?, 0)
}

/// Run `vessa line`. Always exits 0: a line that cannot be worked out says
/// so, and a terminal opens whatever happened.
pub fn run(paths: &[PathBuf], warnings: &[String], json: bool, always: bool) -> Result<i32> {
    if agent_marker(|name| std::env::var_os(name)).is_some() {
        // An agent's shell gets no line, whatever it asks for.
        return Ok(0);
    }
    let Some(now) = now() else {
        // The clock is unavailable: the line cannot be placed in a day, so
        // it says so and shows nothing, and still exits 0 (CUR-008).
        eprintln!(
            "vessa line: the system clock is unavailable, so the line cannot be placed in time; nothing is shown"
        );
        return Ok(0);
    };
    let today = now.date_naive();
    let (of_the_day, read) = match of_the_day(paths, today) {
        Ok(found) => found,
        Err(error) => {
            eprintln!("vessa line: the sessions cannot be read: {error:#}");
            return Ok(0);
        }
    };
    let mut warnings = warnings.to_vec();
    warnings.extend(read);
    let (sessions, subagents) = model::count(&of_the_day);
    let limited = of_the_day
        .iter()
        .filter(|session| !session.limitations.is_empty())
        .count();
    let text = text(sessions, subagents, warnings.len(), limited);
    let line = Line {
        schema: LINE_SCHEMA,
        day: today.to_string(),
        sessions,
        subagents,
        warnings: warnings.len(),
        limited,
        text: text.clone(),
    };
    if json {
        println!("{}", serde_json::to_string_pretty(&line)?);
        return Ok(0);
    }
    if !always && !std::io::stdout().is_terminal() {
        return Ok(0);
    }
    let shown_at = now.to_rfc3339();
    // What waits for the person rides the line, from the last collect: the
    // terminal opening is where the person actually looks. No process is
    // started here; a snapshot older than half a day says nothing, and the
    // next digest refreshes it. It is part of what the line says, so it is
    // added before the cursor is asked whether the line is due: the cursor
    // keeps the line as shown, and a line compared without it was due at
    // every opening while anything waited.
    let mut text = text;
    if let Some(snapshot) = crate::digest::read_snapshot() {
        let fresh = chrono::DateTime::parse_from_rfc3339(&snapshot.at)
            .ok()
            .is_some_and(|at| now - at.with_timezone(&chrono::Utc) < WAITING_WITHIN);
        // Not all read is said, never read as nothing waiting: the count
        // of what was read is a floor.
        match (fresh, snapshot.waiting_unread.is_some(), snapshot.waiting) {
            (false, ..) | (true, false, 0) => {}
            (true, false, waiting) => {
                text.push_str(&format!(" · {waiting} waiting for you (vessa digest)"));
            }
            (true, true, 0) => {
                text.push_str(" · what waits for you is not all read (vessa digest)")
            }
            (true, true, waiting) => text.push_str(&format!(
                " · at least {waiting} waiting for you (vessa digest)"
            )),
        }
    }
    if !always && !due(cursor().ok().flatten().as_ref(), &line.day, &text) {
        return Ok(0);
    }
    println!("{text}");
    keep(&Cursor {
        schema: CURSOR_SCHEMA.to_owned(),
        day: line.day,
        line: text,
        shown_at,
    });
    Ok(0)
}

/// What the day's line says.
fn text(sessions: usize, subagents: usize, warnings: usize, limited: usize) -> String {
    let mut said = String::new();
    if sessions == 0 {
        said.push_str("no agent sessions recorded today");
    } else {
        let counted = match subagents {
            0 => crate::render::many(sessions, "session"),
            _ => format!(
                "{} · {}",
                crate::render::many(sessions, "session"),
                crate::render::many(subagents, "subagent")
            ),
        };
        said.push_str(&counted);
        said.push_str(" today");
    }
    if warnings > 0 || limited > 0 {
        said.push_str("; not all read: ");
        let mut parts = Vec::new();
        if warnings > 0 {
            parts.push(crate::render::many(warnings, "source warning"));
        }
        if limited > 0 {
            parts.push(format!(
                "{} with limitations",
                crate::render::many(limited, "session")
            ));
        }
        said.push_str(&parts.join(", "));
    }
    said
}

/// The sessions started on `today` (UTC), with the warnings their reading
/// gave. Only what was written since the day began is read
/// ([`crate::import::read_for_day`]); every transcript is read, as every
/// other reader reads them, when a session resumed from an older file.
fn of_the_day(
    paths: &[PathBuf],
    today: chrono::NaiveDate,
) -> Result<(Vec<model::Session>, Vec<String>)> {
    let began = today
        .and_hms_opt(0, 0, 0)
        .expect("midnight is a time")
        .and_utc()
        .fixed_offset();
    let pick = |sessions: &[model::Session]| -> Vec<model::Session> {
        sessions
            .iter()
            .filter(|session| started(session).is_some_and(|day| day == today))
            .cloned()
            .collect()
    };
    let mut day = crate::import::read_for_day(paths, began);
    crate::quarantine_unsafe_sessions(&mut day.report);
    let sessions = pick(&day.report.sessions);
    // Headers alone tell an older transcript's sessions, at little cost.
    let resumed = || {
        let ours: std::collections::HashSet<(&str, &str)> = sessions
            .iter()
            .map(|s| (s.agent.as_str(), s.id.as_str()))
            .collect();
        crate::import::headers_of(&day.older)
            .sessions
            .iter()
            .any(|s| ours.contains(&(s.agent.as_str(), s.id.as_str())))
    };
    if !sessions.is_empty() && !day.older.is_empty() && resumed() {
        let mut report = crate::import::read(paths)?;
        crate::quarantine_unsafe_sessions(&mut report);
        return Ok((pick(&report.sessions), report.warnings));
    }
    Ok((sessions, day.report.warnings))
}

/// A session's start, as a UTC day, when its transcript says one.
fn started(session: &model::Session) -> Option<chrono::NaiveDate> {
    chrono::DateTime::parse_from_rfc3339(session.started_at.as_deref()?)
        .ok()
        .map(|at| at.date_naive())
}

/// The vessa state directory: `$XDG_STATE_HOME` when it names an absolute
/// path, else `$HOME/.local/state`; `None` when neither can be named.
fn state_dir() -> Option<PathBuf> {
    let absolute = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute());
    match absolute {
        Some(state) => Some(state.join("vessa")),
        None => std::env::var_os("HOME").map(|home| {
            PathBuf::from(home)
                .join(".local")
                .join("state")
                .join("vessa")
        }),
    }
}

/// The cursor, when there is one that says what it is. A cursor that cannot
/// be read, or whose schema is not this one's, is said and treated as
/// absent — never silently (CUR-006) — and never fatal: a terminal opens
/// whatever happened.
fn cursor() -> Result<Option<Cursor>> {
    let Some(dir) = state_dir() else {
        return Ok(None);
    };
    let read = std::fs::read_to_string(dir.join("line.json")).or_else(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            Ok(String::new())
        } else {
            Err(error)
        }
    })?;
    if read.is_empty() {
        return Ok(None);
    }
    let cursor: Cursor = match serde_json::from_str(&read) {
        Ok(cursor) => cursor,
        Err(error) => {
            eprintln!(
                "vessa line: the cursor is unreadable ({error}); it is treated as absent, and the line is shown as due"
            );
            return Ok(None);
        }
    };
    if cursor.schema != CURSOR_SCHEMA {
        eprintln!(
            "vessa line: the cursor's schema is not {CURSOR_SCHEMA}; it is treated as absent, and the line is shown as due"
        );
        return Ok(None);
    }
    Ok(Some(cursor))
}

/// Whether the person should see this line: a new day, or a line that
/// changed. A cursor that is not there always says yes.
fn due(cursor: Option<&Cursor>, day: &str, text: &str) -> bool {
    match cursor {
        Some(cursor) => cursor.day != day || cursor.line != text,
        None => true,
    }
}

/// Keep the cursor and append the log. Both are said, never fatal: a
/// terminal opens with or without them.
fn keep(cursor: &Cursor) {
    let Some(dir) = state_dir() else {
        eprintln!("vessa line: neither XDG_STATE_HOME nor HOME names a state directory; the line is not kept");
        return;
    };
    // The cursor is published by the same atomic, no-follow write the
    // snapshot and the digest cursor use: a reader never sees a partial
    // file, which would read as a corrupt cursor (WP-10, CUR-006).
    let bytes = match serde_json::to_vec_pretty(cursor) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("vessa line: the cursor does not serialise ({error}); it is not kept");
            return;
        }
    };
    if let Err(error) = std::fs::create_dir_all(&dir)
        .map_err(anyhow::Error::from)
        .and_then(|()| crate::digest::write(&dir.join("line.json"), &bytes))
    {
        eprintln!(
            "vessa line: the cursor is not kept ({}): {error}",
            dir.join("line.json").display()
        );
        return;
    }
    let log = serde_json::json!({
        "at": cursor.shown_at,
        "day": cursor.day,
        "line": cursor.line,
    });
    use std::io::Write;
    // The log stays one O_APPEND write per line: two terminals opening at
    // once cannot interleave a line, which a read-concat-rename between them
    // could lose. No program reads the log back, so a crash mid-write can at
    // worst leave a partial last line for a person to see.
    let append = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("line-log.jsonl"))
        .and_then(|mut file| writeln!(file, "{log}"));
    if let Err(error) = append {
        eprintln!(
            "vessa line: the line log is not kept ({}): {error}",
            dir.join("line-log.jsonl").display()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_day_says_so_and_gaps_are_never_an_all_clear() {
        let said = text(0, 0, 0, 0);
        assert_eq!(said, "no agent sessions recorded today");
        let said = text(0, 0, 1, 0);
        assert_eq!(
            said,
            "no agent sessions recorded today; not all read: 1 source warning"
        );
    }

    #[test]
    fn today_names_session_families() {
        assert_eq!(text(3, 2, 0, 0), "3 sessions · 2 subagents today");
    }

    #[test]
    fn an_agent_marker_is_one_of_the_agents_own_variables() {
        assert_eq!(
            agent_marker(|name| (name == "CLAUDECODE").then(|| OsString::from("1"))),
            Some("CLAUDECODE")
        );
        assert_eq!(
            agent_marker(|name| (name == "CODEX_HOME").then(|| OsString::from("1"))),
            None
        );
        assert_eq!(agent_marker(|_| None), None);
    }

    #[test]
    fn a_line_is_due_on_a_new_day_or_when_it_changes() {
        let cursor = Cursor {
            schema: CURSOR_SCHEMA.to_owned(),
            day: "2026-11-23".to_owned(),
            line: "1 session today".to_owned(),
            shown_at: "2026-11-23T08:00:00+00:00".to_owned(),
        };
        // The same day, the same line: not due.
        assert!(!due(Some(&cursor), "2026-11-23", "1 session today"));
        // A new day, or a changed line: due.
        assert!(due(Some(&cursor), "2026-11-24", "1 session today"));
        assert!(due(Some(&cursor), "2026-11-23", "2 sessions today"));
        // No cursor at all: due.
        assert!(due(None, "2026-11-23", "1 session today"));
        // A cursor from another schema is no cursor: due.
        let mut other = cursor;
        other.schema = "something-else.v9".to_owned();
        // (read as no cursor by `cursor()`, which refuses it; `due` itself
        // only compares what it was given)
        assert!(due(None, "2026-11-23", "1 session today"));
    }
}
