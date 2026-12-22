//! Retained Leon history. Keep free-form producer data out of the report.
use super::{project, session_traced, store, Occurrence};
use chrono::{DateTime, Utc};
use std::path::Path;

pub(crate) struct Event {
    pub at: DateTime<Utc>,
    pub source: String,
    pub place: String,
    pub title: String,
    pub detail: String,
}

pub(crate) fn local(common: &Path, repo: &str) -> (Vec<Event>, bool) {
    activity(store::read(common), repo)
}

pub(crate) fn knowledge(home: &Path) -> (Vec<Event>, bool) {
    activity(store::knowledge(home), "Machine")
}

fn activity((records, mut partial): (Vec<Occurrence>, bool), place: &str) -> (Vec<Event>, bool) {
    let mut events = Vec::new();
    // Missing files can mask a duplicate run. Only a complete store read
    // can establish uniqueness, independently of any one trace's validity.
    let evidence = if partial { &[][..] } else { &records[..] };
    for record in &records {
        match summarize(record, evidence, place, &mut partial) {
            Some(event) => events.push(event),
            None => partial = true,
        }
    }
    (events, partial)
}

fn summarize(
    e: &Occurrence,
    records: &[Occurrence],
    place: &str,
    partial: &mut bool,
) -> Option<Event> {
    let field = |key: &str| e.data[key].as_str().filter(|s| !s.is_empty());
    let (title, detail) = match e.occurrence_type.as_str() {
        "work.started" => (
            "Session started".into(),
            format!("Session {}", field("session")?),
        ),
        "check.finished" => {
            let outcome = field("outcome")?;
            if !matches!(
                outcome,
                "passed" | "partial" | "failed" | "cached" | "blocked" | "errored"
            ) {
                return None;
            }
            let subject = if e.data["dirty"].as_bool()? {
                format!("Uncommitted tree {}", field("tree")?)
            } else if let Some(commit) = field("commit") {
                format!("Commit {commit}")
            } else {
                format!("Tree {}", field("tree")?)
            };
            (
                format!("Check {outcome}"),
                format!("{subject} · Run {}", field("run").unwrap_or("not recorded")),
            )
        }
        "review.verdict" => (
            format!("Review · {}", field("verdict")?),
            format!("Commit {} · Base {}", field("commit")?, field("base")?),
        ),
        "land.merged" => (
            format!("Merged #{}", e.data["pr"].as_u64()?),
            format!("{} · Commit {}", field("target")?, field("commit")?),
        ),
        "session.traced" => {
            let commit = field("commit")?;
            let agent = field("agent")?;
            let session = field("session")?;
            if !matches!(commit.len(), 40 | 64)
                || session_traced(agent, session, commit).ok()?.id != e.id
            {
                return None;
            }
            // Losing the check does not invalidate the commit's own pointer.
            let link = if let Some(t) = project(e, records) {
                format!("{} · Run {} · Operation {}", t.outcome, t.run, t.operation)
            } else if e.causation_id.is_some()
                || e.data.get("operation").is_some()
                || e.data.get("run").is_some()
                || e.data["link_missing"] == true
            {
                *partial = true;
                "Check link unavailable".into()
            } else {
                "No check linked".into()
            };
            (
                format!("Commit {} · {agent}", &commit[..8]),
                format!("Commit {commit} · Session {session} · {link}"),
            )
        }
        "knowledge.proposed" | "knowledge.accepted" => (
            format!(
                "Knowledge {}",
                e.occurrence_type.strip_prefix("knowledge.")?
            ),
            format!(
                "{} · {} · {}",
                field("scope")?,
                field("kind")?,
                field("id")?
            ),
        ),
        _ => return None,
    };
    Some(Event {
        at: DateTime::parse_from_rfc3339(&e.timestamp).ok()?.to_utc(),
        source: e.source.clone(),
        place: place.into(),
        title,
        detail,
    })
}
