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
//! network, no new route out. The protocol is vendored at v0.2.1.

pub(crate) mod activity;
mod protocol;
mod sdlc;
pub(crate) mod store;
#[cfg(test)]
#[rustfmt::skip]
#[path = "../vendor/sdlc.v1/vectors.rs"]
mod vectors;

use protocol::{Chain, Occurrence, Outcome, Product, Relation, Severity};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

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
    let mut event = Occurrence::raw(
        product().as_str(),
        "session.traced",
        &id,
        Severity::Info,
        Outcome::Success,
        serde_json::json!({
            "agent": agent,
            "session": session,
            "commit": commit,
        }),
    );
    event.correlation_keys.push(session.into());
    Ok(event)
}

fn digest_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn valid_work_id(id: &str) -> bool {
    id.strip_prefix("wid.").is_some_and(|s| {
        s.len() == 32
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

pub(crate) fn work_id() -> Option<String> {
    std::env::var("TOIMIJA_WORK_ID")
        .ok()
        .filter(|id| valid_work_id(id))
}

pub(crate) fn operation_id(key: &str) -> bool {
    key.split_once('-').is_some_and(|(time, pid)| {
        [time, pid]
            .iter()
            .all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
    })
}

/// Whether a `work.started` from toimija opens this operation at its root:
/// the start every check of the operation is caused by, and the thing a trace
/// ultimately supports.
fn started(events: &[Occurrence], key: &str) -> bool {
    let start_id = format!("work-{key}");
    events.iter().any(|e| {
        e.id == start_id
            && e.source == "toimija"
            && e.occurrence_type == "work.started"
            && e.causation_id.is_none()
            && e.data["session"] == key
            && e.correlation_keys.iter().any(|k| k == key)
    })
}

/// One concluded run and a matching start, never the latest by timestamp.
fn check_for<'a>(events: &'a [Occurrence], key: &str, run: &str) -> Option<&'a Occurrence> {
    let ns = "sdlc.v1";
    if !operation_id(key)
        || !digest_id(run)
        || !sdlc::permits(
            product().as_str(),
            (ns, "trace"),
            (ns, "caused_by"),
            (ns, "check"),
        )
    {
        return None;
    }
    let mut matching = events.iter().filter(|e| {
        e.source == "sykli"
            && e.occurrence_type == "check.finished"
            && e.data["run"].as_str() == Some(run)
    });
    let check = matching.next()?;
    if !matches!(
        check.data["outcome"].as_str()?,
        "passed" | "partial" | "failed" | "cached" | "blocked" | "errored"
    ) {
        return None;
    }
    let start_id = format!("work-{key}");
    if matching.next().is_some()
        || !digest_id(&check.id)
        || !check.correlation_keys.iter().any(|k| k == key)
        || check.causation_id.as_ref() != Some(&start_id)
        || !started(events, key)
    {
        return None;
    }
    Some(check)
}

/// The one `check.finished` this operation caused, when there is exactly one:
/// the check a trace links to when no run is pinned. None for none, or for
/// several (a retried work): the evidence must be unique, never guessed.
/// The chosen check must hold a digest run id, exactly as `check_for`
/// requires of a pinned run: a check whose run is malformed or absent can be
/// linked by no path — the digest refuses the trace it would produce — so
/// the automatic path must not link to it either, and says the link is
/// missing instead.
fn unique_check_for<'a>(events: &'a [Occurrence], key: &str) -> Option<&'a Occurrence> {
    let ns = "sdlc.v1";
    if !operation_id(key)
        || !sdlc::permits(
            product().as_str(),
            (ns, "trace"),
            (ns, "caused_by"),
            (ns, "check"),
        )
        || !started(events, key)
    {
        return None;
    }
    let start_id = format!("work-{key}");
    let mut matching = events.iter().filter(|e| {
        e.source == "sykli"
            && e.occurrence_type == "check.finished"
            && e.causation_id.as_ref() == Some(&start_id)
            && e.correlation_keys.iter().any(|k| k == key)
            && digest_id(&e.id)
            && matches!(
                e.data["outcome"].as_str(),
                Some("passed" | "partial" | "failed" | "cached" | "blocked" | "errored")
            )
    });
    let check = matching.next()?;
    // Several concluded checks: a retried work, ambiguous, never guessed.
    if matching.next().is_some() {
        return None;
    }
    // The run a trace would copy must be a digest id, as the explicit pin
    // requires in `check_for`: a malformed or absent run links by no path.
    check.data["run"]
        .as_str()
        .is_some_and(digest_id)
        .then_some(check)
}

pub(crate) struct Link {
    operation: String,
    check: String,
    run: String,
}

/// The launch handshake, when present and consistent: toimija named the
/// session (`TOIMIJA_SESSION`), the work it started (`TOIMIJA_WORK_STARTED_ID`
/// = `work-<session>`) and the repository it launched in (`TOIMIJA_REPO_ROOT`).
/// This is what makes a commit's trace linkable to its work's check.
pub(crate) fn handshake() -> Option<(String, PathBuf)> {
    let operation = std::env::var("TOIMIJA_SESSION").ok()?;
    let launch = std::env::var_os("TOIMIJA_REPO_ROOT")?;
    if std::env::var("TOIMIJA_WORK_STARTED_ID").ok()? != format!("work-{operation}") {
        return None;
    }
    Some((operation, PathBuf::from(launch)))
}

impl Link {
    /// Select the check to link this commit's trace to, when there is one.
    /// `VESSA_CHECK_RUN` pins the run; without it, the unique check for this
    /// work is used, and only one holding a digest run id qualifies (see
    /// [`unique_check_for`]). None when the launch handshake is absent, the
    /// repository does not match it, the store is partial, or no unique
    /// check exists.
    pub(crate) fn selected(common: &Path, root: &Path) -> Option<Self> {
        let (operation, launch) = handshake()?;
        if std::fs::canonicalize(launch).ok()? != root.canonicalize().ok()? {
            return None;
        }
        let (events, partial) = store::read(common);
        if partial {
            return None;
        }
        let (check, run) = match std::env::var("VESSA_CHECK_RUN").ok() {
            Some(run) => {
                let check = check_for(&events, &operation, &run)?;
                (check, run)
            }
            None => {
                let check = unique_check_for(&events, &operation)?;
                let run = check.data["run"].as_str()?.to_owned();
                (check, run)
            }
        };
        Some(Self {
            operation,
            check: check.id.clone(),
            run,
        })
    }

    pub(crate) fn attach(&self, event: &mut Occurrence) {
        if !event.correlation_keys.contains(&self.operation) {
            event.correlation_keys.push(self.operation.clone());
        }
        event.causation_id = Some(self.check.clone());
        event.data["operation"] = self.operation.clone().into();
        event.data["run"] = self.run.clone().into();
    }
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
/// The hook and the digest check this direction before linking a check.
pub(crate) fn authority() -> [Relation; 2] {
    [
        Relation::new("sdlc.v1", "caused_by").expect("a fixed, valid relation"),
        Relation::new("sdlc.v1", "supports").expect("a fixed, valid relation"),
    ]
}

/// Select one trace, not every retry sharing its operation key. The protocol
/// allows an external parent, but a complete Vessa trace needs the actual
/// check and work start. Missing or ambiguous evidence stays incomplete.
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

/// The only occurrence fields copied into a snapshot. Never forward a
/// producer's free-form data or present a trace as a proof verdict.
#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub(crate) struct Trace {
    pub operation: String,
    pub start: String,
    pub check: String,
    pub run: String,
    pub outcome: String,
    pub trace: String,
    pub agent: String,
    pub session: String,
    pub commit: String,
}

fn project(event: &Occurrence, events: &[Occurrence]) -> Option<Trace> {
    let data = &event.data;
    let key = data["operation"].as_str()?;
    let run = data["run"].as_str()?;
    let check = check_for(events, key, run)?;
    let chain = stack(key, &event.id, events)?;
    if chain.iter().nth(1)?.id != check.id {
        return None;
    }
    let outcome = check.data["outcome"].as_str()?;
    let agent = data["agent"].as_str()?;
    let session = data["session"].as_str()?;
    let commit = data["commit"].as_str()?;
    if !matches!(commit.len(), 40 | 64)
        || !event.correlation_keys.iter().any(|k| k == session)
        || session_traced(agent, session, commit).ok()?.id != event.id
    {
        return None;
    }
    Some(Trace {
        start: chain.root().id.clone(),
        trace: chain.last().id.clone(),
        check: check.id.clone(),
        operation: chain.key,
        run: run.into(),
        outcome: outcome.into(),
        agent: agent.into(),
        session: session.into(),
        commit: commit.into(),
    })
}

pub(crate) fn traces(common: &Path) -> (Vec<Trace>, Option<String>) {
    let (events, mut partial) = store::read(common);
    let mut traces = Vec::new();
    for event in events
        .iter()
        .filter(|e| e.source == "vessa" && e.occurrence_type == "session.traced")
    {
        if event.causation_id.is_none() && event.data.get("operation").is_none() {
            partial |= event.data["link_missing"] == true;
            continue;
        }
        match project(event, &events) {
            Some(trace) => traces.push(trace),
            None => partial = true,
        }
    }
    traces.sort_by(|a, b| a.trace.cmp(&b.trace));
    (
        traces,
        partial
            .then(|| "incomplete traces: unreadable records or missing or ambiguous links".into()),
    )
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
        let mut event = Occurrence::raw(
            source,
            kind,
            id,
            Severity::Info,
            Outcome::Success,
            serde_json::json!({}),
        );
        event.correlation_keys.push(key.into());
        event.causation_id = causation.map(String::from);
        event
    }

    #[test]
    fn a_run_must_be_unique_and_belong_to_this_operation() {
        let run = "1".repeat(64);
        let mut start = occ("work-100-42", "100-42", None, "work.started");
        start.data = serde_json::json!({"session":"100-42"});
        let mut check = occ(
            &"a".repeat(64),
            "100-42",
            Some("work-100-42"),
            "check.finished",
        );
        check.data = serde_json::json!({"run":run});
        let mut events = vec![start, check.clone()];
        assert!(check_for(&events, "100-42", &run).is_none());
        events[1].data["outcome"] = "unrecognized".into();
        assert!(check_for(&events, "100-42", &run).is_none());
        events[1].data["outcome"] = "passed".into();
        assert!(check_for(&events, "100-42", &run).is_some());
        assert!(check_for(&events, "101-43", &run).is_none());
        assert!(check_for(&events, "100-42", &"2".repeat(64)).is_none());
        check.id = "b".repeat(64);
        events.push(check);
        assert!(check_for(&events, "100-42", &run).is_none());
    }

    #[test]
    fn the_unique_check_for_a_work_is_chosen_once_only() {
        let mut start = occ("work-100-42", "100-42", None, "work.started");
        start.data = serde_json::json!({"session":"100-42"});
        let mut one = occ(
            &"a".repeat(64),
            "100-42",
            Some("work-100-42"),
            "check.finished",
        );
        one.data = serde_json::json!({"run":"1".repeat(64), "outcome":"passed"});

        // None without a concluded check for the work.
        assert!(unique_check_for(&[start.clone()], "100-42").is_none());
        // Exactly one concluded check: the unique one.
        assert_eq!(
            unique_check_for(&[start.clone(), one.clone()], "100-42")
                .unwrap()
                .id,
            "a".repeat(64)
        );
        // A second concluded check: ambiguous, never guessed.
        let mut two = occ(
            &"b".repeat(64),
            "100-42",
            Some("work-100-42"),
            "check.finished",
        );
        two.data = serde_json::json!({"run":"2".repeat(64), "outcome":"passed"});
        assert!(unique_check_for(&[start.clone(), one, two], "100-42").is_none());
        // A check of another operation is not this work's.
        let mut other = occ(
            &"c".repeat(64),
            "101-43",
            Some("work-101-43"),
            "check.finished",
        );
        other.data = serde_json::json!({"run":"3".repeat(64), "outcome":"passed"});
        assert!(unique_check_for(&[start, other], "100-42").is_none());
    }

    #[test]
    fn a_unique_check_without_a_digest_run_is_not_linked() {
        let mut start = occ("work-100-42", "100-42", None, "work.started");
        start.data = serde_json::json!({"session":"100-42"});
        let check = |id: &str, data: serde_json::Value| {
            let mut check = occ(id, "100-42", Some("work-100-42"), "check.finished");
            check.data = data;
            check
        };
        // A malformed run: the explicit pin refuses it, and so must the
        // automatic path — before, it linked to it and copied the run.
        let malformed = check(
            &"a".repeat(64),
            serde_json::json!({"run":"not-a-digest", "outcome":"passed"}),
        );
        let events = [start.clone(), malformed.clone()];
        assert!(unique_check_for(&events, "100-42").is_none());
        assert!(check_for(&events, "100-42", "not-a-digest").is_none());
        // A null or absent run is no digest id either.
        for data in [
            serde_json::json!({"run":null, "outcome":"passed"}),
            serde_json::json!({"outcome":"passed"}),
        ] {
            let check = check(&"a".repeat(64), data);
            assert!(unique_check_for(&[start.clone(), check], "100-42").is_none());
        }
        // Ambiguity is still counted over every concluded check: a malformed
        // one beside a valid one leaves the evidence ambiguous, never guessed.
        let valid = check(
            &"b".repeat(64),
            serde_json::json!({"run":"1".repeat(64), "outcome":"passed"}),
        );
        assert!(unique_check_for(&[start, malformed, valid], "100-42").is_none());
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

    /// The canonical payload contract accepts the actual data every
    /// producer path in this tool emits for `session.traced`: the bare
    /// trace, the trace with a selected check linked, and the trace whose
    /// link was requested but not found.
    #[test]
    fn session_traced_payloads_satisfy_the_canonical_contract() {
        // Bare trace: no launch handshake or explicit check requested.
        let bare = session_traced("claude", "native", "deadbeef").unwrap();
        vectors::check_payload("session.traced", &bare.data).unwrap();

        // Linked trace: Link::attach adds operation and run.
        let mut linked = session_traced("claude", "native", "deadbeef").unwrap();
        let link = Link {
            operation: "100-42".into(),
            check: "a".repeat(64),
            run: "1".repeat(64),
        };
        link.attach(&mut linked);
        vectors::check_payload("session.traced", &linked.data).unwrap();
        assert_eq!(linked.data["operation"], "100-42");
        assert_eq!(linked.data["run"], "1".repeat(64));

        // Link requested but not found: link_missing is set instead.
        let mut unlinked = session_traced("claude", "native", "deadbeef").unwrap();
        unlinked.data["link_missing"] = true.into();
        vectors::check_payload("session.traced", &unlinked.data).unwrap();
        assert_eq!(unlinked.data["link_missing"], true);
    }

    /// Every canonical chain case for vessa, run against the real `stack`:
    /// deserialize each event into the production `Occurrence` type, stack
    /// them, and assert success exactly when the case says it is valid.
    #[test]
    fn canonical_chain_cases_match_the_real_stack() {
        let cases = vectors::chain_cases("vessa").unwrap();
        assert_eq!(cases.len(), 6, "expected all six vessa chain cases");
        for case in &cases {
            let name = case["name"].as_str().unwrap();
            let key = case["key"].as_str().unwrap();
            let trace_id = case["trace_id"].as_str().unwrap();
            let expected_valid = case["valid"].as_bool().unwrap();
            let events: Vec<Occurrence> = case["events"]
                .as_array()
                .unwrap()
                .iter()
                .map(|event| {
                    serde_json::from_value(event.clone())
                        .unwrap_or_else(|e| panic!("{name}: invalid event: {e}"))
                })
                .collect();
            let result = stack(key, trace_id, &events);
            assert_eq!(
                result.is_some(),
                expected_valid,
                "{name}: stack returned {}, expected valid={expected_valid}",
                result.is_some()
            );
        }
    }
}
