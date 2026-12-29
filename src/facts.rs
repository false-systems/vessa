//! SessionFact envelopes and their content-addressed store.
//!
//! Implements the ratified CL-02-V decisions (owner record 2026-12-28,
//! false-brain `technical/lean-sdlc-2026-12-25/cl02-characterization-2026-12-28.md`):
//!
//! - **V-1** — `vessa-session-fact.v1`: structured identity,
//!   `source_sha256`, activity ordering, `placement_class`, coverage. No
//!   `message_count`/span rides in the shared envelope: a count is a
//!   coverage claim that today rides into pushed commit messages.
//! - **V-2** — the fact carries **no `cwd`, no absolute path, no machine
//!   name** (X-6): `placement_class` and a repo identity hash only, where
//!   the existing structures persist raw paths.
//! - **V-3** — the physical layout: content-addressed
//!   `<git-common>/vessa/facts/<aa>/<sha256>.json` via the existing
//!   `digest::write()` publication, and the index ref
//!   `refs/vessa/facts/<agent>/<id>` — never `$XDG_STATE_HOME`, so facts
//!   can be fetched by team/leon. **Every ref component is a single Git
//!   path segment** (the record's mandatory mechanical constraint, review
//!   fix 2026-12-29): a compound Claude `<session>/<agentId>` identity is
//!   joined inside ONE component with `+`, a separator that is legal in a
//!   Git ref and cannot appear inside a grammar-valid id component, so no
//!   ref is ever another ref's directory prefix and a parent session and
//!   its child agents remain simultaneously representable.
//!
//! Everything here rides the default-off shadow gate (X-2): the existing
//! artifacts — collected snapshots, digest JSON, trailers, share records —
//! are emitted byte-identically without it (V-8), and existing identity
//! domains never change (X-1).

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::envelope::{self, Gap};

/// The schema ID of the session-fact envelope; also its identity domain
/// (OQ-2: the domain is the schema ID string).
pub const FACT_SCHEMA: &str = "vessa-session-fact.v1";

/// The producer domain of every envelope vessa emits.
pub const PRODUCER_DOMAIN: &str = "false-systems/vessa";

/// The session-identity grammar a fact's subject names
/// (`vessa-session-id.v1`, `session_id::VERSION`).
pub const GRAMMAR: &str = crate::session_id::VERSION;

/// How a session belongs to the repository its fact is stored in (V-2):
/// the path-free replacement for the `cwd` the existing structures carry.
/// Mirrors `team::Placed`, which decides the same belonging from paths
/// that never leave the machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlacementClass {
    /// The folder the session recorded is inside a worktree of the clone.
    Folder,
    /// It recorded none inside, but its structured tool calls named a file
    /// or folder inside one.
    #[allow(dead_code)]
    // no producer constructs it yet — the gated collect records Folder placements; kept for the files-placed session a later gated wiring records (V-2), pinned by the token tests
    Files,
}

impl PlacementClass {
    /// The token the envelope carries.
    pub fn token(self) -> &'static str {
        match self {
            PlacementClass::Folder => "folder",
            PlacementClass::Files => "files",
        }
    }

    /// Read a token back, fail-closed (X-5).
    #[allow(dead_code)] // no binary reader reads placement_class back yet; kept for the cursor-v3/collected-v5 readers, pinned by the token round-trip tests
    pub fn from_token(token: &str) -> Option<Self> {
        match token {
            "folder" => Some(PlacementClass::Folder),
            "files" => Some(PlacementClass::Files),
            _ => None,
        }
    }
}

/// What a session fact records, before it becomes an envelope. The
/// timestamps are the caller's, so a test pins them; both sit inside the
/// hashed bytes (OQ-3), `recorded_at` being adapter metadata, never an
/// authority or ordering input (ARC-003).
pub struct FactInput<'a> {
    /// The agent that ran the session; validated against the grammar.
    pub agent: &'a str,
    /// The native session id as written — the legitimate compound Claude
    /// `<session>/<agentId>` form included; validated, never repaired.
    pub session_id: &'a str,
    /// The content digest of the source transcript (`sha256:<hex>`): the
    /// source reference, without the source's path.
    pub source_sha256: &'a str,
    /// Activity ordering: when the session's first and latest observed
    /// activity was, RFC 3339. Both absent when no record places the
    /// session in time — then coverage carries `unplaced_session`, and the
    /// unknown is preserved, never zeroed.
    pub first_at: Option<&'a str>,
    pub last_at: Option<&'a str>,
    /// How the session belongs to this repository (V-2).
    pub placement_class: PlacementClass,
    /// The repository identity hash (`sha256:<hex>`): which repository,
    /// without naming a path or a machine (V-2).
    pub repo_sha256: &'a str,
    /// The structured coverage gaps (V-7); empty means complete.
    pub gaps: Vec<Gap>,
    /// The ids of the current head facts of the same session, which this
    /// fact links forward; empty for the first (the per-subject DAG,
    /// envelope.v1.md §3).
    pub previous: Vec<String>,
    pub observed_at: &'a str,
    pub recorded_at: &'a str,
}

/// Whether `text` is an RFC 3339 UTC timestamp of the shape the envelopes
/// carry (`2026-12-28T12:00:00Z`).
fn is_rfc3339_utc(text: &str) -> bool {
    envelope::normalize_rfc3339(text).is_some()
}

/// The normalized shape of an RFC 3339 timestamp (one instant, one
/// spelling), or an error naming the bad value.
fn normalized(text: &str, field: &str) -> Result<String, String> {
    envelope::normalize_rfc3339(text).ok_or_else(|| format!("{field} {text:?} is not RFC 3339"))
}

/// Build the session-fact envelope: the value with its `id` field, and the
/// canonical bytes to store (the compact serialization of the sorted value,
/// `id` included). The id is computed over the value without the `id` field
/// (OQ-3). Any identity outside the versioned grammar, any malformed digest
/// or timestamp, is refused — never repaired into a valid-looking one
/// (session_id.rs's rule; X-5).
pub fn fact_envelope(input: &FactInput) -> Result<(Value, Vec<u8>), String> {
    if !crate::session_id::agent_name(input.agent) {
        return Err(format!(
            "agent {:?} is not a safe grammar component",
            input.agent
        ));
    }
    let parsed = crate::session_id::parse_shared(input.agent, input.session_id)
        .filter(|parsed| parsed.version == GRAMMAR)
        .ok_or_else(|| format!("session id {:?} is outside the grammar", input.session_id))?;
    if !envelope::valid_id(input.source_sha256) {
        return Err("source_sha256 is not a sha256 content digest".to_owned());
    }
    if !envelope::valid_id(input.repo_sha256) {
        return Err("repo_sha256 is not a sha256 content digest".to_owned());
    }
    for at in [input.first_at, input.last_at].into_iter().flatten() {
        if !is_rfc3339_utc(at) {
            return Err(format!("activity time {at:?} is not RFC 3339"));
        }
    }
    let observed_at = normalized(input.observed_at, "observed_at")?;
    let recorded_at = normalized(input.recorded_at, "recorded_at")?;
    let first_at = input
        .first_at
        .map(|at| normalized(at, "first_at"))
        .transpose()?;
    let last_at = input
        .last_at
        .map(|at| normalized(at, "last_at"))
        .transpose()?;
    for id in &input.previous {
        if !envelope::valid_id(id) {
            return Err(format!("a previous entry {id:?} is not an envelope id"));
        }
    }
    let mut subject = Map::new();
    subject.insert("agent".to_owned(), Value::String(input.agent.to_owned()));
    subject.insert("grammar".to_owned(), Value::String(GRAMMAR.to_owned()));
    subject.insert("id".to_owned(), Value::String(parsed.text.to_owned()));
    subject.insert("type".to_owned(), Value::String("session".to_owned()));
    let mut payload = Map::new();
    if let Some(first_at) = first_at {
        payload.insert("first_at".to_owned(), Value::String(first_at));
    }
    if let Some(last_at) = last_at {
        payload.insert("last_at".to_owned(), Value::String(last_at));
    }
    payload.insert(
        "placement_class".to_owned(),
        Value::String(input.placement_class.token().to_owned()),
    );
    payload.insert(
        "repo_sha256".to_owned(),
        Value::String(input.repo_sha256.to_owned()),
    );
    payload.insert(
        "source_sha256".to_owned(),
        Value::String(input.source_sha256.to_owned()),
    );
    let mut producer = Map::new();
    producer.insert(
        "domain".to_owned(),
        Value::String(PRODUCER_DOMAIN.to_owned()),
    );
    producer.insert(
        "instance".to_owned(),
        Value::String(format!("vessa/{}", env!("CARGO_PKG_VERSION"))),
    );
    let mut value = Map::new();
    value.insert("coverage".to_owned(), envelope::coverage(&input.gaps));
    value.insert("observed_at".to_owned(), Value::String(observed_at));
    value.insert("payload".to_owned(), Value::Object(payload));
    if !input.previous.is_empty() {
        value.insert(
            "previous".to_owned(),
            Value::Array(
                input
                    .previous
                    .iter()
                    .map(|id| Value::String(id.clone()))
                    .collect(),
            ),
        );
    }
    value.insert("producer".to_owned(), Value::Object(producer));
    value.insert("recorded_at".to_owned(), Value::String(recorded_at));
    value.insert("schema".to_owned(), Value::String(FACT_SCHEMA.to_owned()));
    value.insert("subject".to_owned(), Value::Object(subject));
    let mut value = Value::Object(value);
    let id = envelope::identity(FACT_SCHEMA, &value)?;
    value
        .as_object_mut()
        .expect("the envelope is an object")
        .insert("id".to_owned(), Value::String(id));
    let bytes = envelope::canonical(&value)?;
    Ok((value, bytes))
}

/// The fact's content-addressed path (V-3):
/// `<git-common>/vessa/facts/<aa>/<sha256>.json`, where `<aa>` is the first
/// two hex digits of the id and `<sha256>` the full 64 — the `sha256:`
/// prefix never enters a file name. `None` when the id is not an envelope
/// id.
pub fn fact_path(common: &Path, id: &str) -> Option<PathBuf> {
    let hex = id.strip_prefix("sha256:")?;
    if !envelope::valid_id(id) {
        return None;
    }
    Some(
        common
            .join("vessa")
            .join("facts")
            .join(&hex[..2])
            .join(format!("{hex}.json")),
    )
}

/// The separator that joins a compound identity's parts inside ONE ref
/// component (V-3's mandatory mechanical constraint). `+` is legal in a
/// Git ref component and cannot appear inside a grammar-valid id component
/// (the alphabet is ASCII alphanumeric, `-`, `_`, `.`), so the join is
/// unambiguous and no ref is ever another ref's directory prefix.
pub const REF_JOIN: char = '+';

/// The index ref of a session's facts (V-3):
/// `refs/vessa/facts/<agent>/<id>`, every component a single Git path
/// segment. A compound Claude `<session>/<agentId>` is joined inside one
/// component with [`REF_JOIN`], so a parent session and its child agents
/// remain simultaneously representable — Git forbids a ref at a path that
/// is another ref's directory. `None` when the agent or id is outside the
/// versioned grammar: quarantined, never flattened (V-7
/// `unsafe_session_id`).
pub fn fact_ref(agent: &str, session_id: &str) -> Option<String> {
    if !crate::session_id::agent_name(agent) {
        return None;
    }
    let parsed = crate::session_id::parse_shared(agent, session_id)
        .filter(|parsed| parsed.version == GRAMMAR)?;
    let component = match parsed.kind {
        crate::session_id::Kind::Ordinary => parsed.text.to_owned(),
        crate::session_id::Kind::ClaudeSubagent { session, agent_id } => {
            format!("{session}{REF_JOIN}{agent_id}")
        }
    };
    Some(format!("refs/vessa/facts/{agent}/{component}"))
}

/// Write a fact's canonical bytes to its content-addressed path (V-3), via
/// the existing unique/no-follow/atomic publication (`digest::write`;
/// WP-07B, LOCK-004, D-09). The `<aa>` folder is made first; an existing
/// file with the same content is the same fact and is left as it is — a
/// fact is immutable, never edited (ARC-004).
pub fn write_fact(common: &Path, id: &str, bytes: &[u8]) -> Result<(), String> {
    let path = fact_path(common, id).ok_or_else(|| format!("not an envelope id: {id:?}"))?;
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

/// Read a stored fact back: the bytes at its content-addressed path,
/// verified against the schema and its own id (`envelope::verify`), and the
/// verified id compared to the one asked for — a different valid fact
/// stored at that path is refused, never accepted (a path is not proof of
/// content). Any failure is a corrupt fact — quarantined by the reader
/// with an `unreadable_fact` gap, never silently promoted or dropped
/// (ARC-009/D-13).
#[allow(dead_code)] // the store's content-addressed reader: no binary caller yet — the gated wiring resolves through the index ref (read_head_fact); pinned by the unit tests and kept for the coming team/leon readers
pub fn read_fact(common: &Path, id: &str) -> Result<Value, String> {
    let path = fact_path(common, id).ok_or_else(|| format!("not an envelope id: {id:?}"))?;
    let bytes = std::fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    let value = envelope::verify(&bytes, FACT_SCHEMA)?;
    let found = value["id"].as_str().unwrap_or_default();
    if found != id {
        return Err(format!(
            "{} holds fact {found:?}, not the requested {id:?}",
            path.display()
        ));
    }
    Ok(value)
}

/// How long the git calls indexing a fact may take: the same bound every
/// child vessa runs under (WP-03B).
const GIT_WAITS: std::time::Duration = std::time::Duration::from_secs(30);

/// Run one bounded git call in the clone's common folder, answering its
/// stdout trimmed; a failure is said, never guessed.
pub(crate) fn git_common(
    common: &Path,
    args: &[&str],
    stdin: Option<&[u8]>,
) -> Result<String, String> {
    use std::io::Write as _;
    let mut command = std::process::Command::new("git");
    command
        .arg(format!("--git-dir={}", common.display()))
        .args(args)
        .env("LC_ALL", "C");
    if stdin.is_some() {
        command.stdin(std::process::Stdio::piped());
    }
    let mut child = command
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|error| format!("git cannot run: {error}"))?;
    if let Some(bytes) = stdin {
        child
            .stdin
            .take()
            .expect("piped stdin")
            .write_all(bytes)
            .map_err(|error| format!("git's stdin cannot be written: {error}"))?;
    }
    let output = crate::digest::wait_bounded(child, "git", GIT_WAITS, 1 << 20)?;
    if !output.status.success() {
        return Err(format!(
            "git {} exited {}: {}",
            args[0],
            output.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// Index a written fact under its session's ref (V-3): the canonical bytes
/// become a Git blob in the clone's own object store — so the fact travels
/// with the repository when team/leon fetch — and
/// `refs/vessa/facts/<agent>/<id>` is pointed at that blob. The ref is an
/// index, never the record: the content-addressed file is the fact, and a
/// ref update that fails is said by the caller, never allowed to fail the
/// collect or the hook (V-9). Returns the blob's id.
pub fn index_fact(
    common: &Path,
    agent: &str,
    session_id: &str,
    bytes: &[u8],
) -> Result<String, String> {
    let reference = fact_ref(agent, session_id)
        .ok_or_else(|| "the session id is outside the grammar".to_owned())?;
    let blob = git_common(common, &["hash-object", "-w", "--stdin"], Some(bytes))?;
    if (blob.len() != 40 && blob.len() != 64) || !blob.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!(
            "git hash-object printed {blob:?}, not an object id"
        ));
    }
    git_common(common, &["update-ref", &reference, &blob], None)?;
    Ok(blob)
}

/// Run one bounded git call in the clone's common folder, answering its
/// raw stdout bytes; a failure is said, never guessed.
pub(crate) fn git_common_bytes(common: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let mut command = std::process::Command::new("git");
    command
        .arg(format!("--git-dir={}", common.display()))
        .args(args)
        .env("LC_ALL", "C");
    let child = command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|error| format!("git cannot run: {error}"))?;
    let output = crate::digest::wait_bounded(child, "git", GIT_WAITS, 1 << 20)?;
    if !output.status.success() {
        return Err(format!(
            "git {} exited {}: {}",
            args[0],
            output.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(output.stdout)
}

/// `git rev-parse --verify --quiet <reference>` in the clone's common
/// folder: the object id the ref names, `None` when the ref is
/// authoritatively absent, and an error for any other failure — a timeout,
/// a corrupt repository, a broken ref — which is never treated as absent:
/// writing over a head that could not be read would replace it without
/// linking its history, and a false absence would mint an `unresolved`
/// pointer (review round 1, vessa#88: a broken loose ref exits 1 with empty
/// stdout but a warning on stderr, which is not the silence of absence).
pub(crate) fn rev_parse_quiet(common: &Path, reference: &str) -> Result<Option<String>, String> {
    let mut command = std::process::Command::new("git");
    command
        .arg(format!("--git-dir={}", common.display()))
        .args(["rev-parse", "--verify", "--quiet", reference])
        .env("LC_ALL", "C");
    let child = command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|error| format!("git cannot run: {error}"))?;
    let output = crate::digest::wait_bounded(child, "git", GIT_WAITS, 1 << 20)?;
    match output.status.code() {
        Some(0) => {
            let blob = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            Ok((!blob.is_empty()).then_some(blob))
        }
        // --verify --quiet exits 1 saying nothing at all when the ref is
        // absent; a word on stderr means a broken ref, an error.
        Some(1) if output.stdout.is_empty() && output.stderr.is_empty() => Ok(None),
        code => Err(format!(
            "git rev-parse exited {}: {}",
            code.unwrap_or(-1),
            String::from_utf8_lossy(&output.stderr).trim()
        )),
    }
}

/// The current head fact of a session, read through its index ref (V-3):
/// the ref's blob, verified. `Ok(None)` only when the ref is authoritatively
/// absent (git says so, exit 1); any other lookup failure — a timeout, a
/// corrupt repository — is an error, said by the caller, never treated as
/// absent: writing over a head that could not be read would replace it
/// without linking its history and mint a duplicate id for unchanged
/// activity.
pub fn read_head_fact(
    common: &Path,
    agent: &str,
    session_id: &str,
) -> Result<Option<(String, Value)>, String> {
    let reference = fact_ref(agent, session_id)
        .ok_or_else(|| "the session id is outside the grammar".to_owned())?;
    let Some(blob) = rev_parse_quiet(common, &reference)? else {
        return Ok(None);
    };
    let bytes = git_common_bytes(common, &["cat-file", "blob", &blob])?;
    let value = envelope::verify(&bytes, FACT_SCHEMA)?;
    // The ref is an index, never the record: the fact must name the session
    // the ref names — a fact indexed under the wrong name is refused, never
    // accepted as this session's head (review round 1, vessa#88).
    if value["subject"]["agent"].as_str() != Some(agent)
        || value["subject"]["id"].as_str() != Some(session_id)
    {
        return Err(format!(
            "the head fact at {reference} names another session, not {agent}/{session_id}"
        ));
    }
    let id = value["id"]
        .as_str()
        .ok_or_else(|| "the head fact carries no id".to_owned())?
        .to_owned();
    Ok(Some((id, value)))
}

/// Whether two fact envelopes record the same fact: their canonical bytes
/// equal once the adapter metadata is set aside — `id` (derived),
/// `recorded_at` (when this recording happened, never an authority or
/// ordering input, ARC-003) and `previous` (the DAG link). An unchanged
/// session recorded again is the same fact and keeps its head's id, so a
/// collect that changed nothing writes nothing new and the cursor's
/// id-based dedup holds (V-5).
pub fn same_fact(a: &Value, b: &Value) -> bool {
    fn stripped(value: &Value) -> Value {
        let mut value = value.clone();
        if let Some(map) = value.as_object_mut() {
            map.remove("id");
            map.remove("previous");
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

    fn input<'a>() -> FactInput<'a> {
        FactInput {
            agent: "claude",
            session_id: "b2c3d4e5-6f7a-8b9c-0d1e-2f3a4b5c6d7e",
            source_sha256:
                "sha256:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
            first_at: Some("2026-12-28T09:00:00Z"),
            last_at: Some("2026-12-28T12:00:00Z"),
            placement_class: PlacementClass::Folder,
            repo_sha256: "sha256:2c26b46b68ffc68ff99b453c1d30413413422d706483bfa0f98a5e886266e7ae",
            gaps: Vec::new(),
            previous: Vec::new(),
            observed_at: "2026-12-28T12:00:00Z",
            recorded_at: "2026-12-28T12:00:01Z",
        }
    }

    #[test]
    fn the_fact_carries_safe_identifiers_only() {
        let (value, bytes) = fact_envelope(&input()).unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        // V-2/X-6: no cwd, no absolute path, no machine name, no message
        // text, no message count or span (V-1).
        for forbidden in [
            "/Users",
            "/home",
            "cwd",
            "message_count",
            "span",
            "hostname",
        ] {
            assert!(!text.contains(forbidden), "{forbidden:?} in {text}");
        }
        assert_eq!(value["schema"], Value::String(FACT_SCHEMA.to_owned()));
        assert_eq!(
            value["subject"]["type"],
            Value::String("session".to_owned())
        );
        assert_eq!(
            value["subject"]["agent"],
            Value::String("claude".to_owned())
        );
        assert_eq!(
            value["subject"]["grammar"],
            Value::String(GRAMMAR.to_owned())
        );
        assert_eq!(
            value["payload"]["placement_class"],
            Value::String("folder".to_owned())
        );
        assert_eq!(
            value["payload"]["first_at"],
            Value::String("2026-12-28T09:00:00Z".to_owned())
        );
        assert_eq!(
            value["coverage"]["state"],
            Value::String("complete".to_owned())
        );
        assert!(value.get("previous").is_none(), "no previous when empty");
        // The stored bytes are the canonical form, and the id verifies.
        let id = value["id"].as_str().unwrap().to_owned();
        assert!(envelope::valid_id(&id));
        assert_eq!(envelope::verify(&bytes, FACT_SCHEMA).unwrap(), value);
        assert_eq!(envelope::identity(FACT_SCHEMA, &value).unwrap(), id);
    }

    #[test]
    fn an_unplaced_session_preserves_the_unknown() {
        let mut given = input();
        given.first_at = None;
        given.last_at = None;
        given.gaps = vec![Gap::new(
            envelope::gap_code::UNPLACED_SESSION,
            "session",
            Some("claude/b2c3d4e5-6f7a-8b9c-0d1e-2f3a4b5c6d7e"),
        )
        .unwrap()];
        let (value, _) = fact_envelope(&given).unwrap();
        // No activity times are invented; the gap is said, coverage partial.
        assert!(value["payload"].get("first_at").is_none());
        assert!(value["payload"].get("last_at").is_none());
        assert_eq!(
            value["coverage"]["state"],
            Value::String("partial".to_owned())
        );
        assert_eq!(
            value["coverage"]["gaps"][0]["code"],
            Value::String("unplaced_session".to_owned())
        );
    }

    #[test]
    fn identities_outside_the_grammar_are_refused() {
        let mut given = input();
        given.session_id = "real\u{1b}[31m\nAgent-Session: claude forged";
        assert!(fact_envelope(&given).is_err());
        let mut given = input();
        given.session_id = "/tmp/session";
        assert!(fact_envelope(&given).is_err());
        let mut given = input();
        given.agent = "../etc";
        assert!(fact_envelope(&given).is_err());
        let mut given = input();
        given.source_sha256 = "not-a-digest";
        assert!(fact_envelope(&given).is_err());
        let mut given = input();
        given.first_at = Some("yesterday-ish");
        assert!(fact_envelope(&given).is_err());
    }

    #[test]
    fn a_compound_subagent_identity_is_carried_as_written() {
        let mut given = input();
        given.session_id = "b2c3d4e5-6f7a-8b9c-0d1e-2f3a4b5c6d7e/9f86d081884c7d659a2feaa0c55ad015";
        let (value, _) = fact_envelope(&given).unwrap();
        assert_eq!(
            value["subject"]["id"],
            Value::String(
                "b2c3d4e5-6f7a-8b9c-0d1e-2f3a4b5c6d7e/9f86d081884c7d659a2feaa0c55ad015".to_owned()
            )
        );
    }

    #[test]
    fn one_instant_has_one_spelling() {
        // The same instant written two ways is one identity: the builder
        // normalizes every timestamp to the `Z` shape inside the hashed
        // bytes.
        let mut given = input();
        given.last_at = Some("2026-12-28T12:00:00+00:00");
        let (value, _) = fact_envelope(&given).unwrap();
        assert_eq!(
            value["payload"]["last_at"],
            Value::String("2026-12-28T12:00:00Z".to_owned())
        );
        let mut other = input();
        other.last_at = Some("2026-12-28T13:00:00+01:00");
        let (other, _) = fact_envelope(&other).unwrap();
        assert_eq!(
            other["payload"]["last_at"],
            Value::String("2026-12-28T12:00:00Z".to_owned()),
            "the same instant in another offset normalizes the same"
        );
        assert!(envelope::normalize_rfc3339("yesterday-ish").is_none());
    }

    #[test]
    fn previous_sits_inside_the_hashed_bytes() {
        let (first, _) = fact_envelope(&input()).unwrap();
        let first_id = first["id"].as_str().unwrap().to_owned();
        let mut second = input();
        second.previous = vec![first_id.clone()];
        second.recorded_at = "2026-12-28T12:00:02Z";
        let (second, _) = fact_envelope(&second).unwrap();
        let second_id = second["id"].as_str().unwrap().to_owned();
        assert_ne!(first_id, second_id, "previous changes the id (OQ-3)");
        assert_eq!(
            second["previous"],
            Value::Array(vec![Value::String(first_id)])
        );
    }

    // ---- the physical layout (V-3) ---------------------------------------

    #[test]
    fn the_fact_path_is_content_addressed() {
        let common = Path::new("/tmp/clone/.git");
        let id = "sha256:bf69914b999ddc8bc8129e7f0d19b364351c368f47b35a99b7638b68600620eb";
        assert_eq!(
            fact_path(common, id).unwrap(),
            common.join("vessa/facts/bf/bf69914b999ddc8bc8129e7f0d19b364351c368f47b35a99b7638b68600620eb.json")
        );
        assert!(fact_path(common, "sha256:short").is_none());
        assert!(fact_path(
            common,
            "bf69914b999ddc8bc8129e7f0d19b364351c368f47b35a99b7638b68600620eb"
        )
        .is_none());
    }

    #[test]
    fn the_index_ref_is_one_segment_per_component() {
        // An ordinary id is one component, unchanged.
        assert_eq!(
            fact_ref("claude", "b2c3d4e5-6f7a-8b9c-0d1e-2f3a4b5c6d7e").unwrap(),
            "refs/vessa/facts/claude/b2c3d4e5-6f7a-8b9c-0d1e-2f3a4b5c6d7e"
        );
        // A compound Claude `<session>/<agentId>` is joined inside ONE
        // component with `+`, never left as two segments (V-3's mandatory
        // mechanical constraint).
        let compound = fact_ref(
            "claude",
            "b2c3d4e5-6f7a-8b9c-0d1e-2f3a4b5c6d7e/9f86d081884c7d659a2feaa0c55ad015",
        )
        .unwrap();
        assert_eq!(
            compound,
            "refs/vessa/facts/claude/b2c3d4e5-6f7a-8b9c-0d1e-2f3a4b5c6d7e+9f86d081884c7d659a2feaa0c55ad015"
        );
        assert_eq!(
            compound.matches('/').count(),
            4,
            "one segment per component"
        );
        // The parent's ref is not a directory prefix of the child's.
        let parent = fact_ref("claude", "b2c3d4e5-6f7a-8b9c-0d1e-2f3a4b5c6d7e").unwrap();
        assert!(!compound.starts_with(&format!("{parent}/")));
        // Unsafe identities are quarantined, never flattened into a ref.
        assert!(fact_ref("claude", "/tmp/session").is_none());
        assert!(fact_ref("claude", "two words").is_none());
        assert!(fact_ref("../etc", "s-1").is_none());
        assert!(
            fact_ref("codex", "s-1/agent-a").is_none(),
            "a compound is Claude's alone"
        );
    }

    #[test]
    fn parent_and_child_refs_coexist_in_a_real_repository() {
        // The mechanical constraint against real Git: create both refs and
        // read them back (V-3 review fix 2026-12-29).
        let root = std::env::temp_dir().join(format!(
            "vessa-facts-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(&root)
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
        };
        git(&["init", "-q", "."]);
        // The clone's common git folder, as `git rev-parse --git-common-dir`
        // names it: the facts live under it (V-3).
        let common = root.join(".git");
        let (value, bytes) = fact_envelope(&input()).unwrap();
        let id = value["id"].as_str().unwrap().to_owned();
        // The fact file is written content-addressed and reads back verified.
        write_fact(&common, &id, &bytes).unwrap();
        assert_eq!(read_fact(&common, &id).unwrap(), value);
        // Writing the same fact again is the same fact, not an error.
        write_fact(&common, &id, &bytes).unwrap();
        // The index refs: the canonical bytes as a blob each, parent and
        // child side by side, indexed by the real index_fact.
        let mut child = input();
        child.session_id = "b2c3d4e5-6f7a-8b9c-0d1e-2f3a4b5c6d7e/9f86d081884c7d659a2feaa0c55ad015";
        let (_, child_bytes) = fact_envelope(&child).unwrap();
        for (agent, session_id, bytes) in [
            (
                "claude",
                "b2c3d4e5-6f7a-8b9c-0d1e-2f3a4b5c6d7e",
                bytes.as_slice(),
            ),
            (
                "claude",
                "b2c3d4e5-6f7a-8b9c-0d1e-2f3a4b5c6d7e/9f86d081884c7d659a2feaa0c55ad015",
                child_bytes.as_slice(),
            ),
        ] {
            index_fact(&common, agent, session_id, bytes).unwrap();
        }
        let parent_ref = fact_ref("claude", "b2c3d4e5-6f7a-8b9c-0d1e-2f3a4b5c6d7e").unwrap();
        let child_ref = fact_ref(
            "claude",
            "b2c3d4e5-6f7a-8b9c-0d1e-2f3a4b5c6d7e/9f86d081884c7d659a2feaa0c55ad015",
        )
        .unwrap();
        assert!(git(&["rev-parse", &parent_ref]).len() == 40);
        assert!(git(&["rev-parse", &child_ref]).len() == 40);
        assert_ne!(
            git(&["rev-parse", &parent_ref]),
            git(&["rev-parse", &child_ref]),
            "parent and child facts are distinct objects"
        );
        let listed = git(&["for-each-ref", "refs/vessa/facts/"]);
        assert!(listed.contains(&parent_ref));
        assert!(listed.contains(&child_ref));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_failed_head_lookup_is_an_error_not_an_absent_ref() {
        // CL-02-V review round 2, blocking: a Git failure (here: the common
        // folder is no repository at all, so rev-parse exits 128) must not
        // read as "no head" — writing over an unreadable head would replace
        // it without linking its history.
        let root = std::env::temp_dir().join(format!(
            "vessa-facts-nohead-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        // Not a git repository: the lookup fails, it does not come back absent.
        assert!(
            read_head_fact(&root, "claude", "s-1").is_err(),
            "a failed lookup is an error, never an absent ref"
        );
        // A real repository without the ref IS authoritatively absent.
        let out = std::process::Command::new("git")
            .args(["init", "-q", "."])
            .current_dir(&root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(out.status.success());
        let common = root.join(".git");
        assert!(matches!(read_head_fact(&common, "claude", "s-1"), Ok(None)));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_corrupt_fact_is_refused_on_read() {
        let root = std::env::temp_dir().join(format!(
            "vessa-facts-corrupt-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let (value, bytes) = fact_envelope(&input()).unwrap();
        let id = value["id"].as_str().unwrap().to_owned();
        write_fact(&root, &id, &bytes).unwrap();
        // Tampered bytes under the same name fail verification (ARC-009).
        let path = fact_path(&root, &id).unwrap();
        let mut tampered = value.clone();
        tampered["payload"]["placement_class"] = Value::String("files".to_owned());
        std::fs::write(&path, envelope::canonical(&tampered).unwrap()).unwrap();
        assert!(read_fact(&root, &id).is_err());
        // Another schema fails closed (X-5).
        assert!(envelope::verify(&bytes, "vessa-pointer.v1").is_err());
        std::fs::remove_dir_all(&root).ok();
    }

    /// Review round 1 (vessa#88), look: a broken loose ref makes git exit 1
    /// with a warning on stderr and empty stdout — not the silence of an
    /// authoritatively absent ref. Treating it as absence would mint a false
    /// `unresolved` pointer or write over an unreadable head.
    #[test]
    fn a_broken_ref_is_an_error_not_an_absent_ref() {
        let root = std::env::temp_dir().join(format!(
            "vessa-facts-brokenref-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let out = std::process::Command::new("git")
            .args(["init", "-q", "."])
            .current_dir(&root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(out.status.success());
        let common = root.join(".git");
        // An absent ref is authoritatively absent: exit 1, saying nothing.
        assert!(matches!(read_head_fact(&common, "claude", "s-1"), Ok(None)));
        // A corrupt loose ref: exit 1, empty stdout, a warning on stderr.
        let ref_dir = common.join("refs/vessa/facts/claude");
        std::fs::create_dir_all(&ref_dir).unwrap();
        std::fs::write(ref_dir.join("s-1"), "garbage-not-hex\n").unwrap();
        assert!(
            read_head_fact(&common, "claude", "s-1").is_err(),
            "a broken ref is an error, never an absent ref"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    /// Review round 1 (vessa#88), look: the ref is an index, never the
    /// record — a fact indexed under the wrong session's name is refused,
    /// never accepted as that session's head.
    #[test]
    fn a_head_fact_naming_another_session_is_refused() {
        let root = std::env::temp_dir().join(format!(
            "vessa-facts-wrongname-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let out = std::process::Command::new("git")
            .args(["init", "-q", "."])
            .current_dir(&root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(out.status.success());
        let common = root.join(".git");
        // A fact for s-2, indexed under s-1's ref name.
        let mut given = input();
        given.session_id = "s-2";
        let (value, bytes) = fact_envelope(&given).unwrap();
        let id = value["id"].as_str().unwrap().to_owned();
        write_fact(&common, &id, &bytes).unwrap();
        let blob = git_common(&common, &["hash-object", "-w", "--stdin"], Some(&bytes)).unwrap();
        git_common(
            &common,
            &["update-ref", "refs/vessa/facts/claude/s-1", &blob],
            None,
        )
        .unwrap();
        assert!(
            read_head_fact(&common, "claude", "s-1").is_err(),
            "a fact naming another session is refused, never accepted"
        );
        // Under its own name it reads.
        git_common(
            &common,
            &["update-ref", "refs/vessa/facts/claude/s-2", &blob],
            None,
        )
        .unwrap();
        assert!(matches!(
            read_head_fact(&common, "claude", "s-2"),
            Ok(Some(_))
        ));
        std::fs::remove_dir_all(&root).ok();
    }
}
