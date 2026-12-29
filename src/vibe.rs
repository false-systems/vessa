//! Mistral Vibe's unified session store: one directory per session under
//! `~/.vibe/logs/session/unified/<id>/`, in the `vibe-journal` format a
//! built-in `harness.v1` profile names. A session directory holds:
//!
//! * `meta.json` — a root session's own metadata (identity, start and end,
//!   folder, branch). Subagent sessions (`child-<hex>` directories) carry
//!   none.
//! * `listing-summary.json` — the listing entry every session carries:
//!   `entry.identity` (kind, session, root and parent ids), `entry.metadata`
//!   (the folder), `entry.session` (id, parent and root ids, created and
//!   updated times, in milliseconds).
//! * `journal/<sequence>.jsonl` — the recovery log: hash-chained records,
//!   one JSON object per line. A `projection_delta` record's `payload.delta`
//!   carries the history entries the conversation gained (`append_entry`) or
//!   replaced (`replace_entry`).
//! * `chunks/<sha256>.json` — sealed history: each a JSON array of entries
//!   in the same shape the journal's deltas carry. A session's older history
//!   lives here, not in the journal.
//!
//! An entry is one history item: `type` (`message`, `reasoning`, `effect`,
//! …), `id`, for a message its `role` (`user`, `assistant`) and `content`
//! text blocks, `createdAt`/`updatedAt` in milliseconds, and for an `effect`
//! whose `detail.kind` is `tool`, the call's structured `detail.input`.
//!
//! Only the layout Vessa knows is read. What a session holds that Vessa does
//! not read (request records, checkpoints, token usage) is left alone; what
//! cannot be read is said as a limitation, never guessed. No spending
//! features: token counts are not imported.
use crate::model::Session;
use anyhow::{Context, Result};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The store format every session directory's `CURRENT` file declares.
const STORE_FORMAT: &str = "mistral.vibe.unified-session-store/";

/// Whether `path` is a Vibe session directory: a directory whose `journal/`
/// holds at least one `.jsonl` record file and whose `CURRENT` file declares
/// the unified store's format. Both are checked without following symbolic
/// links, as every reader here refuses them: a directory that merely has a
/// `journal/` folder is not claimed, and stays searchable for the
/// transcripts it may really hold.
pub fn is_session_dir(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.is_dir() {
        return false;
    }
    // The format marker: CURRENT declares the store format. A symlinked
    // CURRENT is not followed.
    let current = path.join("CURRENT");
    let Ok(meta) = std::fs::symlink_metadata(&current) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    let declared = std::fs::read_to_string(&current)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value["store_format"].as_str().map(str::to_owned))
        .is_some_and(|format| format.starts_with(STORE_FORMAT));
    if !declared {
        return false;
    }
    let journal = path.join("journal");
    let Ok(meta) = std::fs::symlink_metadata(&journal) else {
        return false;
    };
    if !meta.is_dir() {
        return false;
    }
    let Ok(entries) = std::fs::read_dir(&journal) else {
        return false;
    };
    entries.filter_map(|entry| entry.ok()).any(|entry| {
        // file_type does not follow symbolic links: a symlinked record file
        // is not a record file here.
        entry.file_type().is_ok_and(|kind| kind.is_file())
            && entry.path().extension().is_some_and(|ext| ext == "jsonl")
    })
}

/// When the session directory was last written: the newest of its metadata
/// files, its journal record files, and its `chunks/` folder (a sealed chunk
/// added there is a write). Only metadata is read, and symbolic links are
/// not followed, as everywhere here.
pub fn last_written(dir: &Path) -> Option<std::time::SystemTime> {
    let modified = |path: &Path| {
        std::fs::symlink_metadata(path)
            .ok()
            .filter(|meta| !meta.file_type().is_symlink())
            .and_then(|meta| meta.modified().ok())
    };
    let mut newest = modified(&dir.join("meta.json"))
        .into_iter()
        .chain(modified(&dir.join("listing-summary.json")))
        .chain(modified(&dir.join("chunks")))
        .max();
    if let Ok(entries) = std::fs::read_dir(dir.join("journal")) {
        for entry in entries.filter_map(|entry| entry.ok()) {
            // file_type does not follow symbolic links.
            if entry.file_type().is_ok_and(|kind| kind.is_file())
                && entry.path().extension().is_some_and(|ext| ext == "jsonl")
            {
                newest = newest.max(modified(&entry.path()));
            }
        }
    }
    newest
}

/// One history entry, as Vessa reads it.
pub struct Entry {
    /// When the entry was created, from its `createdAt` milliseconds.
    pub at: Option<chrono::DateTime<chrono::Utc>>,
    /// The entry as written.
    pub value: Value,
    /// Where it stands in the read order, as a line number stands in a
    /// transcript: chunks first in their order, then the journal's records.
    pub line: usize,
}

/// A session directory read whole: its header and its history entries.
pub struct Read {
    pub session: Session,
    /// The history entries in turn order (see [`entries`]).
    pub entries: Vec<Entry>,
}

/// The identity facts a session directory states about itself, from
/// `meta.json` and `listing-summary.json`, each fact taken from the first
/// source that has it. A file that is absent or unreadable is not an error
/// here; what it cannot say is unknown, and said where it matters.
#[derive(Default)]
struct Identity {
    id: Option<String>,
    parent: Option<String>,
    root: Option<String>,
    subagent: bool,
    started_at: Option<String>,
    cwd: Option<String>,
    branch: Option<String>,
    /// The listing's `updatedAt`, and the metadata's `end_time`: when the
    /// session was last active, before any entry is read.
    updated_at: Option<chrono::DateTime<chrono::Utc>>,
    limitations: Vec<String>,
}

fn text(value: &Value, key: &str) -> Option<String> {
    value[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// A milliseconds timestamp as a UTC time.
fn millis(value: &Value) -> Option<chrono::DateTime<chrono::Utc>> {
    value
        .as_i64()
        .and_then(chrono::DateTime::from_timestamp_millis)
}

/// An RFC 3339 timestamp as a UTC time.
fn rfc3339(value: &Value) -> Option<chrono::DateTime<chrono::Utc>> {
    value
        .as_str()
        .and_then(|text| chrono::DateTime::parse_from_rfc3339(text).ok())
        .map(|at| at.to_utc())
}

impl Identity {
    /// Read `meta.json` and `listing-summary.json` of `dir`.
    fn read(dir: &Path) -> Self {
        let mut identity = Identity::default();
        let meta = read_json(&dir.join("meta.json"), &mut identity.limitations);
        let listing = read_json(&dir.join("listing-summary.json"), &mut identity.limitations);
        if let Some(meta) = &meta {
            identity.id = text(meta, "session_id");
            identity.parent = text(meta, "parent_session_id");
            identity.started_at = text(meta, "start_time");
            identity.branch = text(meta, "git_branch");
            identity.cwd = meta["environment"]["working_directory"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .or_else(|| text(meta, "origin_directory"));
            identity.subagent = meta["spawned_by_session_id"].is_string()
                || meta["started_by_session_id"].is_string();
            identity.updated_at = rfc3339(&meta["end_time"]);
        }
        if let Some(listing) = &listing {
            let entry = &listing["entry"];
            let session = &entry["session"];
            let found = &entry["identity"];
            let metadata = &entry["metadata"];
            identity.id = identity
                .id
                .or_else(|| text(session, "id"))
                .or_else(|| text(found, "session_id"));
            identity.parent = identity
                .parent
                .or_else(|| text(session, "parentSessionId"))
                .or_else(|| text(found, "parent_session_id"))
                .or_else(|| text(metadata, "parent_session_id"));
            identity.root = text(session, "rootSessionId")
                .or_else(|| text(found, "root_session_id"))
                .or_else(|| text(metadata, "root_session_id"));
            identity.subagent |= found["kind"].as_str() == Some("subagent");
            if identity.started_at.is_none() {
                identity.started_at = millis(&session["createdAt"]).map(|at| at.to_rfc3339());
            }
            identity.cwd = identity.cwd.or_else(|| text(metadata, "cwd"));
            identity.updated_at = identity.updated_at.max(millis(&session["updatedAt"]));
        }
        // The directory's own name is the session id the store lists it
        // under; a subagent directory is named `child-<hex>`.
        let name = dir
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        identity.id = identity
            .id
            .or_else(|| (!name.is_empty()).then(|| name.to_owned()));
        identity.subagent |= name.starts_with("child-");
        identity
    }

    /// The session these facts say this is. The root a session names is the
    /// session at the top of its chain; a session that names itself as its
    /// own root names none.
    fn session(&self, dir: &Path) -> Result<Session> {
        let id = self
            .id
            .clone()
            .context("missing session identity: no meta.json, listing-summary.json or directory name says it")?;
        let root = self.root.clone().filter(|root| *root != id);
        let cwd = self.cwd.clone().unwrap_or_default();
        Ok(Session {
            agent: "vibe".into(),
            id,
            parent: self.parent.clone(),
            started_at: self.started_at.clone(),
            cwd: cwd.clone(),
            source: dir.display().to_string(),
            // A session directory is many files, not one transcript whose
            // bytes can be hashed as read: no per-session hash is taken,
            // as of an opencode store.
            source_sha256: None,
            last_at: self.updated_at,
            limitations: self.limitations.clone(),
            ohjaa: Vec::new(),
            entrypoint: None,
            originator: None,
            branch: self.branch.clone(),
            // Its folder is a place it worked, as every folder a session
            // records is.
            touched: (!cwd.is_empty())
                .then(|| PathBuf::from(cwd))
                .into_iter()
                .collect(),
            launched: Vec::new(),
            root,
            subagent: self.subagent,
            partly_sidechain: false,
        })
    }
}

/// A JSON file read, or none when it is absent; one that is present but
/// unreadable or not JSON is said in `limitations`. A symbolic link is not
/// followed: it is said, as the directory search says one.
fn read_json(path: &Path, limitations: &mut Vec<String>) -> Option<Value> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            limitations.push(format!("{}: symlink not followed", path.display()));
            None
        }
        Ok(meta) if !meta.is_file() => None,
        Ok(_) => match std::fs::read_to_string(path) {
            Ok(text) => match serde_json::from_str(&text) {
                Ok(value) => Some(value),
                Err(error) => {
                    limitations.push(format!("{}: not JSON: {error}", path.display()));
                    None
                }
            },
            Err(error) => {
                limitations.push(format!("{}: cannot be read: {error}", path.display()));
                None
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            limitations.push(format!("{}: cannot be looked at: {error}", path.display()));
            None
        }
    }
}

/// A session directory's header alone: what `meta.json` and
/// `listing-summary.json` say about it, with no history read.
pub fn header(dir: &Path) -> Result<Session> {
    Identity::read(dir).session(dir)
}

/// The history entries of a session directory, in turn order, with what
/// could not be read said in `limitations`.
///
/// Sealed chunks come first, ordered by their entries' earliest `createdAt`
/// (then by name, so the order is deterministic), each chunk's entries in
/// their written order; then the journal's record files in name order —
/// their zero-padded sequence names sort as the records were written — each
/// record's `projection_delta` deltas in order. An entry carried twice (a
/// sealed copy and a live one, or a `replace_entry`) keeps its first
/// position and its last value. The result is sorted by creation time — a
/// stable sort, so entries sharing a millisecond keep their read order,
/// which within the journal is the records' own sequence; an entry with no
/// time sorts last. Only `projection_delta` records are read for entries: a
/// request record (`command_reserved`, `core_input`) carries the same turn
/// the projection carries, and the projection is the history. Symbolic links
/// are not followed anywhere, as everywhere here; a symlinked file is said
/// and skipped.
pub fn entries(dir: &Path, limitations: &mut Vec<String>) -> Result<Vec<Entry>> {
    let mut collected: Vec<Entry> = Vec::new();
    // Sealed history.
    let mut chunks: Vec<(String, Vec<Value>)> = Vec::new();
    let chunks_dir = dir.join("chunks");
    match std::fs::symlink_metadata(&chunks_dir) {
        Ok(meta) if meta.file_type().is_symlink() => {
            limitations.push(format!("{}: symlink not followed", chunks_dir.display()))
        }
        Ok(meta) if meta.is_dir() => match std::fs::read_dir(&chunks_dir) {
            Ok(entries) => {
                for entry in entries.filter_map(|entry| entry.ok()) {
                    let path = entry.path();
                    // file_type does not follow symbolic links.
                    if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
                        if entry.file_type().is_ok_and(|kind| kind.is_symlink()) {
                            limitations.push(format!("{}: symlink not followed", path.display()));
                        }
                        continue;
                    }
                    if !path.extension().is_some_and(|ext| ext == "json") {
                        continue;
                    }
                    let name = path
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .unwrap_or_default()
                        .to_owned();
                    match std::fs::read_to_string(&path) {
                        Ok(text) => match serde_json::from_str::<Value>(&text) {
                            Ok(Value::Array(items)) => chunks.push((name, items)),
                            Ok(_) => limitations
                                .push(format!("{}: not an array of entries", path.display())),
                            Err(error) => {
                                limitations.push(format!("{}: not JSON: {error}", path.display()))
                            }
                        },
                        Err(error) => {
                            limitations.push(format!("{}: cannot be read: {error}", path.display()))
                        }
                    }
                }
            }
            Err(error) => limitations.push(format!(
                "{}: cannot be listed: {error}",
                chunks_dir.display()
            )),
        },
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => limitations.push(format!(
            "{}: cannot be looked at: {error}",
            chunks_dir.display()
        )),
    }
    let first_at = |items: &Vec<Value>| {
        items
            .iter()
            .filter_map(|item| millis(&item["createdAt"]))
            .min()
    };
    chunks.sort_by_key(|(name, items)| (first_at(items), name.clone()));
    for (_, items) in chunks {
        for value in items {
            push(&mut collected, value);
        }
    }
    // The live journal.
    let journal = dir.join("journal");
    let mut files: Vec<PathBuf> = match std::fs::symlink_metadata(&journal) {
        Ok(meta) if meta.file_type().is_symlink() => {
            anyhow::bail!("{}: symlink not followed", journal.display())
        }
        Ok(meta) if meta.is_dir() => match std::fs::read_dir(&journal) {
            Ok(entries) => entries
                .filter_map(|entry| entry.ok())
                .filter(|entry| {
                    // file_type does not follow symbolic links; a symlinked
                    // record file is said and skipped.
                    if entry.file_type().is_ok_and(|kind| kind.is_symlink()) {
                        limitations
                            .push(format!("{}: symlink not followed", entry.path().display()));
                        return false;
                    }
                    entry.file_type().is_ok_and(|kind| kind.is_file())
                        && entry.path().extension().is_some_and(|ext| ext == "jsonl")
                })
                .map(|entry| entry.path())
                .collect(),
            Err(error) => {
                anyhow::bail!("{}: cannot be listed: {error}", journal.display())
            }
        },
        Ok(_) => Vec::new(),
        Err(error) => {
            anyhow::bail!("{}: cannot be looked at: {error}", journal.display())
        }
    };
    files.sort();
    for file in files {
        let text = std::fs::read_to_string(&file)
            .with_context(|| format!("cannot read {}", file.display()))?;
        for (index, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let record: Value = match serde_json::from_str(line) {
                Ok(record) => record,
                Err(error) => {
                    limitations.push(format!(
                        "{}: line {}: malformed JSON: {error}",
                        file.display(),
                        index + 1
                    ));
                    continue;
                }
            };
            if record["type"].as_str() != Some("projection_delta") {
                continue;
            }
            for delta in record["payload"]["delta"].as_array().into_iter().flatten() {
                let op = delta["op"].as_str().unwrap_or_default();
                if !matches!(op, "append_entry" | "replace_entry") {
                    continue;
                }
                let entry = &delta["entry"];
                if entry.is_object() {
                    push(&mut collected, entry.clone());
                }
            }
        }
    }
    // One identity however many copies hold it: the first position, the
    // last value. An entry with no id is kept as written, once per copy.
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut ordered: Vec<Entry> = Vec::with_capacity(collected.len());
    for entry in collected {
        let id = entry.value["id"].as_str().map(str::to_owned);
        match id {
            Some(id) => match seen.get(&id) {
                Some(&at) => {
                    ordered[at].value = entry.value;
                    ordered[at].at = entry.at;
                }
                None => {
                    seen.insert(id, ordered.len());
                    ordered.push(entry);
                }
            },
            None => ordered.push(entry),
        }
    }
    // A stable sort by creation time alone: entries sharing a millisecond
    // keep their read order, so a reply never sorts before the message that
    // prompted it.
    ordered.sort_by_key(|entry| entry.at.map(|at| at.timestamp_millis()).unwrap_or(i64::MAX));
    for (index, entry) in ordered.iter_mut().enumerate() {
        entry.line = index + 1;
    }
    Ok(ordered)
}

/// An entry into the collected order, its time from `createdAt`.
fn push(collected: &mut Vec<Entry>, value: Value) {
    let at = millis(&value["createdAt"]);
    collected.push(Entry { at, value, line: 0 });
}

/// A session directory read whole: its header, and its history entries with
/// the session's last activity and touched paths taken from them.
pub fn read(dir: &Path) -> Result<Read> {
    let identity = Identity::read(dir);
    let mut session = identity.session(dir)?;
    let mut limitations = std::mem::take(&mut session.limitations);
    let entries = entries(dir, &mut limitations)?;
    for entry in &entries {
        if let Some(at) = entry.at {
            session.last_at = session.last_at.max(Some(at));
        }
        touched(&entry.value, &session.cwd, &mut session.touched);
    }
    session.limitations = limitations;
    Ok(Read { session, entries })
}

/// The files and folders one entry's structured tool call names, into `out`;
/// a relative path is made absolute against the session's folder. Only
/// fields that hold a path are read, never free text: a shell command, a
/// prompt or a reply is not searched for paths. Vibe's tools name their
/// paths as `path` (`file_system.read_file`, `file_system.write_file`, the
/// scratchpad), `file_path` (`file_system.edit`) and `cwd` (`process.start`).
fn touched(value: &Value, cwd: &str, out: &mut std::collections::BTreeSet<PathBuf>) {
    if value["type"].as_str() != Some("effect") {
        return;
    }
    let detail = &value["detail"];
    if detail["kind"].as_str() != Some("tool") {
        return;
    }
    let input = &detail["input"];
    for key in ["path", "file_path", "cwd"] {
        if let Some(path) = input[key].as_str() {
            touch(out, path, cwd);
        }
    }
}

/// `path` into `out`, made absolute against `cwd`; a relative path with no
/// folder to resolve it against is left out.
fn touch(out: &mut std::collections::BTreeSet<PathBuf>, path: &str, cwd: &str) {
    if path.is_empty() {
        return;
    }
    let path = Path::new(path);
    if path.is_absolute() {
        out.insert(path.to_path_buf());
    } else if !cwd.is_empty() {
        out.insert(Path::new(cwd).join(path));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A synthetic session directory in a temporary folder: the files a real
    /// one holds, with synthetic values only.
    struct Fixture {
        root: PathBuf,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!(
                "vessa-vibe-{}-{}-{name}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir_all(&root).unwrap();
            Fixture { root }
        }

        /// A root session `id` in `cwd`, with one user message and one
        /// assistant reply in a sealed chunk, and one user message in the
        /// journal.
        fn session(&self, id: &str, cwd: &str) -> PathBuf {
            let dir = self.root.join(id);
            std::fs::create_dir_all(dir.join("journal")).unwrap();
            std::fs::create_dir_all(dir.join("chunks")).unwrap();
            std::fs::write(
                dir.join("CURRENT"),
                json!({"session_id": id, "snapshot_sequence": 1,
                    "store_format": "mistral.vibe.unified-session-store/v1"})
                .to_string(),
            )
            .unwrap();
            std::fs::write(
                dir.join("meta.json"),
                json!({
                    "session_id": id,
                    "parent_session_id": null,
                    "start_time": "2026-10-01T10:00:00.000000+00:00",
                    "end_time": "2026-10-01T10:04:00.000000+00:00",
                    "git_branch": "main",
                    "environment": {"working_directory": cwd},
                })
                .to_string(),
            )
            .unwrap();
            std::fs::write(
                dir.join("listing-summary.json"),
                json!({"entry": {
                    "identity": {"kind": "root", "session_id": id,
                        "root_session_id": id, "parent_session_id": null, "depth": 0},
                    "metadata": {"cwd": cwd},
                    "session": {"id": id, "parentSessionId": null, "rootSessionId": id,
                        "createdAt": 1790848800000i64, "updatedAt": 1790849040000i64},
                }})
                .to_string(),
            )
            .unwrap();
            let chunk = json!([
                {"type": "message", "id": "rs-aaa", "role": "user", "source": "turn_start",
                    "content": [{"type": "text", "text": "Fix the widget."}],
                    "createdAt": 1790848860000i64, "sessionId": id},
                {"type": "message", "id": "as-bbb", "role": "assistant",
                    "content": [{"type": "text", "text": "Done."}],
                    "createdAt": 1790848920000i64, "sessionId": id},
                {"type": "effect", "id": "effect-ccc",
                    "detail": {"kind": "tool", "toolName": "file_system.edit",
                        "input": {"file_path": "src/widget.rs", "old_string": "a", "new_string": "b"}},
                    "createdAt": 1790848930000i64, "sessionId": id},
            ]);
            std::fs::write(dir.join("chunks/aaaa.json"), chunk.to_string()).unwrap();
            let record = |sequence: i64, entry: Value| {
                json!({
                    "type": "projection_delta",
                    "sequence": sequence,
                    "payload": {"delta": [{"op": "append_entry", "entry": entry}]},
                    "previous_record_sha256": null,
                    "record_sha256": "abc",
                    "recovery_journal_record_version": 1,
                })
                .to_string()
            };
            let steered = json!({"type": "message", "id": "rs-ddd", "role": "user",
                "source": "turn_steer", "content": [{"type": "text", "text": "Also on Linux."}],
                "createdAt": 1790849100000i64, "sessionId": id});
            std::fs::write(
                dir.join("journal/0000000000000001.jsonl"),
                format!("{}\n", record(1, steered)),
            )
            .unwrap();
            dir
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn a_session_directory_is_known_by_its_journal_and_format_marker() {
        let fixture = Fixture::new("is-session");
        let dir = fixture.session("abc-123", "/work");
        assert!(is_session_dir(&dir));
        assert!(!is_session_dir(&fixture.root));
        assert!(!is_session_dir(&dir.join("meta.json")));
        let plain = fixture.root.join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        assert!(!is_session_dir(&plain));
        // A directory with a journal but no store format marker is not
        // claimed: it stays searchable for the transcripts it may hold.
        let unrelated = fixture.root.join("unrelated");
        std::fs::create_dir_all(unrelated.join("journal")).unwrap();
        std::fs::write(unrelated.join("journal/0000000000000001.jsonl"), "{}\n").unwrap();
        assert!(!is_session_dir(&unrelated));
        // A symlinked journal is not followed.
        #[cfg(unix)]
        {
            let linked = fixture.root.join("linked");
            std::fs::create_dir_all(&linked).unwrap();
            std::fs::write(
                linked.join("CURRENT"),
                json!({"store_format": "mistral.vibe.unified-session-store/v1"}).to_string(),
            )
            .unwrap();
            std::os::unix::fs::symlink(dir.join("journal"), linked.join("journal")).unwrap();
            assert!(!is_session_dir(&linked));
        }
    }

    #[test]
    fn the_header_comes_from_meta_and_the_listing() {
        let fixture = Fixture::new("header");
        let dir = fixture.session("abc-123", "/work");
        let session = header(&dir).unwrap();
        assert_eq!(session.agent, "vibe");
        assert_eq!(session.id, "abc-123");
        assert_eq!(session.parent, None);
        assert_eq!(session.root, None);
        assert!(!session.subagent);
        assert_eq!(
            session.started_at.as_deref(),
            Some("2026-10-01T10:00:00.000000+00:00")
        );
        assert_eq!(session.cwd, "/work");
        assert_eq!(session.branch.as_deref(), Some("main"));
        assert_eq!(
            session.last_at,
            chrono::DateTime::from_timestamp_millis(1790849040000)
        );
        assert!(session.touched.contains(Path::new("/work")));
    }

    #[test]
    fn a_subagent_names_its_root_and_parent() {
        let fixture = Fixture::new("subagent");
        let dir = fixture.root.join("child-0123456789abcdef");
        std::fs::create_dir_all(dir.join("journal")).unwrap();
        std::fs::write(
            dir.join("CURRENT"),
            json!({"session_id": "child-0123456789abcdef", "snapshot_sequence": 1,
                "store_format": "mistral.vibe.unified-session-store/v1"})
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            dir.join("journal/0000000000000001.jsonl"),
            "{\"type\":\"projection_delta\",\"payload\":{\"delta\":[]}}\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("listing-summary.json"),
            json!({"entry": {
                "identity": {"kind": "subagent", "session_id": "child-0123456789abcdef",
                    "root_session_id": "abc-123", "parent_session_id": "abc-123", "depth": 1},
                "metadata": {"cwd": "/work", "root_session_id": "abc-123",
                    "parent_session_id": "abc-123"},
                "session": {"id": "child-0123456789abcdef", "parentSessionId": "abc-123",
                    "rootSessionId": "abc-123", "createdAt": 1790812860000i64,
                    "updatedAt": 1790813100000i64},
            }})
            .to_string(),
        )
        .unwrap();
        let session = header(&dir).unwrap();
        assert_eq!(session.id, "child-0123456789abcdef");
        assert_eq!(session.parent.as_deref(), Some("abc-123"));
        assert_eq!(session.root.as_deref(), Some("abc-123"));
        assert!(session.subagent);
        assert_eq!(session.cwd, "/work");
        assert_eq!(session.subagent_of(), Some("abc-123"));
    }

    #[test]
    fn the_full_read_merges_chunks_and_journal_and_deduplicates() {
        let fixture = Fixture::new("read");
        let dir = fixture.session("abc-123", "/work");
        // A sealed copy of the journal's entry, and a replaced value: the
        // last value wins at the first position.
        let duplicate = json!([
            {"type": "message", "id": "rs-ddd", "role": "user", "source": "turn_steer",
                "content": [{"type": "text", "text": "Also on Linux."}],
                "createdAt": 1790849100000i64, "sessionId": "abc-123"},
        ]);
        std::fs::write(dir.join("chunks/bbbb.json"), duplicate.to_string()).unwrap();
        let read = read(&dir).unwrap();
        let ids: Vec<&str> = read
            .entries
            .iter()
            .map(|entry| entry.value["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["rs-aaa", "as-bbb", "effect-ccc", "rs-ddd"]);
        assert_eq!(read.entries.len(), 4, "the duplicate is one entry");
        // Last activity is the newest entry's, past the listing's updatedAt.
        assert_eq!(
            read.session.last_at,
            chrono::DateTime::from_timestamp_millis(1790849100000)
        );
        // The structured tool call names its file against the session's
        // folder; the free-text fields are not read for paths.
        assert!(read
            .session
            .touched
            .contains(Path::new("/work/src/widget.rs")));
        assert!(!read
            .session
            .touched
            .iter()
            .any(|path| path.to_str().unwrap().contains("old_string")));
    }

    #[test]
    fn a_malformed_journal_line_is_said_not_fatal() {
        let fixture = Fixture::new("malformed");
        let dir = fixture.session("abc-123", "/work");
        std::fs::write(dir.join("journal/0000000000000002.jsonl"), "{broken\n").unwrap();
        let read = read(&dir).unwrap();
        assert!(
            read.session
                .limitations
                .iter()
                .any(|limitation| limitation.contains("malformed JSON")),
            "{:?}",
            read.session.limitations
        );
        assert_eq!(read.entries.len(), 4, "the well-formed records are read");
    }

    #[test]
    fn the_directory_name_is_the_identity_of_last_resort() {
        let fixture = Fixture::new("no-identity");
        let dir = fixture.root.join("session");
        std::fs::create_dir_all(dir.join("journal")).unwrap();
        std::fs::write(
            dir.join("journal/0000000000000001.jsonl"),
            "{\"type\":\"projection_delta\",\"payload\":{\"delta\":[]}}\n",
        )
        .unwrap();
        // The directory name is the identity of last resort, so this reads.
        let session = header(&dir).unwrap();
        assert_eq!(session.id, "session");
    }

    #[test]
    fn last_written_is_the_newest_write() {
        let fixture = Fixture::new("written");
        let dir = fixture.session("abc-123", "/work");
        let written = last_written(&dir).expect("a session was written");
        assert!(written <= std::time::SystemTime::now());
        assert!(last_written(&fixture.root.join("absent")).is_none());
    }

    #[test]
    fn entries_sharing_a_millisecond_keep_their_read_order() {
        let fixture = Fixture::new("same-ms");
        let dir = fixture.session("abc-123", "/work");
        // A user message and its reply created in the same millisecond, the
        // reply appended after: the stable sort keeps the journal's order,
        // so the reply follows the message that prompted it.
        let same_ms = 1790849100000i64;
        let user = json!({"type": "message", "id": "rs-zzz", "role": "user",
            "source": "turn_start", "content": [{"type": "text", "text": "Later."}],
            "createdAt": same_ms, "sessionId": "abc-123"});
        let reply = json!({"type": "message", "id": "as-aaa", "role": "assistant",
            "content": [{"type": "text", "text": "Done."}],
            "createdAt": same_ms, "sessionId": "abc-123"});
        let record = |sequence: i64, entry: Value| {
            json!({
                "type": "projection_delta",
                "sequence": sequence,
                "payload": {"delta": [{"op": "append_entry", "entry": entry}]},
            })
            .to_string()
        };
        std::fs::write(
            dir.join("journal/0000000000000002.jsonl"),
            format!("{}\n{}\n", record(2, user), record(3, reply)),
        )
        .unwrap();
        let mut limitations = Vec::new();
        let entries = entries(&dir, &mut limitations).unwrap();
        let ids: Vec<&str> = entries
            .iter()
            .map(|entry| entry.value["id"].as_str().unwrap())
            .collect();
        let user_at = ids.iter().position(|id| *id == "rs-zzz").unwrap();
        let reply_at = ids.iter().position(|id| *id == "as-aaa").unwrap();
        assert!(user_at < reply_at, "{ids:?}");
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_files_are_said_and_not_followed() {
        let fixture = Fixture::new("symlinks");
        let dir = fixture.session("abc-123", "/work");
        // A symlinked meta.json is not read; the limitation says so.
        let outside = fixture.root.join("outside.json");
        std::fs::write(&outside, json!({"session_id": "hostile"}).to_string()).unwrap();
        std::fs::remove_file(dir.join("meta.json")).unwrap();
        std::os::unix::fs::symlink(&outside, dir.join("meta.json")).unwrap();
        let session = header(&dir).unwrap();
        assert_ne!(session.id, "hostile", "a symlinked meta.json was followed");
        assert!(
            session
                .limitations
                .iter()
                .any(|limitation| limitation.contains("symlink not followed")),
            "{:?}",
            session.limitations
        );
        // A symlinked journal record file is said and skipped.
        let outside_journal = fixture.root.join("outside.jsonl");
        std::fs::write(
            &outside_journal,
            "{\"type\":\"projection_delta\",\"payload\":{\"delta\":[{\"op\":\"append_entry\",\"entry\":{\"type\":\"message\",\"id\":\"rs-evil\",\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"evil\"}],\"createdAt\":1790849100000}}]}}\n",
        )
        .unwrap();
        std::os::unix::fs::symlink(&outside_journal, dir.join("journal/0000000000000009.jsonl"))
            .unwrap();
        let mut limitations = Vec::new();
        let entries = entries(&dir, &mut limitations).unwrap();
        assert!(
            entries.iter().all(|entry| entry.value["id"] != "rs-evil"),
            "a symlinked journal file was followed"
        );
        assert!(
            limitations
                .iter()
                .any(|limitation| limitation.contains("symlink not followed")),
            "{limitations:?}"
        );
    }
}
