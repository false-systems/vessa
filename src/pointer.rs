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

use std::path::{Path, PathBuf};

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
    let observed_at = envelope::normalize_rfc3339(input.observed_at)
        .ok_or_else(|| "observed_at is not RFC 3339".to_owned())?;
    let recorded_at = envelope::normalize_rfc3339(input.recorded_at)
        .ok_or_else(|| "recorded_at is not RFC 3339".to_owned())?;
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
    value.insert("observed_at".to_owned(), Value::String(observed_at));
    value.insert("payload".to_owned(), Value::Object(payload));
    value.insert("producer".to_owned(), Value::Object(producer));
    value.insert("recorded_at".to_owned(), Value::String(recorded_at));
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

// ---- the content-addressed store (owner-ratified 2026-12-29, vessa#88) ----

/// The pointer's content-addressed path (ratified 2026-12-29, vessa#88):
/// `<git-common>/vessa/pointers/<aa>/<sha256>.json`, mirroring the facts
/// layout — `<aa>` the first two hex digits of the id and `<sha256>` the
/// full 64, the `sha256:` prefix never entering a file name. `None` when
/// the id is not an envelope id.
pub fn pointer_path(common: &Path, id: &str) -> Option<PathBuf> {
    let hex = id.strip_prefix("sha256:")?;
    if !envelope::valid_id(id) {
        return None;
    }
    Some(
        common
            .join("vessa")
            .join("pointers")
            .join(&hex[..2])
            .join(format!("{hex}.json")),
    )
}

/// The index ref of one pointer of one commit:
/// `refs/vessa/pointers/<commit>/<agent>+<id>`, every component a single
/// Git path segment (V-3's mandatory mechanical constraint, applied to the
/// pointer store). The agent and the session id are joined inside ONE
/// component with [`crate::facts::REF_JOIN`], and a compound Claude
/// `<session>/<agentId>` is joined inside its component the same way, so no
/// ref is ever another ref's directory prefix and a parent session and its
/// child agents remain simultaneously representable. `None` when the
/// commit, the agent or the id is outside the versioned grammar:
/// quarantined, never flattened.
pub fn pointer_ref(commit: &str, agent: &str, session_id: &str) -> Option<String> {
    if !is_commit_id(commit) || !crate::session_id::agent_name(agent) {
        return None;
    }
    let parsed = crate::session_id::parse_shared(agent, session_id)
        .filter(|parsed| parsed.version == crate::facts::GRAMMAR)?;
    let component = match parsed.kind {
        crate::session_id::Kind::Ordinary => parsed.text.to_owned(),
        crate::session_id::Kind::ClaudeSubagent { session, agent_id } => {
            format!("{session}{}{agent_id}", crate::facts::REF_JOIN)
        }
    };
    Some(format!(
        "refs/vessa/pointers/{commit}/{agent}{}{component}",
        crate::facts::REF_JOIN
    ))
}

/// Write a pointer's canonical bytes to its content-addressed path, via the
/// existing unique/no-follow/atomic publication (`digest::write`; WP-07B,
/// LOCK-004, D-09) — exactly as the facts store publishes. The `<aa>`
/// folder is made first; an existing file with the same content is the same
/// pointer and is left as it is — a pointer is immutable, never edited
/// (ARC-004); different bytes under the same id are refused.
pub fn write_pointer(common: &Path, id: &str, bytes: &[u8]) -> Result<(), String> {
    let path = pointer_path(common, id).ok_or_else(|| format!("not an envelope id: {id:?}"))?;
    if path.exists() {
        // Content-addressed: the same id is the same bytes. A different
        // byte string under the same id would fail verification on read.
        let existing =
            std::fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        if existing == bytes {
            return Ok(());
        }
        return Err(format!(
            "{} holds different bytes under the same id",
            path.display()
        ));
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    crate::digest::write(&path, bytes).map_err(|error| format!("{error:#}"))
}

/// Read a stored pointer back: the bytes at its content-addressed path,
/// verified against the schema and its own id (`envelope::verify`), and the
/// verified id compared to the one asked for — a different valid pointer
/// stored at that path is refused, never accepted (a path is not proof of
/// content). Any failure is a corrupt pointer — quarantined by the reader,
/// never silently promoted or dropped (ARC-009/D-13).
#[allow(dead_code)] // the store's content-addressed reader: no binary caller yet — the hook resolves through the index ref (read_head_pointer); pinned by the unit tests and kept for the coming team/leon readers
pub fn read_pointer(common: &Path, id: &str) -> Result<Value, String> {
    let path = pointer_path(common, id).ok_or_else(|| format!("not an envelope id: {id:?}"))?;
    let bytes = std::fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    let value = envelope::verify(&bytes, POINTER_SCHEMA)?;
    // The resolution is read fail-closed here too (X-5), not only through
    // the index ref: an unrecognized token or a payload that contradicts it
    // is refused (review round 1, vessa#88).
    read_resolution(&value)?;
    let found = value["id"].as_str().unwrap_or_default();
    if found != id {
        return Err(format!(
            "{} holds pointer {found:?}, not the requested {id:?}",
            path.display()
        ));
    }
    Ok(value)
}

/// Index a written pointer under its ref: the canonical bytes become a Git
/// blob in the clone's own object store — so the pointer travels with the
/// repository when team/leon fetch — and
/// `refs/vessa/pointers/<commit>/<agent>+<id>` is pointed at that blob. The
/// ref is an index, never the record: the content-addressed file is the
/// pointer, and a ref update that fails is said by the caller, never
/// allowed to fail the hook (V-9). Returns the blob's id.
pub fn index_pointer(
    common: &Path,
    commit: &str,
    agent: &str,
    session_id: &str,
    bytes: &[u8],
) -> Result<String, String> {
    let reference = pointer_ref(commit, agent, session_id)
        .ok_or_else(|| "the commit or session id is outside the grammar".to_owned())?;
    let blob = crate::facts::git_common(common, &["hash-object", "-w", "--stdin"], Some(bytes))?;
    if (blob.len() != 40 && blob.len() != 64) || !blob.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!(
            "git hash-object printed {blob:?}, not an object id"
        ));
    }
    crate::facts::git_common(common, &["update-ref", &reference, &blob], None)?;
    Ok(blob)
}

/// The current head pointer of one (commit, session), read through its
/// index ref: the ref's blob, verified against the schema and its own id,
/// with its resolution read fail-closed ([`read_resolution`], X-5).
/// `Ok(None)` only when the ref is authoritatively absent (git says so,
/// exit 1); any other lookup failure — a timeout, a corrupt repository — is
/// an error, said by the caller, never treated as absent.
pub fn read_head_pointer(
    common: &Path,
    commit: &str,
    agent: &str,
    session_id: &str,
) -> Result<Option<(String, Value)>, String> {
    let reference = pointer_ref(commit, agent, session_id)
        .ok_or_else(|| "the commit or session id is outside the grammar".to_owned())?;
    let Some(blob) = crate::facts::rev_parse_quiet(common, &reference)? else {
        return Ok(None);
    };
    let bytes = crate::facts::git_common_bytes(common, &["cat-file", "blob", &blob])?;
    let value = envelope::verify(&bytes, POINTER_SCHEMA)?;
    read_resolution(&value)?;
    // The ref is an index, never the record: the pointer must name the
    // commit and the session the ref names — one indexed under the wrong
    // name is refused, never accepted (review round 1, vessa#88).
    if value["subject"]["id"].as_str() != Some(commit)
        || value["payload"]["agent"].as_str() != Some(agent)
        || value["payload"]["session_id"].as_str() != Some(session_id)
    {
        return Err(format!(
            "the head pointer at {reference} names another commit or session"
        ));
    }
    let id = value["id"]
        .as_str()
        .ok_or_else(|| "the head pointer carries no id".to_owned())?
        .to_owned();
    Ok(Some((id, value)))
}

/// Whether two pointer envelopes record the same pointer: their canonical
/// bytes equal once the adapter metadata is set aside — `id` (derived) and
/// `recorded_at` (when this recording happened, never an authority or
/// ordering input, ARC-003). An unchanged commit and trailer recorded again
/// is the same pointer and keeps its head's id, so a re-run of the hook
/// writes nothing new (V-5's id-based dedup, applied to pointers).
pub fn same_pointer(a: &Value, b: &Value) -> bool {
    fn stripped(value: &Value) -> Value {
        let mut value = value.clone();
        if let Some(map) = value.as_object_mut() {
            map.remove("id");
            map.remove("recorded_at");
        }
        value
    }
    match (
        envelope::canonical(&stripped(a)),
        envelope::canonical(&stripped(b)),
    ) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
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

    // ---- the physical layout (owner-ratified 2026-12-29, vessa#88) ---------

    fn temp(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!(
            "vessa-pointer-{}-{}-{name}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn git(root: &std::path::Path, args: &[&str]) -> String {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    /// The session id of the fixture input, as a &str for reuse.
    const SESSION: &str = "b2c3d4e5-6f7a-8b9c-0d1e-2f3a4b5c6d7e";
    /// A compound Claude `<session>/<agentId>` identity.
    const COMPOUND: &str = "b2c3d4e5-6f7a-8b9c-0d1e-2f3a4b5c6d7e/9f86d081884c7d659a2feaa0c55ad015";

    #[test]
    fn the_pointer_path_is_content_addressed() {
        let common = std::path::Path::new("/tmp/clone/.git");
        let id = "sha256:bf69914b999ddc8bc8129e7f0d19b364351c368f47b35a99b7638b68600620eb";
        assert_eq!(
            pointer_path(common, id).unwrap(),
            common.join("vessa/pointers/bf/bf69914b999ddc8bc8129e7f0d19b364351c368f47b35a99b7638b68600620eb.json")
        );
        assert!(pointer_path(common, "sha256:short").is_none());
        assert!(pointer_path(
            common,
            "bf69914b999ddc8bc8129e7f0d19b364351c368f47b35a99b7638b68600620eb"
        )
        .is_none());
    }

    #[test]
    fn the_pointer_ref_is_one_segment_per_component() {
        // The ref indexes one pointer of one commit: every component is a
        // single Git path segment (V-3's mandatory mechanical constraint).
        assert_eq!(
            pointer_ref(commit(), "claude", SESSION).unwrap(),
            format!("refs/vessa/pointers/{}/{}+{}", commit(), "claude", SESSION)
        );
        // A compound Claude `<session>/<agentId>` is joined inside ONE
        // component with `+`, never left as two segments.
        let compound = pointer_ref(commit(), "claude", COMPOUND).unwrap();
        assert_eq!(
            compound,
            format!(
                "refs/vessa/pointers/{}/claude+{}+{}",
                commit(),
                SESSION,
                "9f86d081884c7d659a2feaa0c55ad015"
            )
        );
        assert_eq!(
            compound.matches('/').count(),
            4,
            "one segment per component"
        );
        // The parent's ref is not a directory prefix of the child's.
        let parent = pointer_ref(commit(), "claude", SESSION).unwrap();
        assert!(!compound.starts_with(&format!("{parent}/")));
        // Unsafe identities are quarantined, never flattened into a ref.
        assert!(pointer_ref(commit(), "claude", "/tmp/session").is_none());
        assert!(pointer_ref(commit(), "claude", "two words").is_none());
        assert!(pointer_ref(commit(), "../etc", "s-1").is_none());
        assert!(
            pointer_ref(commit(), "codex", "s-1/agent-a").is_none(),
            "a compound is Claude's alone"
        );
        assert!(pointer_ref("not-a-commit", "claude", "s-1").is_none());
    }

    #[test]
    fn pointer_refs_coexist_and_round_trip_in_a_real_repository() {
        // The mechanical constraint against real Git: two pointers of one
        // commit — a parent session's and its compound subagent's — are
        // written content-addressed and indexed side by side.
        let root = temp("coexist");
        git(&root, &["init", "-q", "."]);
        let common = root.join(".git");
        let (parent_value, parent_bytes) = pointer_envelope(&input()).unwrap();
        let parent_id = parent_value["id"].as_str().unwrap().to_owned();
        let mut child = input();
        child.session_id = COMPOUND;
        child.trailer_sha256 =
            "sha256:2c26b46b68ffc68ff99b453c1d30413413422d706483bfa0f98a5e886266e7ae";
        let (child_value, child_bytes) = pointer_envelope(&child).unwrap();
        let child_id = child_value["id"].as_str().unwrap().to_owned();
        // Content-addressed publication, read back verified.
        write_pointer(&common, &parent_id, &parent_bytes).unwrap();
        write_pointer(&common, &child_id, &child_bytes).unwrap();
        assert_eq!(read_pointer(&common, &parent_id).unwrap(), parent_value);
        assert_eq!(read_pointer(&common, &child_id).unwrap(), child_value);
        // The same bytes under the same id are the same pointer, left as is.
        write_pointer(&common, &parent_id, &parent_bytes).unwrap();
        // The index refs: one per (commit, session), each component one segment.
        index_pointer(&common, commit(), "claude", SESSION, &parent_bytes).unwrap();
        index_pointer(&common, commit(), "claude", COMPOUND, &child_bytes).unwrap();
        let parent_ref = pointer_ref(commit(), "claude", SESSION).unwrap();
        let child_ref = pointer_ref(commit(), "claude", COMPOUND).unwrap();
        assert_eq!(git(&root, &["rev-parse", &parent_ref]).len(), 40);
        assert_eq!(git(&root, &["rev-parse", &child_ref]).len(), 40);
        assert_ne!(
            git(&root, &["rev-parse", &parent_ref]),
            git(&root, &["rev-parse", &child_ref]),
            "parent and child pointers are distinct objects"
        );
        let listed = git(&root, &["for-each-ref", "refs/vessa/pointers/"]);
        assert!(listed.contains(&parent_ref));
        assert!(listed.contains(&child_ref));
        // The head pointer reads back through its ref, resolution included.
        let (found_id, found) = read_head_pointer(&common, commit(), "claude", SESSION)
            .unwrap()
            .unwrap();
        assert_eq!(found_id, parent_id);
        assert_eq!(found, parent_value);
        assert_eq!(read_resolution(&found).unwrap(), Resolution::Resolved);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_corrupt_pointer_is_refused_on_read() {
        let root = temp("corrupt");
        let (value, bytes) = pointer_envelope(&input()).unwrap();
        let id = value["id"].as_str().unwrap().to_owned();
        write_pointer(&root, &id, &bytes).unwrap();
        // Tampered bytes under the same name fail verification (ARC-009).
        let path = pointer_path(&root, &id).unwrap();
        let mut tampered = value.clone();
        tampered["payload"]["resolution"] = Value::String("ambiguous".to_owned());
        let tampered_bytes = envelope::canonical(&tampered).unwrap();
        std::fs::write(&path, &tampered_bytes).unwrap();
        assert!(read_pointer(&root, &id).is_err());
        // Another schema fails closed (X-5).
        assert!(envelope::verify(&bytes, crate::facts::FACT_SCHEMA).is_err());
        // Different bytes under the same id are refused at publication.
        let root2 = temp("corrupt-write");
        write_pointer(&root2, &id, &bytes).unwrap();
        assert!(write_pointer(&root2, &id, &tampered_bytes).is_err());
        // A different valid pointer stored at the requested path is refused
        // on read: a path is not proof of content.
        let mut other = input();
        other.trailer_sha256 =
            "sha256:2c26b46b68ffc68ff99b453c1d30413413422d706483bfa0f98a5e886266e7ae";
        let (other_value, _) = pointer_envelope(&other).unwrap();
        let other_id = other_value["id"].as_str().unwrap().to_owned();
        let other_path = pointer_path(&root2, &other_id).unwrap();
        std::fs::create_dir_all(other_path.parent().unwrap()).unwrap();
        std::fs::copy(pointer_path(&root2, &id).unwrap(), &other_path).unwrap();
        assert!(read_pointer(&root2, &other_id).is_err());
        std::fs::remove_dir_all(&root).ok();
        std::fs::remove_dir_all(&root2).ok();
    }

    #[test]
    fn a_failed_head_pointer_lookup_is_an_error_not_an_absent_ref() {
        // A Git failure must not read as "no head pointer" — writing over a
        // head that could not be read would replace it without linking its
        // history (CL-02-V review round 2's rule, applied to pointers).
        let root = temp("nohead");
        assert!(
            read_head_pointer(&root, commit(), "claude", "s-1").is_err(),
            "a failed lookup is an error, never an absent ref"
        );
        // A real repository without the ref IS authoritatively absent.
        git(&root, &["init", "-q", "."]);
        let common = root.join(".git");
        assert!(matches!(
            read_head_pointer(&common, commit(), "claude", "s-1"),
            Ok(None)
        ));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_head_pointer_whose_resolution_is_forged_is_refused() {
        // X-5: envelope::verify checks the schema and the id; the resolution
        // vocabulary is checked by read_resolution. A pointer whose id
        // verifies but whose resolution token is unrecognized — or whose
        // payload contradicts its resolution — is refused on read.
        let root = temp("forged");
        git(&root, &["init", "-q", "."]);
        let common = root.join(".git");
        let (value, _) = pointer_envelope(&input()).unwrap();
        let forge = |mut forged: Value| -> Vec<u8> {
            let id = envelope::identity(POINTER_SCHEMA, &forged).unwrap();
            forged["id"] = Value::String(id);
            envelope::canonical(&forged).unwrap()
        };
        // An unrecognized resolution token, with a correctly recomputed id.
        let mut forged = value.clone();
        forged["payload"]["resolution"] = Value::String("probably".to_owned());
        index_pointer(&common, commit(), "claude", SESSION, &forge(forged)).unwrap();
        assert!(read_head_pointer(&common, commit(), "claude", SESSION).is_err());
        // A resolved resolution carrying no fact id, id recomputed.
        let mut forged = value.clone();
        forged["payload"].as_object_mut().unwrap().remove("fact_id");
        index_pointer(&common, commit(), "claude", SESSION, &forge(forged)).unwrap();
        assert!(read_head_pointer(&common, commit(), "claude", SESSION).is_err());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn an_unchanged_pointer_compares_same_once_recorded_at_is_set_aside() {
        let (a, _) = pointer_envelope(&input()).unwrap();
        let mut later = input();
        later.recorded_at = "2026-12-28T12:00:02Z";
        let (b, _) = pointer_envelope(&later).unwrap();
        assert_ne!(
            a["id"], b["id"],
            "recorded_at sits inside the hashed bytes (OQ-3)"
        );
        assert!(
            same_pointer(&a, &b),
            "recorded_at is adapter metadata, set aside (ARC-003)"
        );
        // A different trailer is a different pointer.
        let mut other = input();
        other.trailer_sha256 =
            "sha256:2c26b46b68ffc68ff99b453c1d30413413422d706483bfa0f98a5e886266e7ae";
        let (c, _) = pointer_envelope(&other).unwrap();
        assert!(!same_pointer(&a, &c));
        // A different resolution is a different pointer.
        let mut unresolved = input();
        unresolved.fact_id = None;
        unresolved.resolution = Resolution::Unresolved;
        unresolved.gaps = vec![Gap::new(
            envelope::gap_code::UNRESOLVED_POINTER,
            "commit",
            Some(commit()),
        )
        .unwrap()];
        let (d, _) = pointer_envelope(&unresolved).unwrap();
        assert!(!same_pointer(&a, &d));
    }

    /// WP-07B, LOCK-004, at the pointer store's own seam: publication is
    /// no-follow. A symlink planted at the temporary's name is refused and
    /// the write goes to the next attempt; a symlink at the destination is
    /// never written through — the victim behind it is untouched.
    #[cfg(unix)]
    #[test]
    fn pointer_publication_never_writes_through_a_planted_symlink() {
        let root = temp("symlink");
        let (value, bytes) = pointer_envelope(&input()).unwrap();
        let id = value["id"].as_str().unwrap().to_owned();
        let path = pointer_path(&root, &id).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let hex = id.strip_prefix("sha256:").unwrap();
        let pid = std::process::id();
        // A symlink at the first attempt's temporary name.
        let victim_tmp = root.join("victim-tmp");
        std::fs::write(&victim_tmp, b"keep-tmp").unwrap();
        std::os::unix::fs::symlink(
            &victim_tmp,
            path.parent()
                .unwrap()
                .join(format!("{hex}.json.tmp-{pid}-0")),
        )
        .unwrap();
        write_pointer(&root, &id, &bytes).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert_eq!(std::fs::read(&victim_tmp).unwrap(), b"keep-tmp");
        // A symlink at the destination, behind which a victim holds other
        // bytes: refused as different bytes under the same id, the victim
        // untouched and the symlink itself left in place.
        let root2 = temp("symlink-dest");
        let path2 = pointer_path(&root2, &id).unwrap();
        std::fs::create_dir_all(path2.parent().unwrap()).unwrap();
        let victim = root2.join("victim");
        std::fs::write(&victim, b"keep-dest").unwrap();
        std::os::unix::fs::symlink(&victim, &path2).unwrap();
        assert!(
            write_pointer(&root2, &id, &bytes).is_err(),
            "different bytes under the same id are refused"
        );
        assert_eq!(
            std::fs::read(&victim).unwrap(),
            b"keep-dest",
            "the victim behind the symlink is never written through"
        );
        assert!(std::fs::symlink_metadata(&path2)
            .unwrap()
            .file_type()
            .is_symlink());
        std::fs::remove_dir_all(&root).ok();
        std::fs::remove_dir_all(&root2).ok();
    }

    /// Review round 1 (vessa#88), look: the ref is an index, never the
    /// record — a pointer indexed under another commit's or session's name
    /// is refused, never accepted as that name's head.
    #[test]
    fn a_head_pointer_naming_another_commit_or_session_is_refused() {
        let root = temp("wrongname");
        git(&root, &["init", "-q", "."]);
        let common = root.join(".git");
        let (value, bytes) = pointer_envelope(&input()).unwrap();
        let id = value["id"].as_str().unwrap().to_owned();
        write_pointer(&common, &id, &bytes).unwrap();
        index_pointer(&common, commit(), "claude", SESSION, &bytes).unwrap();
        // The same blob under another commit's ref name.
        let other_commit = "cafe02da4b1e55d35c574205c3d4f6a7b8c9d0e2";
        let blob =
            crate::facts::git_common(&common, &["hash-object", "-w", "--stdin"], Some(&bytes))
                .unwrap();
        crate::facts::git_common(
            &common,
            &[
                "update-ref",
                &format!("refs/vessa/pointers/{other_commit}/claude+{SESSION}"),
                &blob,
            ],
            None,
        )
        .unwrap();
        assert!(
            read_head_pointer(&common, other_commit, "claude", SESSION).is_err(),
            "a pointer naming another commit is refused"
        );
        // And under another session's ref name.
        crate::facts::git_common(
            &common,
            &[
                "update-ref",
                &format!("refs/vessa/pointers/{}/claude+s-9", commit()),
                &blob,
            ],
            None,
        )
        .unwrap();
        assert!(
            read_head_pointer(&common, commit(), "claude", "s-9").is_err(),
            "a pointer naming another session is refused"
        );
        // Under its own name it reads.
        assert!(matches!(
            read_head_pointer(&common, commit(), "claude", SESSION),
            Ok(Some(_))
        ));
        std::fs::remove_dir_all(&root).ok();
    }

    /// Review round 1 (vessa#88), look: the content-addressed reader applies
    /// read_resolution too (X-5) — a correctly hashed pointer with an
    /// unrecognized or contradictory resolution is refused at this seam, not
    /// only through the index ref.
    #[test]
    fn a_stored_pointer_with_a_forged_resolution_is_refused_on_read() {
        let root = temp("forged-read");
        let (value, _) = pointer_envelope(&input()).unwrap();
        let forge = |mut forged: Value| -> (String, Vec<u8>) {
            let id = envelope::identity(POINTER_SCHEMA, &forged).unwrap();
            forged["id"] = Value::String(id.clone());
            (id, envelope::canonical(&forged).unwrap())
        };
        // An unrecognized resolution token, with a correctly recomputed id.
        let mut forged = value.clone();
        forged["payload"]["resolution"] = Value::String("probably".to_owned());
        let (id, bytes) = forge(forged);
        write_pointer(&root, &id, &bytes).unwrap();
        assert!(
            read_pointer(&root, &id).is_err(),
            "an unrecognized resolution is refused on read"
        );
        // A resolved resolution carrying no fact id, id recomputed.
        let mut forged = value.clone();
        forged["payload"].as_object_mut().unwrap().remove("fact_id");
        let (id, bytes) = forge(forged);
        write_pointer(&root, &id, &bytes).unwrap();
        assert!(
            read_pointer(&root, &id).is_err(),
            "a resolution contradicting its payload is refused on read"
        );
        std::fs::remove_dir_all(&root).ok();
    }
}
