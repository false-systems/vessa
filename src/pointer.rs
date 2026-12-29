//! Pointer envelopes: a commit's `Agent-Session` trailer, resolved.
//!
//! Implements the ratified CL-02-V V-4 (owner record 2026-12-28, vessa#86):
//! `vessa-pointer.v1`, subject = commit, payload {trailer_sha256, fact_id,
//! agent, session_id, resolution: resolved/unresolved/ambiguous}. The
//! trailer stays the on-commit artifact; the pointer links the commit to a
//! session-fact envelope id, and the resolution from the trailer's native
//! id to that envelope is explicit — unresolved or ambiguous ids create
//! gaps rather than guesses (design §6.3). A pointer is not proof that the
//! session caused the commit.
//!
//! Like the session facts, the pointer carries safe identifiers only (V-2,
//! X-6): no message text, no path, no machine name — the trailer is
//! referenced by its content hash, never embedded. Everything rides the
//! default-off shadow gate (X-2); the hook's trailer writing is unchanged
//! (V-8) and never blocked by a pointer failure (V-9).

use serde_json::{Map, Value};

use crate::envelope::{self, Gap};

/// The schema ID of the pointer envelope; also its identity domain (OQ-2).
pub const POINTER_SCHEMA: &str = "vessa-pointer.v1";

/// How the trailer's native session id resolved to a session-fact envelope
/// (V-4): `resolved` to exactly one fact, `unresolved` to none, `ambiguous`
/// to more than one — said, never guessed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    Resolved,
    Unresolved,
    Ambiguous,
}

impl Resolution {
    /// The token the envelope carries.
    pub fn token(self) -> &'static str {
        match self {
            Resolution::Resolved => "resolved",
            Resolution::Unresolved => "unresolved",
            Resolution::Ambiguous => "ambiguous",
        }
    }

    /// Read a token back, fail-closed (X-5).
    pub fn from_token(token: &str) -> Option<Self> {
        match token {
            "resolved" => Some(Resolution::Resolved),
            "unresolved" => Some(Resolution::Unresolved),
            "ambiguous" => Some(Resolution::Ambiguous),
            _ => None,
        }
    }

    /// The gap token a non-resolved resolution is said with (V-7).
    fn gap_code(self) -> Option<&'static str> {
        match self {
            Resolution::Resolved => None,
            Resolution::Unresolved => Some(envelope::gap_code::UNRESOLVED_POINTER),
            Resolution::Ambiguous => Some(envelope::gap_code::AMBIGUOUS_POINTER),
        }
    }
}

/// What a pointer records, before it becomes an envelope. The timestamps
/// are the caller's, so a test pins them; both sit inside the hashed bytes
/// (OQ-3).
pub struct PointerInput<'a> {
    /// The commit the trailer rides on, as Git names it (40 or 64
    /// lowercase hex).
    pub commit: &'a str,
    /// The content digest of the exact trailer value bytes
    /// (`sha256:<hex>`): the on-commit artifact, referenced by hash.
    pub trailer_sha256: &'a str,
    /// The session-fact envelope id the trailer resolved to; `None` when
    /// the resolution is `unresolved` or `ambiguous` — never a guess.
    pub fact_id: Option<&'a str>,
    /// The agent and native session id the trailer names; validated
    /// against the versioned grammar, never repaired.
    pub agent: &'a str,
    pub session_id: &'a str,
    pub resolution: Resolution,
    /// The structured coverage gaps (V-7); a non-resolved resolution must
    /// carry its own gap token.
    pub gaps: Vec<Gap>,
    pub observed_at: &'a str,
    pub recorded_at: &'a str,
}

/// Whether `text` is a commit id as Git names it: 40 (SHA-1) or 64
/// (SHA-256) lowercase hex digits.
fn is_commit_id(text: &str) -> bool {
    matches!(text.len(), 40 | 64)
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Build the pointer envelope: the value with its `id` field, and the
/// canonical bytes to store. Any identity outside the versioned grammar,
/// any malformed digest or commit id, and any resolution whose payload
/// contradicts it, is refused — never repaired (X-5).
pub fn pointer_envelope(input: &PointerInput) -> Result<(Value, Vec<u8>), String> {
    if !is_commit_id(input.commit) {
        return Err(format!("commit {:?} is not a commit id", input.commit));
    }
    if !envelope::valid_id(input.trailer_sha256) {
        return Err("trailer_sha256 is not a sha256 content digest".to_owned());
    }
    if !crate::session_id::agent_name(input.agent) {
        return Err(format!(
            "agent {:?} is not a safe grammar component",
            input.agent
        ));
    }
    crate::session_id::parse_shared(input.agent, input.session_id)
        .filter(|parsed| parsed.version == crate::session_id::VERSION)
        .ok_or_else(|| format!("session id {:?} is outside the grammar", input.session_id))?;
    match input.resolution {
        Resolution::Resolved => {
            input
                .fact_id
                .filter(|id| envelope::valid_id(id))
                .ok_or_else(|| "a resolved pointer names no fact id".to_owned())?;
        }
        unresolved => {
            if input.fact_id.is_some() {
                return Err(format!(
                    "a {} pointer carries no fact id, never a guess",
                    unresolved.token()
                ));
            }
            let code = unresolved
                .gap_code()
                .expect("a non-resolved resolution has a gap");
            if !input.gaps.iter().any(|gap| gap.code == code) {
                return Err(format!(
                    "a {} pointer is said with its {code} gap",
                    unresolved.token()
                ));
            }
        }
    }
    if !chrono::DateTime::parse_from_rfc3339(input.observed_at).is_ok()
        || !chrono::DateTime::parse_from_rfc3339(input.recorded_at).is_ok()
    {
        return Err("observed_at/recorded_at is not RFC 3339".to_owned());
    }
    let mut subject = Map::new();
    subject.insert("id".to_owned(), Value::String(input.commit.to_owned()));
    subject.insert("type".to_owned(), Value::String("commit".to_owned()));
    let mut payload = Map::new();
    payload.insert("agent".to_owned(), Value::String(input.agent.to_owned()));
    if let Some(fact_id) = input.fact_id {
        payload.insert("fact_id".to_owned(), Value::String(fact_id.to_owned()));
    }
    payload.insert(
        "resolution".to_owned(),
        Value::String(input.resolution.token().to_owned()),
    );
    payload.insert(
        "session_id".to_owned(),
        Value::String(input.session_id.to_owned()),
    );
    payload.insert(
        "trailer_sha256".to_owned(),
        Value::String(input.trailer_sha256.to_owned()),
    );
    let mut producer = Map::new();
    producer.insert(
        "domain".to_owned(),
        Value::String(crate::facts::PRODUCER_DOMAIN.to_owned()),
    );
    producer.insert(
        "instance".to_owned(),
        Value::String(format!("vessa/{}", env!("CARGO_PKG_VERSION"))),
    );
    let mut value = Map::new();
    value.insert("coverage".to_owned(), envelope::coverage(&input.gaps));
    value.insert(
        "observed_at".to_owned(),
        Value::String(input.observed_at.to_owned()),
    );
    value.insert("payload".to_owned(), Value::Object(payload));
    value.insert("producer".to_owned(), Value::Object(producer));
    value.insert(
        "recorded_at".to_owned(),
        Value::String(input.recorded_at.to_owned()),
    );
    value.insert(
        "schema".to_owned(),
        Value::String(POINTER_SCHEMA.to_owned()),
    );
    value.insert("subject".to_owned(), Value::Object(subject));
    let mut value = Value::Object(value);
    let id = envelope::identity(POINTER_SCHEMA, &value)?;
    value
        .as_object_mut()
        .expect("the envelope is an object")
        .insert("id".to_owned(), Value::String(id));
    let bytes = envelope::canonical(&value)?;
    Ok((value, bytes))
}

/// The resolution a stored pointer carries, read back fail-closed (X-5):
/// an unrecognized token or a payload that contradicts it is refused.
pub fn read_resolution(value: &Value) -> Result<Resolution, String> {
    let token = value
        .get("payload")
        .and_then(|payload| payload.get("resolution"))
        .and_then(Value::as_str)
        .ok_or_else(|| "a pointer names no resolution".to_owned())?;
    let resolution = Resolution::from_token(token)
        .ok_or_else(|| format!("unrecognized resolution {token:?}"))?;
    let fact_id = value
        .get("payload")
        .and_then(|payload| payload.get("fact_id"))
        .and_then(Value::as_str);
    match resolution {
        Resolution::Resolved if fact_id.is_none_or(|id| !envelope::valid_id(id)) => {
            Err("a resolved pointer names no valid fact id".to_owned())
        }
        Resolution::Unresolved | Resolution::Ambiguous if fact_id.is_some() => Err(format!(
            "a {} pointer carries no fact id",
            resolution.token()
        )),
        _ => Ok(resolution),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit() -> &'static str {
        "cafe02da4b1e55d35c574205c3d4f6a7b8c9d0e1"
    }

    fn input<'a>() -> PointerInput<'a> {
        PointerInput {
            commit: commit(),
            trailer_sha256:
                "sha256:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
            fact_id: Some(
                "sha256:bf69914b999ddc8bc8129e7f0d19b364351c368f47b35a99b7638b68600620eb",
            ),
            agent: "claude",
            session_id: "b2c3d4e5-6f7a-8b9c-0d1e-2f3a4b5c6d7e",
            resolution: Resolution::Resolved,
            gaps: Vec::new(),
            observed_at: "2026-12-28T12:00:00Z",
            recorded_at: "2026-12-28T12:00:01Z",
        }
    }

    #[test]
    fn the_pointer_carries_safe_identifiers_only() {
        let (value, bytes) = pointer_envelope(&input()).unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        // V-2/X-6: the trailer is referenced by hash, never embedded; no
        // message text, no path, no machine name.
        for forbidden in ["/Users", "/home", "Agent-Session:", "cwd", "hostname"] {
            assert!(!text.contains(forbidden), "{forbidden:?} in {text}");
        }
        assert_eq!(value["schema"], Value::String(POINTER_SCHEMA.to_owned()));
        assert_eq!(value["subject"]["type"], Value::String("commit".to_owned()));
        assert_eq!(value["subject"]["id"], Value::String(commit().to_owned()));
        assert_eq!(
            value["payload"]["resolution"],
            Value::String("resolved".to_owned())
        );
        assert_eq!(
            value["payload"]["fact_id"],
            Value::String(
                "sha256:bf69914b999ddc8bc8129e7f0d19b364351c368f47b35a99b7638b68600620eb"
                    .to_owned()
            )
        );
        assert_eq!(
            value["coverage"]["state"],
            Value::String("complete".to_owned())
        );
        let id = value["id"].as_str().unwrap().to_owned();
        assert_eq!(envelope::verify(&bytes, POINTER_SCHEMA).unwrap(), value);
        assert_eq!(envelope::identity(POINTER_SCHEMA, &value).unwrap(), id);
        assert_eq!(read_resolution(&value).unwrap(), Resolution::Resolved);
    }

    #[test]
    fn an_unresolved_pointer_is_said_not_guessed() {
        let mut given = input();
        given.fact_id = None;
        given.resolution = Resolution::Unresolved;
        given.gaps = vec![Gap::new(
            envelope::gap_code::UNRESOLVED_POINTER,
            "commit",
            Some(commit()),
        )
        .unwrap()];
        let (value, _) = pointer_envelope(&given).unwrap();
        assert!(value["payload"].get("fact_id").is_none());
        assert_eq!(
            value["payload"]["resolution"],
            Value::String("unresolved".to_owned())
        );
        assert_eq!(
            value["coverage"]["state"],
            Value::String("partial".to_owned())
        );
        assert_eq!(
            value["coverage"]["gaps"][0]["code"],
            Value::String("unresolved_pointer".to_owned())
        );
        assert_eq!(read_resolution(&value).unwrap(), Resolution::Unresolved);
    }

    #[test]
    fn an_ambiguous_pointer_preserves_the_conflict() {
        let mut given = input();
        given.fact_id = None;
        given.resolution = Resolution::Ambiguous;
        given.gaps = vec![Gap::new(
            envelope::gap_code::AMBIGUOUS_POINTER,
            "commit",
            Some(commit()),
        )
        .unwrap()];
        let (value, _) = pointer_envelope(&given).unwrap();
        assert_eq!(
            value["payload"]["resolution"],
            Value::String("ambiguous".to_owned())
        );
        assert_eq!(
            value["coverage"]["gaps"][0]["code"],
            Value::String("ambiguous_pointer".to_owned())
        );
        assert_eq!(read_resolution(&value).unwrap(), Resolution::Ambiguous);
    }

    #[test]
    fn a_resolution_that_contradicts_its_payload_is_refused() {
        // Resolved without a fact id.
        let mut given = input();
        given.fact_id = None;
        assert!(pointer_envelope(&given).is_err());
        // Unresolved carrying a fact id anyway: a guess, refused.
        let mut given = input();
        given.resolution = Resolution::Unresolved;
        given.gaps = vec![Gap::new(
            envelope::gap_code::UNRESOLVED_POINTER,
            "commit",
            Some(commit()),
        )
        .unwrap()];
        assert!(pointer_envelope(&given).is_err());
        // Unresolved without its said gap.
        let mut given = input();
        given.fact_id = None;
        given.resolution = Resolution::Unresolved;
        assert!(pointer_envelope(&given).is_err());
        // An unrecognized resolution token fails closed on read (X-5).
        let (value, _) = pointer_envelope(&input()).unwrap();
        let mut forged = value.clone();
        forged["payload"]["resolution"] = Value::String("probably".to_owned());
        assert!(read_resolution(&forged).is_err());
    }

    #[test]
    fn identities_outside_the_grammar_are_refused() {
        let mut given = input();
        given.commit = "not-a-commit";
        assert!(pointer_envelope(&given).is_err());
        let mut given = input();
        given.agent = "../etc";
        assert!(pointer_envelope(&given).is_err());
        let mut given = input();
        given.session_id = "two words";
        assert!(pointer_envelope(&given).is_err());
        let mut given = input();
        given.trailer_sha256 = "sha256:XYZ";
        assert!(pointer_envelope(&given).is_err());
    }
}
