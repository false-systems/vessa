//! The Occurrence half of vessa under Leon: emit a `session.traced`
//! occurrence when the hook traces a commit to a session, name itself in the
//! protocol and declare its authority, and stack the occurrences of one
//! attempt into causal order.
//!
//! The protocol owns shapes, never decisions: vessa names itself
//! (`Product::new`) and declares the relations it may assert (`caused_by`,
//! `supports`) here, in its own repository, never in the crate.
//!
//! The emission is local-only — a file under the git dir, no server, no
//! network, no new route out. The timestamp and the bounded write come from
//! the protocol.

use false_protocol::occurrence::{Chain, Occurrence, Outcome, Severity};
use false_protocol::semantic::{Product, Relation};

/// Build the `session.traced` occurrence for one commit traced to a session.
///
/// `commit` is the commit's own id; the session id is the correlation key.
/// The causation is left incomplete: the trace's cause is the check that
/// proved the work, named when that occurrence exists, never a bare Git SHA
/// (§6).
pub(crate) fn session_traced(
    agent: &str,
    session: &str,
    commit: &str,
) -> Result<Occurrence, String> {
    let id = format!("{agent}-{session}-{commit}");
    Occurrence::new(product().as_str(), "session.traced")
        .with_id(&id)
        .with_timestamp(false_protocol::occurrence::timestamp_now())
        .with_schema("sdlc.session.traced", "1")
        .severity(Severity::Info)
        .outcome(Outcome::Success)
        .with_correlation_key(session)
        .with_data(serde_json::json!({
            "agent": agent,
            "session": session,
            "commit": commit,
        }))
        .build()
        .map_err(|error| error.to_string())
}

/// vessa's own name in the protocol. It names itself; the protocol owns the
/// shape, never which products exist or what each may assert.
pub(crate) fn product() -> Product {
    Product::new("vessa").expect("the fixed product name is always valid")
}

/// The relations vessa may assert — its authority, declared here in its own
/// repository, never in the crate: a trace may say it was `caused_by` a
/// check, and `supports` a work item (§6).
///
/// Consumed by the first consumer (#50), which checks a fact's relation
/// against this before asserting it; exercised by tests until then.
#[allow(dead_code)]
pub(crate) fn authority() -> [Relation; 2] {
    [
        Relation::new("sdlc.v1", "caused_by").expect("a fixed, valid relation"),
        Relation::new("sdlc.v1", "supports").expect("a fixed, valid relation"),
    ]
}

/// Stack the occurrences of one attempt — one correlation key — into causal
/// order, root first. `None` when the key names no occurrence, or the
/// occurrences do not form one complete path: a missing start, a duplicate
/// id, a fork or a cycle.
///
/// Consumed by the first consumer (#50), which reads an attempt's occurrences
/// back as one chain; exercised by tests until then.
#[allow(dead_code)]
pub(crate) fn stack(key: &str, occurrences: Vec<Occurrence>) -> Option<Chain> {
    Chain::stack(key, occurrences)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_its_agent_session_and_commit() {
        let occurrence = session_traced("claude", "sess-1", "deadbeef").unwrap();
        assert_eq!(occurrence.source, "vessa");
        assert_eq!(occurrence.occurrence_type.as_str(), "session.traced");
        assert_eq!(occurrence.id, "claude-sess-1-deadbeef");
        assert_eq!(occurrence.causation_id, None);
        assert_eq!(occurrence.correlation_keys, vec!["sess-1"]);
        assert_eq!(occurrence.schema_id, "sdlc.session.traced");
    }

    /// One occurrence of the chain the spec names end-to-end: a work item, a
    /// check that proved it, a commit traced to a session.
    fn occ(id: &str, key: &str, causation: Option<&str>, kind: &str) -> Occurrence {
        let mut o = Occurrence::new("test", kind)
            .with_id(id)
            .with_timestamp("2026-01-01T00:00:00Z")
            .with_schema("sdlc", "1")
            .with_correlation_key(key);
        if let Some(c) = causation {
            o = o.with_causation(c);
        }
        o.build().unwrap()
    }

    #[test]
    fn names_itself_vessa() {
        assert_eq!(product().as_str(), "vessa");
    }

    #[test]
    fn declares_caused_by_and_supports_as_its_authority() {
        let authority = authority();
        let names: Vec<&str> = authority.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["caused_by", "supports"]);
        assert!(authority.iter().all(|r| r.namespace == "sdlc.v1"));
    }

    #[test]
    fn stacks_one_attempt_root_first_by_causation() {
        let work = occ("work-1", "attempt-1", None, "work.started");
        let check = occ("check-1", "attempt-1", Some("work-1"), "check.finished");
        let trace = occ("trace-1", "attempt-1", Some("check-1"), "session.traced");
        let chain = stack(
            "attempt-1",
            vec![trace.clone(), work.clone(), check.clone()],
        )
        .unwrap();
        let ids: Vec<&str> = chain.iter().map(|o| o.id.as_str()).collect();
        assert_eq!(ids, ["work-1", "check-1", "trace-1"]);
        assert_eq!(chain.root().id, "work-1");
        assert_eq!(chain.last().id, "trace-1");
    }

    #[test]
    fn a_fork_a_cycle_or_a_missing_key_stacks_nothing() {
        // A fork: one work, two checks it caused — not one linear path.
        let work = occ("work-1", "attempt-1", None, "work.started");
        let check_a = occ("check-1", "attempt-1", Some("work-1"), "check.finished");
        let check_b = occ("check-2", "attempt-1", Some("work-1"), "check.finished");
        assert!(stack("attempt-1", vec![work, check_a, check_b]).is_none());

        // A cycle: each names the other as its cause.
        let a = occ("a", "attempt-1", Some("b"), "check.finished");
        let b = occ("b", "attempt-1", Some("a"), "check.finished");
        assert!(stack("attempt-1", vec![a, b]).is_none());

        // A key that names no occurrence.
        let work = occ("work-1", "attempt-1", None, "work.started");
        assert!(stack("attempt-2", vec![work]).is_none());
    }
}
