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
    // The store uses the occurrence id as a filename. Replayed trailers
    // need the same privacy check as new pointers, for both fields.
    for field in [agent, session] {
        if field.is_empty()
            || field.contains([':', '/', '\\'])
            || field.chars().any(|c| c.is_control() || c.is_whitespace())
            || !crate::team::plain_id(field)
        {
            return Err("invalid agent or session id in Agent-Session trailer".into());
        }
    }
    if commit.is_empty() || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid commit id".into());
    }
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

/// Select one trace, not every retry sharing its operation key. The protocol
/// allows an external parent, but a complete Vessa trace needs the actual
/// check and work start. Missing or ambiguous evidence stays incomplete.
#[allow(dead_code)]
pub(crate) fn stack(key: &str, trace_id: &str, occurrences: &[Occurrence]) -> Option<Chain> {
    let find = |id: &str, source: &str, kind: &str| {
        let mut matches = occurrences
            .iter()
            .filter(|o| o.id == id && o.correlation_keys.iter().any(|k| k == key));
        let event = matches.next()?;
        if matches.next().is_some()
            || event.source != source
            || event.occurrence_type.as_str() != kind
        {
            return None;
        }
        Some(event)
    };
    let trace = find(trace_id, product().as_str(), "session.traced")?;
    let check = find(trace.causation_id.as_deref()?, "sykli", "check.finished")?;
    let start = find(check.causation_id.as_deref()?, "toimija", "work.started")?;
    if start.causation_id.is_some() {
        return None;
    }
    Chain::stack(key, vec![start.clone(), check.clone(), trace.clone()])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trace_requires_plain_agent_and_session_ids() {
        for id in ["", "two words", "a/b", r"a\b", "a:b", ".hidden"] {
            assert!(session_traced(id, "sess", "deadbeef").is_err(), "{id}");
            assert!(session_traced("claude", id, "deadbeef").is_err(), "{id}");
        }
    }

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
        let source = match kind {
            "work.started" => "toimija",
            "check.finished" => "sykli",
            "session.traced" => "vessa",
            _ => panic!("unexpected test event {kind}"),
        };
        let mut builder = Occurrence::new(source, kind)
            .with_id(id)
            .with_timestamp("2026-01-01T00:00:00Z")
            .with_schema(format!("sdlc.{kind}"), "1")
            .with_correlation_key(key);
        if let Some(c) = causation {
            builder = builder.with_causation(c);
        }
        builder.build().unwrap()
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
        let chain = stack("attempt-1", "trace-1", &[trace, work, check]).unwrap();
        let ids: Vec<&str> = chain.iter().map(|o| o.id.as_str()).collect();
        assert_eq!(ids, ["work-1", "check-1", "trace-1"]);
        assert_eq!(chain.root().id, "work-1");
        assert_eq!(chain.last().id, "trace-1");
    }

    #[test]
    fn selects_each_retry_from_the_same_unordered_operation() {
        let events = [
            occ("trace-b", "op", Some("b"), "session.traced"),
            occ("a", "op", Some("start"), "check.finished"),
            occ("start", "op", None, "work.started"),
            occ("trace-a", "op", Some("a"), "session.traced"),
            occ("b", "op", Some("start"), "check.finished"),
        ];
        for (trace, check) in [("trace-a", "a"), ("trace-b", "b")] {
            let chain = stack("op", trace, &events).unwrap();
            let ids: Vec<_> = chain.iter().map(|o| o.id.as_str()).collect();
            assert_eq!(ids, ["start", check, trace]);
        }
        // A missing check on one branch doesn't hide the other attempt.
        assert!(stack("op", "trace-b", &events[..4]).is_none());
        assert!(stack("op", "trace-a", &events[..4]).is_some());
    }

    #[test]
    fn an_unlinked_commit_trace_is_not_a_complete_attempt() {
        let trace = session_traced("claude", "sess", "deadbeef").unwrap();
        assert!(stack("sess", &trace.id, std::slice::from_ref(&trace)).is_none());
    }

    #[test]
    fn incomplete_or_ambiguous_evidence_is_not_a_trace() {
        let start = occ("start", "op", None, "work.started");
        let check = occ("check", "op", Some("start"), "check.finished");
        let trace = occ("trace", "op", Some("check"), "session.traced");
        let path = [start.clone(), check.clone(), trace.clone()];
        assert!(stack("op", "trace", &path[1..]).is_none());
        assert!(stack("op", "trace", &path[..2]).is_none());
        assert!(stack("other", "trace", &path).is_none());
        assert!(stack("op", "missing", &path).is_none());
        let mut duplicate = path.to_vec();
        duplicate.push(check.clone());
        assert!(stack("op", "trace", &duplicate).is_none());

        let mut wrong_producer = check.clone();
        wrong_producer.source = "vessa".into();
        for wrong in [
            wrong_producer,
            occ("check", "other", Some("start"), "check.finished"),
            occ("check", "op", Some("start"), "work.started"),
            occ("check", "op", Some("trace"), "check.finished"),
        ] {
            assert!(stack("op", "trace", &[start.clone(), wrong, trace.clone()]).is_none());
        }
        let cycle = occ("start", "op", Some("trace"), "work.started");
        assert!(stack("op", "trace", &[cycle, check, trace]).is_none());
    }
}
