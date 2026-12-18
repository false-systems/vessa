//! Emit a `session.traced` occurrence when the hook traces a commit to a
//! session, and nothing else.
//!
//! This is the return of `occurrences` under Leon: vessa writes one
//! occurrence per session the commit hook points to, under the repository's
//! git dir, local-only — a file, no server, no network, no new route out. It
//! is bounded: the directory holds the newest `BUDGET` occurrences, the oldest
//! evicted on every write. A failed write never stops a commit.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use false_protocol::occurrence::{Occurrence, Outcome, Severity};

/// How many occurrences the hook keeps before it evicts the oldest.
const BUDGET: usize = 200;

/// Build the `session.traced` occurrence for one pointer the hook adds.
///
/// The parent commit is the causation (the trace's commit does not exist yet
/// while the hook runs); the session id is the correlation key; the id is the
/// agent, session and parent together, so two commits tracing one session do
/// not collide.
pub(crate) fn session_traced(
    agent: &str,
    session: &str,
    head: Option<&str>,
) -> Result<Occurrence, String> {
    let id = match head {
        Some(head) => format!("{agent}-{session}-{head}"),
        None => format!("{agent}-{session}"),
    };
    let timestamp = {
        let seconds = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_secs() as i64;
        chrono::DateTime::from_timestamp(seconds, 0)
            .ok_or_else(|| "timestamp out of range".to_string())?
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    };
    let mut builder = Occurrence::new("vessa", "session.traced")
        .with_id(&id)
        .with_timestamp(timestamp)
        .with_schema("sdlc.session.traced", "1")
        .severity(Severity::Info)
        .outcome(Outcome::Success)
        .with_correlation_key(session)
        .with_data(serde_json::json!({
            "agent": agent,
            "session": session,
            "commit": head,
        }));
    if let Some(head) = head {
        builder = builder.with_causation(head);
    }
    builder.build().map_err(|error| error.to_string())
}

/// Write the occurrence under `dir`, then evict the oldest so the directory
/// holds at most `BUDGET` files. Best-effort: a failure must never stop a
/// commit.
pub(crate) fn write(dir: &Path, occurrence: &Occurrence) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let bytes = serde_json::to_vec(occurrence).map_err(|error| error.to_string())?;
    let path = dir.join(format!("{}.json", occurrence.id));
    std::fs::write(&path, bytes).map_err(|error| error.to_string())?;
    prune(dir);
    Ok(())
}

/// Evict the oldest files over the budget, newest kept.
fn prune(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let modified = entry.metadata().and_then(|m| m.modified()).ok()?;
            Some((modified, entry.path()))
        })
        .collect();
    files.sort_by_key(|(modified, _)| *modified);
    for (_, path) in files.iter().take(files.len().saturating_sub(BUDGET)) {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_its_agent_session_and_parent() {
        let occurrence = session_traced("claude", "sess-1", Some("deadbeef")).unwrap();
        assert_eq!(occurrence.source, "vessa");
        assert_eq!(occurrence.occurrence_type.as_str(), "session.traced");
        assert_eq!(occurrence.id, "claude-sess-1-deadbeef");
        assert_eq!(occurrence.causation_id.as_deref(), Some("deadbeef"));
        assert_eq!(occurrence.correlation_keys, vec!["sess-1"]);
        assert_eq!(occurrence.schema_id, "sdlc.session.traced");
    }

    #[test]
    fn without_a_parent_it_has_no_causation() {
        let occurrence = session_traced("claude", "sess-1", None).unwrap();
        assert_eq!(occurrence.id, "claude-sess-1");
        assert_eq!(occurrence.causation_id, None);
    }
}
