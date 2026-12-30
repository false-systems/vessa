//! `vessa collect` and `vessa digest`: what happened, since the person
//! last looked.
//!
//! The human view ohjaa once kept moved here with its 0.9.0 cut, as its
//! step 5 names vessa the home. `collect` gathers what a digest wants into
//! one snapshot, `$XDG_STATE_HOME/vessa/collected.json`
//! (`vessa-collected.v4`; a v3 snapshot is read as legacy), under
//! `collect.lock`, one collect at a time: the
//! sessions of the last seven days, each with its subagents, its activity and
//! the last time a record names, and the sources' warnings. Beyond the
//! session folders every vessa command reads, it asks other programs for
//! the work: one `git rev-parse --show-toplevel --git-common-dir` per
//! folder those sessions ran in (the worktrees of one clone are one
//! repository), `sykli status --json` and `sykli status --commit` per
//! repository found for its remote's default branch, and it counts
//! the proposal files `ohjaa review --list` takes up; one `git remote
//! get-url origin` per repository for its GitHub owner; and one `gh api
//! search/issues` for the team's open pull requests, its only network use. A program that is
//! missing, slow, or answers what vessa cannot read is said, never guessed.
//!
//! `digest` shows what happened since the last digest (or `--since`, which
//! moves no cursor), from that snapshot: one line per session, a day at a
//! time, who is live, and the gaps said as gaps. A snapshot older than five
//! minutes is collected first: the digest starts a collect and waits for it
//! at most ten seconds, then shows the snapshot it has while the collect
//! goes on. `--json` prints `vessa-digest.v2` and changes nothing.
//!
//! The digest's cursor (`vessa/digest.json`, `vessa-digest-cursor.v2`; a
//! v1 cursor imports as legacy)
//! moves only when a person at a terminal reads a full digest: an agent's
//! shell may run the command, and `--since` answers a question rather than
//! catching up, so neither moves it. Exit codes: 0 everything could be
//! read, 4 something could not (it says what), or nothing was collected.

use std::io::IsTerminal as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{anyhow, Context as _, Result};
use serde::{Deserialize, Serialize};

use crate::line;
use crate::model;
use crate::scrub::for_terminal as clean;

/// v2 since the work became one row per clone judged at the remote's
/// default branch, and what waits unknown when not counted: a v1 snapshot
/// followed other rules, so it is not read as this one. v4 since each
/// session carries its stable identity and the snapshot says how many
/// sessions age dropped: a v3 snapshot is read as legacy, with that said.
const COLLECTED_SCHEMA: &str = "vessa-collected.v4";
const LEGACY_COLLECTED_SCHEMA: &str = "vessa-collected.v3";
/// v5 (CL-02-V V-6, ratified 2026-12-28): each session also carries its
/// session-fact envelope id and its structured coverage. Written only under
/// the default-off shadow gate (`VESSA_ENVELOPES=1`, X-2); without the gate
/// a collect writes v4 byte-identically and a v5 snapshot is an unknown
/// schema, failed closed. Under the gate a v4 snapshot reads as legacy,
/// said (V-6).
const COLLECTED_V5_SCHEMA: &str = "vessa-collected.v5";
/// v2 since the cursor became a frontier: the identities already shown and
/// the snapshot time they were proven against, not a wall-clock guess. A
/// v1 cursor imports as legacy, with its limitation said (WP-10, CUR-001..
/// CUR-008, ratified 2026-12-28).
const CURSOR_SCHEMA: &str = "vessa-digest-cursor.v2";
const LEGACY_CURSOR_SCHEMA: &str = "vessa-digest-cursor.v1";
/// v3 (CL-02-V V-5, ratified 2026-12-28): the frontier is a set of
/// session-fact envelope ids — the heads already shown — with the store,
/// subject, coverage and projector version said, replacing the timestamp
/// gap/overlap design. Written only under the shadow gate (X-2); without
/// it a v3 cursor is an unknown schema, failed closed, and under the gate
/// a v2 cursor imports as legacy with its `not_before` floor preserved,
/// said.
const CURSOR_V3_SCHEMA: &str = "vessa-digest-cursor.v3";
/// A digest starts a collect past this age of the snapshot.
const COLLECTS_AFTER_SECS: i64 = 5 * 60;
/// How long a digest waits for a collect it started.
const WAITS: Duration = Duration::from_secs(10);
/// The sessions a snapshot keeps: a digest looks back days, not years.
pub const KEPT: chrono::TimeDelta = chrono::TimeDelta::seconds(7 * 86_400);
/// A session whose last record is this recent is live.
const LIVE_WITHIN: chrono::TimeDelta = chrono::TimeDelta::seconds(30 * 60);
/// A first digest, with no cursor, shows this much.
const FIRST_WINDOW: chrono::TimeDelta = chrono::TimeDelta::seconds(86_400);

/// A session family, including the latest activity of any subagent.
#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub(crate) struct SnapSession {
    pub agent: String,
    pub id: String,
    /// The stable identity the digest frontier deduplicates on:
    /// `<agent>/<id>`, written by the collect that placed the session.
    /// A legacy snapshot that lacks it has it derived at read time, so an
    /// old snapshot and a new one agree on what a session is.
    #[serde(default)]
    pub key: String,
    pub started_at: Option<String>,
    /// Latest observed activity, independent of model metadata.
    pub last_at: Option<String>,
    pub subagents: usize,
    pub cwd: String,
    pub limitations: usize,
    /// The session-fact envelope id (CL-02-V V-6), written under the shadow
    /// gate; absent in a v4 snapshot and when no fact was written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fact_id: Option<String>,
    /// The structured coverage of the session's read (V-6/V-7): the
    /// `envelope::coverage` value — `state` and `vessa-gap.v1` gaps, never
    /// free text. Absent in a v4 snapshot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coverage: Option<serde_json::Value>,
    /// The source transcript's path, read only to hash the fact's
    /// `source_sha256` under the gate; never serialized (V-2, X-6).
    #[serde(skip)]
    pub source: String,
    /// The content digest of the source **as parsed** (model::Session's),
    /// so the fact binds to the bytes the activity came from; never
    /// serialized. `None` falls back to hashing the file at emit time.
    #[serde(skip)]
    pub source_sha256: Option<String>,
}

impl SnapSession {
    /// The identity the frontier knows this session by, derived when a
    /// legacy snapshot did not carry it.
    pub(crate) fn key(&self) -> &str {
        &self.key
    }
}

/// The snapshot a collect writes and a digest reads.
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Collected {
    pub schema: String,
    pub at: String,
    pub sessions: Vec<SnapSession>,
    /// Sessions read that no record places in time: not in the snapshot,
    /// not hidden either.
    pub unplaced: usize,
    /// Sessions read but older than the snapshot keeps: not news, but said
    /// as a count so the snapshot's coverage is known, never guessed.
    /// `None` when the snapshot did not count them (a legacy v3 one): unknown,
    /// never zero.
    #[serde(default)]
    pub dropped_older: Option<usize>,
    pub warnings: Vec<String>,
    /// The repositories the sessions worked in, each judged by the sykli
    /// of this machine. Absent in an older snapshot: none known then.
    #[serde(default)]
    pub repos: Vec<RepoState>,
    /// Why the work's repositories could not be found (git could not run
    /// or answer): then they, and their owners, are unknown, never none.
    #[serde(default)]
    pub work_unread: Option<String>,
    /// What waits for the person: the proposal files in ohjaa's state that
    /// `ohjaa review --list` takes up. Each waits on a person, to decide or,
    /// when ohjaa cannot read it as a proposal, to fix; which is ohjaa's to
    /// say. When not all could be read, the count of what was, a floor,
    /// and `waiting_unread` says why.
    #[serde(default)]
    pub waiting: usize,
    /// Why not every proposal file could be read: `waiting` is then a floor.
    #[serde(default)]
    pub waiting_unread: Option<String>,
    /// The team's open work, as GitHub said at collect time; `owners` is
    /// empty when no repository of the work has its origin on GitHub.
    /// Absent only in a snapshot from a vessa that did not ask: a gap.
    #[serde(default)]
    pub now: Option<Now>,
}

/// The open pull requests of the owners of the work's repositories, as one
/// GitHub's search API said them: what the team is doing, on any machine.
/// GitHub not read is said in `warning`, never as nothing open.
#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub(crate) struct Now {
    /// The GitHub owners asked, from the repositories' `origin`.
    pub owners: Vec<String>,
    /// Latest change first.
    pub pull_requests: Vec<OpenPr>,
    /// True when GitHub had more than vessa asks for ([`SEARCH_LIMIT`]).
    pub more: bool,
    /// How many open pull requests GitHub counted; none when not read.
    #[serde(default)]
    pub total: Option<u64>,
    /// Why GitHub was not read; none when it was.
    pub warning: Option<String>,
}

/// One open pull request, as GitHub names it.
#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub(crate) struct OpenPr {
    /// `owner/name`.
    pub repository: String,
    pub number: u64,
    pub author: String,
    pub draft: bool,
    pub title: String,
    /// When GitHub last saw it change, RFC 3339.
    pub updated_at: String,
    pub url: String,
}

/// How many open pull requests a collect asks GitHub for: one page of the
/// search API, its largest.
const SEARCH_LIMIT: usize = 100;
/// How many of them a digest lists; the rest are counted.
const NOW_SHOWN: usize = 20;

/// One clone the work touched, as the digest reports it.
#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub(crate) struct RepoState {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub traces: Vec<crate::occurrence::Trace>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace_warning: Option<String>,
    /// The clone's name: its main worktree's folder name.
    pub name: String,
    /// The worktree sykli was asked in, absolute.
    pub root: String,
    /// The remote sykli judges against, as it names it (`origin`).
    #[serde(default)]
    pub remote: Option<String>,
    /// That remote's default branch, as sykli names it; none when sykli
    /// names none (`reason` says why).
    #[serde(default)]
    pub branch: Option<String>,
    /// The commit that branch points to, as this clone last fetched it.
    #[serde(default)]
    pub commit: Option<String>,
    /// That commit's proof, as sykli says it: `proven`, `failed`, `none`,
    /// `pending`, `conflict`, `partial`, `stale`, or `unknown`.
    pub proof: String,
    /// sykli's own reason, when it gives one: why the proof is unknown,
    /// partial or stale, a conflict, or what older evidence could not be
    /// read. A fact, not a gap: it never makes the digest partial.
    #[serde(default)]
    pub reason: Option<String>,
    /// How far this clone's own branch of that name is ahead of and behind
    /// it; none when the clone has none or sykli could not count.
    pub ahead: Option<u64>,
    pub behind: Option<u64>,
    /// Why sykli could not be asked, or what it answered that vessa cannot
    /// read: a gap.
    pub warning: Option<String>,
    /// The structured evidence gaps of a `sykli-commit-status.v2` answer,
    /// each kept apart from the display `warning`. Empty for a v1 answer,
    /// which carries no structured gaps.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence_gaps: Vec<EvidenceGap>,
}

/// One structured evidence gap of a `sykli-commit-status.v2` document, kept
/// apart from the display `warning`: the ratified safe identifiers only — a
/// full run ID, a record basename, a repo-relative path — never an absolute
/// private path.
#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub(crate) struct EvidenceGap {
    /// The ratified gap-code token (`unreadable_run`, `unreadable_receipt`,
    /// `unreadable_journal`, `unsupported_contract`, `evaluation_error`).
    pub code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The ratified scope token (`tree` or `clone-unknown`).
    pub scope: String,
    /// Whether the gap affects the current proof; when it does, the proof
    /// is `unknown` whatever the document's verdict says.
    pub affects_current: bool,
    /// sykli's path-free message for the gap.
    pub message: String,
}

/// The digest cursor, v2: the frontier of what a person was already shown.
/// `shown` holds the stable identities of the sessions already rendered;
/// `high_water` is the snapshot time they were proven against — never the
/// run's wall clock, which is what left activity falling between windows
/// (CUR-003). The cursor never moves backwards and never past the snapshot
/// it was proven against.
#[derive(Serialize, Deserialize)]
struct Cursor {
    schema: String,
    /// What was already shown: each session's stable identity, mapped to
    /// the activity time it was shown at. A session whose activity has
    /// advanced past that time is new and is shown again — deduplicating
    /// by identity alone would hide its later activity forever.
    #[serde(default)]
    shown: std::collections::BTreeMap<String, String>,
    high_water: String,
    /// The floor a legacy v1 import started from: the lookback overlap
    /// never reaches before it, so importing never replays what the
    /// migration promised not to replay.
    #[serde(default)]
    not_before: Option<String>,
}

/// The digest cursor, v3 (V-5): the frontier of what a person was already
/// shown, as the session-fact envelope ids of the heads shown — content
/// identities, not wall-clock guesses, so a session whose fact changed is
/// new and one whose fact is unchanged is not shown again. `not_before`
/// preserves the floor a legacy import started from (V-5), so importing
/// never replays what the migration promised not to replay.
#[derive(Serialize, Deserialize)]
struct CursorV3 {
    schema: String,
    /// The store the frontier belongs to: the session-fact store.
    store: String,
    /// What the cursor covers: the digest.
    subject: String,
    /// The envelope ids already shown.
    #[serde(default)]
    frontier: Vec<String>,
    /// The structured coverage of the read that wrote the cursor.
    coverage: serde_json::Value,
    /// The projector that wrote the cursor.
    projector_version: String,
    /// The floor a legacy import started from, preserved (V-5).
    #[serde(default)]
    not_before: Option<String>,
}

impl CursorV3 {
    /// The store and subject tokens a v3 cursor carries.
    const STORE: &'static str = "vessa/facts";
    const SUBJECT: &'static str = "digest";

    /// A v3 cursor over `frontier`, written by this vessa.
    fn new(
        frontier: Vec<String>,
        gaps: &[crate::envelope::Gap],
        not_before: Option<String>,
    ) -> Self {
        CursorV3 {
            schema: CURSOR_V3_SCHEMA.to_owned(),
            store: Self::STORE.to_owned(),
            subject: Self::SUBJECT.to_owned(),
            frontier,
            coverage: crate::envelope::coverage(gaps),
            projector_version: format!("vessa/{}", env!("CARGO_PKG_VERSION")),
            not_before,
        }
    }

    /// Read a v3 cursor back fail-closed (X-5): an unrecognized store or
    /// subject, an unreadable frontier id or coverage is an unreadable
    /// cursor, never a silently dropped field.
    fn validate(&self) -> Result<(), String> {
        if self.store != Self::STORE {
            return Err(format!("unrecognized cursor store {:?}", self.store));
        }
        if self.subject != Self::SUBJECT {
            return Err(format!("unrecognized cursor subject {:?}", self.subject));
        }
        for id in &self.frontier {
            if !crate::envelope::valid_id(id) {
                return Err(format!("a frontier entry {id:?} is not an envelope id"));
            }
        }
        valid_coverage(&self.coverage)
    }
}

/// What reading the cursor found. A corrupt or foreign-schema cursor is
/// unreadable, never absent: collapsing it into absent would silently
/// shrink the window to a day and say nothing (CUR-006).
enum CursorState {
    /// No cursor file: a first digest shows the first window.
    Absent,
    /// A v2 frontier.
    Current(Cursor),
    /// A v3 frontier of envelope ids (under the shadow gate only, V-5).
    CurrentV3(CursorV3),
    /// A v1 cursor, which held only a wall-clock time: it imports as a
    /// window start with an empty frontier, and its limitation is said —
    /// sessions before its time are not replayed, and a time that was the
    /// run's clock, not proven coverage, may have skipped some (CUR-005).
    Legacy(String),
    /// A v2 cursor read under the shadow gate: it imports as legacy with
    /// its frontier and its `not_before` floor preserved, said (V-5).
    LegacyV2(Cursor),
    /// The file exists but cannot be read as any cursor: said, exit 4,
    /// frozen.
    Unreadable(String),
}

/// Read the cursor, distinguishing absent from unreadable. The gate is a
/// probe a test cannot fake, so it is passed in (as digest_inner's are).
fn read_cursor_with_gate(dir: &Path, gate: bool) -> CursorState {
    let path = dir.join("digest.json");
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return CursorState::Absent,
        Err(error) => {
            return CursorState::Unreadable(format!("{}: {error}", path.display()));
        }
    };
    let value: serde_json::Value = match serde_json::from_str(&text) {
        Ok(value) => value,
        Err(error) => {
            return CursorState::Unreadable(format!("{}: {error}", path.display()));
        }
    };
    match value.get("schema").and_then(|schema| schema.as_str()) {
        Some(CURSOR_SCHEMA) => match serde_json::from_value::<Cursor>(value) {
            // V-5: under the gate a v2 cursor imports as legacy, its
            // frontier and floor preserved, said; without it, it is
            // current exactly as today (X-2).
            Ok(cursor) if gate => CursorState::LegacyV2(cursor),
            Ok(cursor) => CursorState::Current(cursor),
            Err(error) => CursorState::Unreadable(format!("{}: {error}", path.display())),
        },
        Some(CURSOR_V3_SCHEMA) if gate => match serde_json::from_value::<CursorV3>(value) {
            Ok(cursor) => match cursor.validate() {
                Ok(()) => CursorState::CurrentV3(cursor),
                Err(why) => CursorState::Unreadable(format!("{}: {why}", path.display())),
            },
            Err(error) => CursorState::Unreadable(format!("{}: {error}", path.display())),
        },
        Some(LEGACY_CURSOR_SCHEMA) => match value.get("at").and_then(|at| at.as_str()) {
            Some(at) => CursorState::Legacy(at.to_owned()),
            None => {
                CursorState::Unreadable(format!("{}: a v1 cursor without a time", path.display()))
            }
        },
        Some(other) => {
            CursorState::Unreadable(format!("{}: unknown schema {other:?}", path.display()))
        }
        None => CursorState::Unreadable(format!("{}: no schema", path.display())),
    }
}

/// `vessa collect`: gather the snapshot. One at a time; one started by
/// `digest` says nothing.
pub fn collect(paths: &[PathBuf], warnings: &[String], background: bool) -> Result<i32> {
    let Some(dir) = state_dir() else {
        anyhow::bail!("neither XDG_STATE_HOME nor HOME names a state directory");
    };
    std::fs::create_dir_all(&dir)?;
    let _lock = match Lock::take(&dir.join("collect.lock"), background)? {
        Some(lock) => lock,
        // Held by another collect; `Lock::take` said so unless this one is
        // the background one, which says nothing.
        None => return Ok(if background { 0 } else { 75 }),
    };
    let started = std::time::Instant::now();
    let report = match crate::import::read(paths) {
        Ok(report) => report,
        Err(error) => {
            // The old snapshot stays: a collect that cannot read keeps what
            // it held, as of then.
            eprintln!(
                "vessa collect: the sessions cannot be read: {}",
                clean(&format!("{error:#}"))
            );
            return Ok(4);
        }
    };
    let mut warnings = warnings.to_vec();
    warnings.extend(report.warnings);
    let Some(now) = line::now() else {
        // The clock is unavailable: no session can be placed in time, so the
        // collect says so and writes no snapshot, rather than panicking
        // (CUR-008). A digest that started it reports the refresh failed.
        if !background {
            eprintln!(
                "vessa collect: the system clock is unavailable, so no session can be placed in time; no snapshot was written"
            );
        }
        return Ok(4);
    };
    let mut sessions = Vec::new();
    let mut unplaced = 0;
    let mut dropped_older = 0;
    // The folders the snapshot's sessions worked in, an unplaced one's
    // included: the work is theirs, not every transcript's on disk.
    let mut folders: Vec<PathBuf> = Vec::new();
    let mut note = |family: &model::Family| {
        for session in std::iter::once(family.main).chain(family.subagents.iter().copied()) {
            let cwd = PathBuf::from(&session.cwd);
            if !cwd.as_os_str().is_empty() && !folders.contains(&cwd) {
                folders.push(cwd);
            }
        }
    };
    let mut families_withheld = 0;
    for family in model::families(&report.sessions) {
        if !std::iter::once(family.main)
            .chain(family.subagents.iter().copied())
            .all(crate::team::writable_id)
        {
            families_withheld += 1;
            continue;
        }
        let last_at = family.last_at().map(|at| at.to_rfc3339());
        let placed = last_at
            .clone()
            .or_else(|| family.main.started_at.clone())
            .and_then(|at| parse(&at));
        // Not placed in time, or older than the snapshot keeps: the first
        // is a gap the collect reports; the second is not news, but it is
        // counted, so the snapshot says what its coverage left out.
        match placed {
            None => {
                unplaced += 1;
                note(&family);
                continue;
            }
            Some(at) if now - at > KEPT => {
                dropped_older += 1;
                continue;
            }
            Some(_) => note(&family),
        }
        // The family's source hash (CL-02-V review): every member's
        // transcript hash combined, so the fact's source_sha256
        // substantiates all the activity it records — subagents' included.
        let source_sha256 = combined_source_hash(
            std::iter::once(family.main)
                .chain(family.subagents.iter().copied())
                .filter_map(|session| session.source_sha256.as_deref()),
        );
        sessions.push(SnapSession {
            agent: family.main.agent.clone(),
            id: family.main.id.clone(),
            key: format!("{}/{}", family.main.agent, family.main.id),
            started_at: family.main.started_at.clone(),
            last_at,
            subagents: family.subagents.len(),
            cwd: family.main.cwd.clone(),
            limitations: family.main.limitations.len().saturating_add(
                family
                    .subagents
                    .iter()
                    .map(|session| session.limitations.len())
                    .sum(),
            ),
            fact_id: None,
            coverage: None,
            source: family.main.source.clone(),
            source_sha256,
        });
    }
    if families_withheld > 0 {
        warnings.push(format!(
            "{} with an unsafe session id quarantined; no identity was formatted",
            crate::render::many(families_withheld, "session family"),
        ));
    }
    sessions.sort_by(|a, b| b.last_at.cmp(&a.last_at));
    // The work: the clones the snapshot's sessions ran in, each judged by
    // this machine's sykli (the repos part of the human view; a session's
    // folder is where it ran, resolved to its worktree and its clone's
    // common git folder by one `git rev-parse` each: the worktrees of one
    // clone are one repository). A session that cannot be placed in time
    // still names its repository.
    let mut clones: Vec<WorkClone> = Vec::new();
    let mut unread_folders: Vec<String> = Vec::new();
    // Under the shadow gate, each folder's clone is remembered so the
    // session that ran in it can have its fact written into that clone's
    // own common folder (V-3): the worktrees of one clone are one
    // repository.
    let mut folder_clones: Vec<(PathBuf, PathBuf, PathBuf)> = Vec::new();
    for cwd in &folders {
        // A folder that is gone or in no repository names none. git that
        // fails otherwise, or does not answer, leaves that folder's
        // repository unknown, said; the other folders are still asked.
        match std::fs::metadata(cwd) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => continue,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                unread_folders.push(format!("{} cannot be looked at: {error}", cwd.display()));
                continue;
            }
        }
        match git(
            cwd,
            &[
                "rev-parse",
                "--path-format=absolute",
                "--show-toplevel",
                "--git-common-dir",
            ],
        ) {
            Ok(Some(said)) => match said.lines().collect::<Vec<_>>()[..] {
                [root, common] if !root.is_empty() && !common.is_empty() => {
                    let (root, common) = (PathBuf::from(root), PathBuf::from(common));
                    folder_clones.push((cwd.clone(), root.clone(), common.clone()));
                    match clones.iter_mut().find(|clone| clone.common == common) {
                        Some(clone) if !clone.worktrees.contains(&root) => {
                            clone.worktrees.push(root)
                        }
                        Some(_) => {}
                        None => clones.push(WorkClone {
                            common,
                            worktrees: vec![root],
                        }),
                    }
                }
                _ => unread_folders.push(format!(
                    "git rev-parse in {} named no worktree and common folder",
                    cwd.display()
                )),
            },
            Ok(None) => {}
            // Every folder is asked: a failure, even git not starting, may
            // be that folder's alone.
            Err(why) => unread_folders.push(why),
        }
    }
    let work_unread = match unread_folders.len() {
        0 => None,
        1 => unread_folders.pop(),
        n => Some(format!(
            "{} (and {} more folders)",
            unread_folders[0],
            n - 1
        )),
    };
    // The GitHub owners of those repositories, as git itself reads each
    // clone's `origin` (one `git config` per repository: git's config
    // syntax is git's to parse).
    let mut owners: Vec<String> = Vec::new();
    let mut unread_owners: Vec<String> = Vec::new();
    // Where each clone is asked about, found once. A main worktree git
    // cannot answer for leaves that clone unjudged, said; its owner is
    // still read from a worktree a session ran in.
    let mut clones: Vec<(WorkClone, PathBuf, Option<String>)> = clones
        .into_iter()
        .map(|clone| match clone.root() {
            Ok(root) => (clone, root, None),
            Err(why) => {
                let root = clone.worktrees[0].clone();
                (clone, root, Some(why))
            }
        })
        .collect();
    let mut roots: Vec<PathBuf> = clones.iter().map(|(_, root, _)| root.clone()).collect();
    for root in &roots {
        match origin_url(root).and_then(|url| url.map(|url| github_owner(&url)).transpose()) {
            Ok(Some(Some(owner))) if !owners.contains(&owner) => owners.push(owner),
            Ok(_) => {}
            Err(why) => unread_owners.push(format!(
                "the GitHub owner of {} is unknown: {why}",
                root.display()
            )),
        }
    }
    roots.sort();
    clones.sort_by(|a, b| a.1.cmp(&b.1));
    owners.sort();
    let repos: Vec<RepoState> = clones
        .iter()
        .map(|(clone, root, unasked)| {
            let mut state = match unasked {
                None => repo_state(&clone.name(), root),
                Some(why) => RepoState {
                    traces: Vec::new(),
                    trace_warning: None,
                    name: clone.name(),
                    root: root.display().to_string(),
                    remote: None,
                    branch: None,
                    commit: None,
                    proof: "unknown".to_owned(),
                    reason: None,
                    ahead: None,
                    behind: None,
                    warning: Some(format!(
                        "its main worktree cannot be asked whether it is a checkout: {why}"
                    )),
                    evidence_gaps: Vec::new(),
                },
            };
            (state.traces, state.trace_warning) = crate::occurrence::traces(&clone.common);
            state
        })
        .collect();
    // The team's open work: one question to GitHub for all owners, the one
    // network use of a collect (Yair, 2026-12-02: vessa shows what
    // teammates are doing, as ohjaa's digest did until 2026-11-12).
    let team = Some(read_now(&owners, &unread_owners));
    // Waiting for the person: proposals in ohjaa's state, counted as ohjaa
    // lists them, nothing else read of them.
    let (waiting, unread) = match ohjaa_proposals() {
        Ok(dir) => count_proposals(&dir),
        Err(why) => (0, vec![why]),
    };
    let waiting_unread = (!unread.is_empty()).then(|| unread.join("; "));
    // CL-02-V (X-2, stage A shadow): under the default-off gate, each kept
    // session's fact envelope is written beside the snapshot, into the
    // common folder of the clone the session ran in (V-3), and the snapshot
    // is written as v5 with each session's fact id and structured coverage
    // (V-6). A fact that cannot be written is said and never fails the
    // collect (V-9); without the gate nothing here runs and the snapshot is
    // v4, byte-identical.
    let envelopes = crate::envelope::shadow_gate();
    if envelopes {
        emit_facts(&mut sessions, &folder_clones, &now);
    }
    let collected = Collected {
        schema: if envelopes {
            COLLECTED_V5_SCHEMA.to_owned()
        } else {
            COLLECTED_SCHEMA.to_owned()
        },
        at: now.to_rfc3339(),
        sessions,
        unplaced,
        dropped_older: Some(dropped_older),
        warnings,
        repos,
        work_unread,
        waiting,
        waiting_unread,
        now: team,
    };
    write(
        &dir.join("collected.json"),
        &serde_json::to_vec(&collected)?,
    )?;
    if !background {
        println!(
            "vessa: collected {} in {:.1}s; {}",
            crate::render::many(collected.sessions.len(), "session"),
            started.elapsed().as_secs_f64(),
            {
                let coverage = if collected.unplaced == 0 {
                    format!("the last {} days", KEPT.num_days())
                } else {
                    format!("{} more could not be placed in time", collected.unplaced)
                };
                if let Some(dropped) = collected.dropped_older.filter(|n| *n > 0) {
                    format!(
                        "{coverage}; {} older than that dropped",
                        crate::render::many(dropped, "session")
                    )
                } else {
                    coverage
                }
            }
        );
        for warning in &collected.warnings {
            eprintln!("vessa: {}", clean(warning));
        }
    }
    let gaps = not_read(&collected, collected.sessions.iter());
    if !background && !gaps.is_empty() {
        for repo in &collected.repos {
            for why in repo.warning.iter().chain(&repo.trace_warning) {
                eprintln!("vessa: {}: {}", clean(&repo.name), clean(why));
            }
        }
        if let Some(why) = collected.now.as_ref().and_then(|now| now.warning.as_ref()) {
            eprintln!("vessa: GitHub: {}", clean(why));
        }
        if let Some(why) = &collected.waiting_unread {
            eprintln!("vessa: ohjaa's proposals: {}", clean(why));
        }
        eprintln!("vessa: not all read: {}", clean(&gaps));
    }
    Ok(if gaps.is_empty() { 0 } else { 4 })
}

/// The family's combined source hash (CL-02-V review): a single member's
/// hash is used AS IS — it already is the digest of the source bytes the
/// session-fact contract promises, never re-hashed as text; several members'
/// hashes are combined (sorted, concatenated, digested) so the fact
/// substantiates all the activity it records; no hashed member → None.
/// Members read without a hash (a shared store) contribute nothing.
fn combined_source_hash<'a>(hashes: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut hashes: Vec<&str> = hashes.collect();
    hashes.sort_unstable();
    match hashes.len() {
        0 => None,
        1 => Some(hashes[0].to_owned()),
        _ => Some(crate::envelope::content_digest(hashes.concat().as_bytes())),
    }
}

/// CL-02-V stage-A shadow emission (X-2): under the gate, write each kept
/// session's `vessa-session-fact.v1` envelope into the common folder of the
/// clone the session ran in (V-3), and record the fact id and the
/// structured coverage on the snapshot's session (V-6). A fact that cannot
/// be written is said on stderr and in the session's structured coverage,
/// and never fails the collect or freezes the digest cursor (V-9): the
/// shadow emission is not a read failure. An unchanged session keeps its
/// head fact's id — `same_fact` sets aside `recorded_at` (adapter metadata,
/// ARC-003) — so a collect that changed nothing writes nothing new and the
/// cursor's id-based dedup holds (V-5); a changed session writes a new fact
/// linking the old head in `previous` (the per-subject DAG). An opencode
/// session's source is the shared SQLite store, not its own transcript, so
/// no fact is hashed from it, said. A session placed in no repository gets
/// no fact, said on stderr.
fn emit_facts(
    sessions: &mut [SnapSession],
    folder_clones: &[(PathBuf, PathBuf, PathBuf)],
    now: &chrono::DateTime<chrono::Utc>,
) {
    let recorded_at = now.format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let mut no_repository = 0usize;
    let mut no_transcript = 0usize;
    for session in sessions.iter_mut() {
        // An opencode session's source is the whole SQLite store, shared by
        // every session: hashing it would bind unrelated sessions' bytes to
        // this fact and miss uncheckpointed WAL changes. No fact is hashed
        // from it; said once below.
        if session.agent == "opencode" {
            no_transcript += 1;
            continue;
        }
        let clone = folder_clones
            .iter()
            .find(|(cwd, _, _)| cwd.as_path() == Path::new(&session.cwd));
        let Some((root, common)) = clone.map(|(_, root, common)| (root, common)) else {
            no_repository += 1;
            continue;
        };
        // The session's read coverage, structured (V-7): a session read
        // only in part is partial, said with the ratified token, never
        // silently complete.
        let gaps: Vec<crate::envelope::Gap> = if session.limitations > 0 {
            crate::envelope::Gap::new(
                crate::envelope::gap_code::UNREADABLE_SOURCE,
                "session",
                Some(&session.key),
            )
            .into_iter()
            .collect()
        } else {
            Vec::new()
        };
        let written = (|| -> Result<String, String> {
            // The source hash binds to the bytes the session was parsed
            // from (model::Session's, taken at parse time); only a session
            // whose reader took none falls back to hashing the file now.
            let source_sha256 = match &session.source_sha256 {
                Some(hash) => hash.clone(),
                None => {
                    let source = std::fs::read(&session.source).map_err(|error| {
                        format!("the source transcript cannot be read: {error}")
                    })?;
                    crate::envelope::content_digest(&source)
                }
            };
            // The repository identity hash (V-2): the clone's origin URL
            // when git reads one — the identity two clones of one
            // repository share — else the common folder's own path; only
            // the hash ever leaves this machine.
            let identity = match origin_url(root) {
                Ok(Some(url)) => url,
                _ => common.display().to_string(),
            };
            let repo_sha256 = crate::envelope::content_digest(identity.as_bytes());
            // The head fact of this session, if one exists: an unchanged
            // session keeps its id, a changed one links it in `previous`.
            let head = crate::facts::read_head_fact(common, &session.agent, &session.id)?;
            let previous: Vec<String> = head
                .as_ref()
                .map(|(id, _)| vec![id.clone()])
                .unwrap_or_default();
            // observed_at is when the source fact was observed — the
            // session's own activity time, never the collect's clock.
            let observed_at = session
                .last_at
                .as_deref()
                .or(session.started_at.as_deref())
                .unwrap_or(&recorded_at)
                .to_owned();
            let input = crate::facts::FactInput {
                agent: &session.agent,
                session_id: &session.id,
                source_sha256: &source_sha256,
                first_at: session.started_at.as_deref(),
                last_at: session.last_at.as_deref(),
                placement_class: crate::facts::PlacementClass::Folder,
                repo_sha256: &repo_sha256,
                gaps: gaps.clone(),
                previous,
                observed_at: &observed_at,
                recorded_at: &recorded_at,
            };
            let (value, bytes) = crate::facts::fact_envelope(&input)?;
            let id = value["id"]
                .as_str()
                .ok_or_else(|| "the fact carries no id".to_owned())?
                .to_owned();
            if let Some((head_id, head_value)) = &head {
                if crate::facts::same_fact(head_value, &value) {
                    // Unchanged: the head already records this fact.
                    return Ok(head_id.clone());
                }
            }
            crate::facts::write_fact(common, &id, &bytes)?;
            crate::facts::index_fact(common, &session.agent, &session.id, &bytes)?;
            Ok(id)
        })();
        match written {
            Ok(id) => {
                session.coverage = Some(crate::envelope::coverage(&gaps));
                session.fact_id = Some(id);
            }
            Err(why) => {
                // Said on stderr and in the session's structured coverage,
                // never silent and never fatal to the collect or the
                // cursor (V-9): the session keeps its place in the snapshot
                // without a fact id.
                eprintln!(
                    "vessa: no session fact written for {}: {}",
                    clean(&session.key),
                    clean(&why)
                );
                let gap = crate::envelope::Gap::new(
                    crate::envelope::gap_code::UNREADABLE_FACT,
                    "fact-store",
                    Some(&session.key),
                );
                session.coverage = Some(crate::envelope::coverage(
                    &gap.into_iter().collect::<Vec<_>>(),
                ));
            }
        }
    }
    if no_repository > 0 {
        eprintln!(
            "vessa: {} placed in no repository; no session fact was written for {} (V-3)",
            crate::render::many(no_repository, "session"),
            if no_repository == 1 { "it" } else { "them" },
        );
    }
    if no_transcript > 0 {
        eprintln!(
            "vessa: {} whose source is a shared store, not its own transcript; no session fact was hashed from it",
            crate::render::many(no_transcript, "opencode session"),
        );
    }
}

/// What a snapshot could not read, said as one phrase, empty when it read
/// everything: `sessions` read only in part (their limitations), those no
/// record places in time, the sources' warnings, and the repositories no
/// sykli judged. Every gap counts towards exit 4; each is named where it can
/// be looked into.
fn not_read<'a>(collected: &Collected, sessions: impl Iterator<Item = &'a SnapSession>) -> String {
    let many = crate::render::many;
    let mut of_sessions = Vec::new();
    let limited = sessions.filter(|session| session.limitations > 0).count();
    if limited > 0 {
        of_sessions.push(format!("{} with limitations", many(limited, "session")));
    }
    if collected.unplaced > 0 {
        of_sessions.push(format!(
            "{} not placed in time",
            many(collected.unplaced, "session")
        ));
    }
    if !collected.warnings.is_empty() {
        of_sessions.push(many(collected.warnings.len(), "source warning"));
    }
    let mut said = Vec::new();
    if let Some(why) = &collected.work_unread {
        said.push(format!("the work unknown: {why}"));
    }
    if !of_sessions.is_empty() {
        said.push(format!(
            "{} (vessa sessions says more)",
            of_sessions.join(", ")
        ));
    }
    if collected
        .repos
        .iter()
        .any(|repo| repo.trace_warning.is_some())
    {
        said.push("incomplete traces (see the work)".to_owned());
    }
    let unjudged = collected
        .repos
        .iter()
        .filter(|repo| repo.warning.is_some())
        .count();
    if unjudged > 0 {
        said.push(format!(
            "{} not judged (see the work)",
            if unjudged == 1 {
                "1 repository".to_owned()
            } else {
                format!("{unjudged} repositories")
            }
        ));
    }
    // Proposal files not all read: what waits is a floor.
    if let Some(why) = &collected.waiting_unread {
        said.push(format!("proposals not all read: {why}"));
    }
    // GitHub not read, or never asked by the vessa that wrote the snapshot.
    if collected
        .now
        .as_ref()
        .is_none_or(|now| now.warning.is_some())
    {
        said.push("GitHub not read (see now)".to_owned());
    }
    said.join("; ")
}

/// `vessa digest`: what happened since the person last looked.
pub fn digest(paths: &[PathBuf], since: Option<&str>, no_collect: bool, json: bool) -> Result<i32> {
    let Some(dir) = state_dir() else {
        anyhow::bail!("neither XDG_STATE_HOME nor HOME names a state directory");
    };
    // The probes a test cannot fake are passed in: whether stdout is a
    // terminal, whether a person (not an agent's shell) is watching, the
    // clock, and the writer the digest renders to.
    let tty = std::io::stdout().is_terminal();
    let watching = line::person_watching(|name| std::env::var_os(name));
    let mut out = std::io::stdout().lock();
    digest_inner(
        &dir,
        paths,
        since,
        no_collect,
        json,
        tty,
        watching,
        crate::envelope::shadow_gate(),
        line::now(),
        &mut out,
    )
}

/// The digest, with its environment probed by the caller: `tty` and
/// `watching` decide whether the frontier may advance, `now` is the one
/// clock reading the whole run reasons from (CUR-003), `envelopes` is the
/// shadow gate (X-2) the snapshot's version negotiation follows, and `out`
/// is what the render writes to — a render that fails leaves the cursor
/// where it was (CUR-004).
#[allow(clippy::too_many_arguments)]
fn digest_inner(
    dir: &Path,
    paths: &[PathBuf],
    since: Option<&str>,
    no_collect: bool,
    json: bool,
    tty: bool,
    watching: bool,
    envelopes: bool,
    now: Option<chrono::DateTime<chrono::Utc>>,
    out: &mut dyn std::io::Write,
) -> Result<i32> {
    let Some(now) = now else {
        // The clock is unavailable: no window can be placed in time, so the
        // digest says so and moves nothing, rather than panicking (CUR-008).
        if json {
            let record = serde_json::json!({
                "schema": "vessa-digest.v2",
                "collected": false,
                "clock_unavailable": true,
            });
            write_json_digest(out, &record)
                .map_err(|error| anyhow!("the digest could not be written ({error})"))?;
        } else {
            out.write_all(
                b"vessa digest: the system clock is unavailable, so nothing can be placed in time; the cursor did not move\n",
            )
            .and_then(|()| out.flush())
            .map_err(|error| anyhow!("the digest could not be written ({error})"))?;
        }
        return Ok(4);
    };
    // Review finding (look): two terminal digests advancing at once could
    // overwrite each other's frontiers — atomic publication protects the
    // file, not the read-modify-write sequence. The advancing path holds a
    // lock from before the cursor is read until after it is written; a
    // digest that cannot take it renders but moves nothing, and says so.
    let advancing_path = since.is_none() && tty && watching && !json;
    #[cfg(unix)]
    let (cursor_lock, cursor_lock_note): (Option<Lock>, Option<String>) = if advancing_path {
        // The state directory may not exist yet on a fresh installation;
        // the lock's file is created inside it, so the directory is made
        // first — the advancing path is a person catching up, and a collect
        // would create it anyway.
        match std::fs::create_dir_all(dir) {
            Err(error) => (
                None,
                Some(format!(
                    "the state directory cannot be made ({error:#}); this digest moved nothing"
                )),
            ),
            Ok(()) => match Lock::take(&dir.join("digest.lock"), true) {
                Ok(Some(lock)) => (Some(lock), None),
                Ok(None) => (
                    None,
                    Some("another digest holds the cursor lock; this one moved nothing".to_owned()),
                ),
                Err(error) => (
                    None,
                    Some(format!(
                        "the cursor lock cannot be taken ({error:#}); this digest moved nothing"
                    )),
                ),
            },
        }
    } else {
        (None, None)
    };
    #[cfg(not(unix))]
    let (cursor_lock, cursor_lock_note): (Option<Lock>, Option<String>) = if advancing_path {
        (
            None,
            Some(
                "the cursor lock is unsupported on this platform; this digest moved nothing"
                    .to_owned(),
            ),
        )
    } else {
        (None, None)
    };
    // What became of a collect this digest started, when its snapshot did
    // not come: none when it came or none was started.
    let mut unfinished: Option<Unfinished> = None;
    let mut collected = read_with_gate(dir, envelopes);
    // An unreadable snapshot is never overwritten by an automatic collect:
    // that would silently heal over evidence the digest promised to report
    // (CUR-006). It is said below; a person runs `vessa collect` or removes
    // the file.
    let snapshot_unreadable = matches!(collected, SnapshotState::Unreadable(_));
    if !no_collect
        && !snapshot_unreadable
        && collected.at().is_none_or(|at| {
            now - parse(at).unwrap_or(now) > chrono::TimeDelta::seconds(COLLECTS_AFTER_SECS)
        })
    {
        let before = collected.at().map(str::to_owned);
        let mut started = start_collect(paths);
        let deadline = std::time::Instant::now() + WAITS;
        loop {
            collected = read_with_gate(dir, envelopes);
            if collected.at().map(str::to_owned) != before {
                break;
            }
            let ended = match &mut started {
                Err(why) => {
                    unfinished = Some(Unfinished::NotStarted(why.clone()));
                    break;
                }
                Ok(child) => matches!(child.try_wait(), Ok(Some(_))),
            };
            // It ended: a snapshot it wrote just before is read once more;
            // else it ended without one.
            if ended {
                collected = read_with_gate(dir, envelopes);
                if collected.at().map(str::to_owned) == before {
                    unfinished = Some(Unfinished::Ended);
                }
                break;
            }
            if std::time::Instant::now() >= deadline {
                unfinished = Some(Unfinished::Running);
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    // Still running when the digest stopped waiting: what is shown is older
    // than what is coming, and no failure. One that ended without a
    // snapshot, or could not start, is a refresh that failed: a gap.
    let pending = matches!(unfinished, Some(Unfinished::Running));
    let refresh_failed = unfinished
        .as_ref()
        .is_some_and(|unfinished| !matches!(unfinished, Unfinished::Running));
    let (collected, legacy_snapshot) = match collected {
        SnapshotState::Current(collected, legacy) => (collected, legacy),
        SnapshotState::Absent => {
            // Written through an explicit writer, as every render is: a
            // failure is said, never a panic (D-16).
            if json {
                let record = serde_json::json!({
                    "schema": "vessa-digest.v2",
                    "collected": false,
                    "collect_pending": pending,
                    "collect_unfinished": unfinished.as_ref().map(Unfinished::said),
                });
                write_json_digest(out, &record)
                    .map_err(|error| anyhow!("the digest could not be written ({error})"))?;
            } else {
                let mut line =
                    "vessa digest: nothing was collected yet; run vessa collect\n".to_owned();
                if let Some(unfinished) = &unfinished {
                    line.push_str(&clean(&unfinished.said()));
                    line.push('\n');
                }
                out.write_all(line.as_bytes())
                    .and_then(|()| out.flush())
                    .map_err(|error| anyhow!("the digest could not be written ({error})"))?;
            }
            return Ok(4);
        }
        SnapshotState::Unreadable(why) => {
            // CUR-006: a snapshot that exists but cannot be read is
            // unreadable, never "nothing collected".
            if json {
                let record = serde_json::json!({
                    "schema": "vessa-digest.v2",
                    "collected": false,
                    "snapshot_unreadable": why,
                    "collect_pending": pending,
                    "collect_unfinished": unfinished.as_ref().map(Unfinished::said),
                });
                write_json_digest(out, &record)
                    .map_err(|error| anyhow!("the digest could not be written ({error})"))?;
            } else {
                let mut line = format!(
                    "vessa digest: the snapshot is unreadable ({}); run vessa collect to write a fresh one\n",
                    clean(&why)
                );
                if let Some(unfinished) = &unfinished {
                    line.push_str(&clean(&unfinished.said()));
                    line.push('\n');
                }
                out.write_all(line.as_bytes())
                    .and_then(|()| out.flush())
                    .map_err(|error| anyhow!("the digest could not be written ({error})"))?;
            }
            return Ok(4);
        }
    };
    // The window: a question asked with --since, or catch-up from the
    // cursor's frontier, or the first day. A question reads no cursor and
    // moves none; catch-up reads the frontier of what was already shown.
    let mut cursor_gap: Option<String> = None;
    let mut legacy_import: Option<String> = None;
    let mut legacy_note: Option<String> = None;
    // The frontier: identity -> the activity time it was shown at.
    let mut frontier: std::collections::BTreeMap<String, chrono::DateTime<chrono::Utc>> =
        std::collections::BTreeMap::new();
    // A v3 cursor's frontier: the envelope ids already shown (V-5).
    let mut v3_frontier: Option<std::collections::BTreeSet<String>> = None;
    let mut high_water: Option<chrono::DateTime<chrono::Utc>> = None;
    let mut not_before: Option<String> = None;
    let as_of = match parse(&collected.at) {
        Some(as_of) => as_of,
        None => {
            cursor_gap = Some(
                "the snapshot's time is unreadable; the run's clock is used instead, and the cursor is frozen"
                    .to_owned(),
            );
            now
        }
    };
    let cursor_state = read_cursor_with_gate(dir, envelopes);
    let from = match since.map(crate::since).transpose()? {
        Some(from) => from.with_timezone(&chrono::Utc),
        None => match cursor_state {
            CursorState::Absent => now - FIRST_WINDOW,
            CursorState::CurrentV3(cursor) => {
                not_before = cursor.not_before.clone();
                v3_frontier = Some(cursor.frontier.into_iter().collect());
                // Id-based dedup needs no lookback overlap: a session whose
                // fact changed has a new envelope id and is new; the window
                // is the snapshot's own kept coverage. The lookback never
                // reaches before a legacy import's floor, so the migration
                // replays nothing it promised not to (V-5).
                let window = as_of - KEPT;
                match &not_before {
                    Some(floor) => match parse(floor) {
                        // A floor after the snapshot's time is inconsistent
                        // state, not a window: said and frozen, never
                        // silently excluding new activity.
                        Some(floor) if floor > as_of => {
                            cursor_gap = Some(
                                "the cursor's import floor is after the snapshot's time; the cursor is inconsistent and frozen"
                                    .to_owned(),
                            );
                            window
                        }
                        Some(floor) => window.max(floor),
                        None => {
                            cursor_gap = Some(
                                "the cursor's import floor is unreadable; the cursor is frozen"
                                    .to_owned(),
                            );
                            window
                        }
                    },
                    None => window,
                }
            }
            CursorState::Current(cursor) => v2_window(
                &cursor,
                now,
                &mut frontier,
                &mut high_water,
                &mut not_before,
                &mut cursor_gap,
            ),
            // V-5: under the gate a v2 cursor imports as legacy — the same
            // window, its frontier and not_before floor preserved — said.
            CursorState::LegacyV2(cursor) => {
                legacy_import = Some(cursor.high_water.clone());
                legacy_note = Some(format!(
                    "cursor imported from {CURSOR_SCHEMA} under the shadow gate: its shown frontier and not_before floor are preserved, and the next complete digest writes a {CURSOR_V3_SCHEMA} frontier of envelope ids (V-5)"
                ));
                v2_window(
                    &cursor,
                    now,
                    &mut frontier,
                    &mut high_water,
                    &mut not_before,
                    &mut cursor_gap,
                )
            }
            CursorState::Legacy(at) => match parse(&at) {
                Some(at) => {
                    legacy_import = Some(at.to_rfc3339());
                    legacy_note = Some(format!(
                        "cursor imported from {LEGACY_CURSOR_SCHEMA}: sessions before {} are not replayed, and sessions no record places in time are never covered",
                        at.to_rfc3339()
                    ));
                    not_before = Some(at.to_rfc3339());
                    high_water = Some(at);
                    at
                }
                None => {
                    cursor_gap = Some(
                        "the legacy cursor's time is unreadable; the first window is shown instead, and the cursor is frozen"
                            .to_owned(),
                    );
                    now - FIRST_WINDOW
                }
            },
            CursorState::Unreadable(why) => {
                cursor_gap = Some(format!(
                    "the cursor is unreadable ({why}); the first window is shown instead, and the cursor is frozen"
                ));
                now - FIRST_WINDOW
            }
        },
    };
    // A cursor ahead of the snapshot has proven more than the snapshot
    // holds: say the gap and freeze — never rewind the cursor blindly, and
    // never preserve the gap silently (CUR-005). Because this is a gap, the
    // frontier does not advance below.
    if let Some(high_water) = high_water {
        if high_water > as_of {
            cursor_gap = Some(format!(
                "the cursor ({}) is ahead of the snapshot ({}); nothing new is shown until a fresh collect passes it, and the cursor is frozen — run vessa collect, or remove {} to start over",
                high_water.to_rfc3339(),
                collected.at,
                dir.join("digest.json").display()
            ));
        }
    }
    // The sessions in the window, each with its time. Catch-up skips what
    // the frontier already showed — the overlap a wall-clock cursor
    // duplicated (CUR-001, CUR-002); a question shows the whole window.
    let in_window: Vec<(&SnapSession, chrono::DateTime<chrono::Utc>)> = collected
        .sessions
        .iter()
        .filter_map(|session| time_of(session).map(|at| (session, at)))
        .filter(|(_, at)| *at >= from && *at <= as_of + LIVE_WITHIN)
        .collect();
    // Covered: the frontier showed this session at an activity time at
    // least as late as its now. Activity advanced past that is new. Under
    // a v3 cursor (V-5) coverage is by envelope id instead: a session whose
    // fact changed has a new id and is new, one whose fact is unchanged is
    // not shown again; a session with no fact id cannot be deduplicated and
    // is shown, said below.
    let covered = |session: &SnapSession, at: chrono::DateTime<chrono::Utc>| match &v3_frontier {
        Some(ids) => session.fact_id.as_ref().is_some_and(|id| ids.contains(id)),
        None => frontier
            .get(session.key())
            .is_some_and(|shown_at| *shown_at >= at),
    };
    let already_shown = if since.is_none() {
        in_window
            .iter()
            .filter(|(session, at)| covered(session, *at))
            .count()
    } else {
        0
    };
    let candidates: Vec<(&SnapSession, chrono::DateTime<chrono::Utc>)> = in_window
        .iter()
        .copied()
        .filter(|(session, at)| since.is_some() || !covered(session, *at))
        .collect();
    // Under a v3 cursor, a session with no fact id cannot be deduplicated:
    // it is shown, and said, never silently skipped or silently repeated.
    let v3_undedupable = if v3_frontier.is_some() && since.is_none() {
        candidates
            .iter()
            .filter(|(session, _)| session.fact_id.is_none())
            .count()
    } else {
        0
    };
    // A session that first appears with activity before the window (beyond
    // the lookback) would otherwise be skipped forever: said, never silent.
    let earlier_unshown = if since.is_none() && high_water.is_some() {
        collected
            .sessions
            .iter()
            .filter(|session| time_of(session).is_some_and(|at| at < from && !covered(session, at)))
            .count()
    } else {
        0
    };
    let live: Vec<&SnapSession> = collected
        .sessions
        .iter()
        .filter(|session| {
            session
                .last_at
                .as_deref()
                .and_then(parse)
                .is_some_and(|at| as_of - at <= LIVE_WITHIN && at >= from)
        })
        .collect();
    let mut text = String::new();
    let mut day = String::new();
    for (session, at) in candidates.iter().rev() {
        let this_day = at.date_naive().to_string();
        if this_day != day {
            day = this_day;
            text.push_str(&format!("\n{day}\n"));
        }
        let when = at.format("%H:%M");
        // Redaction judges the whole cwd before its display component is cut;
        // the retained component is then visibly escaped without loss.
        let where_ = crate::scrub::file_name_for_terminal(&session.cwd);
        let subagents = match session.subagents {
            0 => String::new(),
            n => format!("  ({})", crate::render::many(n, "subagent")),
        };
        text.push_str(&format!(
            "  {when}  {}  {where_}{subagents}\n",
            clean(&session.agent)
        ));
    }
    // Nothing new is said as that, never as an empty all-clear; a legacy
    // cursor's import says what it cannot replay.
    if since.is_none() && candidates.is_empty() && already_shown > 0 {
        text.push_str(&format!(
            "\nno new sessions: {} already shown by the last digest\n",
            crate::render::many(already_shown, "session")
        ));
    }
    if let Some(note) = &legacy_note {
        text.push_str(&format!("\n{note}\n"));
    }
    if let Some(schema) = legacy_snapshot {
        // Text mode shows the count of source warnings, not their text, so
        // the legacy snapshot's limitation is said as its own line.
        text.push_str(&format!("\n{}\n", legacy_snapshot_note(schema)));
    }
    if earlier_unshown > 0 {
        text.push_str(&format!(
            "\n{} with activity before this window were not shown before; `vessa sessions` lists them\n",
            crate::render::many(earlier_unshown, "session")
        ));
    }
    if v3_undedupable > 0 {
        text.push_str(&format!(
            "\n{} carried no session-fact id, so the frontier cannot deduplicate them; they are shown each digest\n",
            crate::render::many(v3_undedupable, "session")
        ));
    }
    if let Some(note) = &cursor_lock_note {
        text.push_str(&format!("\n{note}\n"));
    }
    // Raw agent names are evidence and JSON data. Only the text projection
    // below redacts and escapes them; distinct raw identities are not merged.
    let mut by_agent = std::collections::BTreeMap::<String, usize>::new();
    for (session, _) in &candidates {
        *by_agent.entry(session.agent.clone()).or_default() += 1;
    }
    if !by_agent.is_empty() {
        let parts = by_agent
            .iter()
            .map(|(agent, n)| format!("{}: {}", clean(agent), crate::render::many(*n, "session")))
            .collect::<Vec<_>>();
        text.push_str(&format!("by agent: {}\n", parts.join(" · ")));
    }
    if !live.is_empty() {
        let agents: Vec<String> = live.iter().map(|s| clean(&s.agent)).collect();
        text.push_str(&format!(
            "\nlive on this machine: {} ({})\n",
            crate::render::many(live.len(), "session"),
            agents.join(", ")
        ));
    }
    // The team's open work, on any machine, as GitHub said at collect time.
    match &collected.now {
        Some(team) => text.push_str(&now_text(team, as_of)),
        None => text.push_str(
            "\nnow on GitHub: not asked (this snapshot is from a vessa that did not ask; vessa collect asks)\n",
        ),
    }
    // The work: the repositories the sessions ran in, each judged by sykli.
    // Said whatever the snapshot holds, however old — a collect refreshes it.
    if let Some(why) = &collected.work_unread {
        text.push_str(&format!("\nthe work: unknown ({})\n", clean(why)));
    }
    if !collected.repos.is_empty() {
        text.push_str("\nthe work (each remote's default branch, as this clone last fetched it)\n");
        for repo in &collected.repos {
            text.push_str(&format!("  {}\n", work_line(repo)));
            for trace in &repo.traces {
                let line = format!(
                    "    trace: {} -> run {} ({}) -> {} {} at {}",
                    trace.start, trace.run, trace.outcome, trace.agent, trace.session, trace.commit
                );
                text.push_str(&clean(&line));
                text.push('\n');
            }
            if let Some(why) = &repo.trace_warning {
                text.push_str(&format!("    {}\n", clean(why)));
            }
        }
    }
    // Not all read, what was counted is a floor: said as one.
    match (&collected.waiting_unread, collected.waiting) {
        (None, 0) => {}
        (None, waiting) => text.push_str(&format!(
            "\nwaiting for you: {} in ohjaa (`ohjaa review`)\n",
            crate::render::many(waiting, "proposal file")
        )),
        (Some(why), waiting) => text.push_str(&format!(
            "\nwaiting for you: at least {} in ohjaa (`ohjaa review`); not all read: {}\n",
            crate::render::many(waiting, "proposal file"),
            clean(why)
        )),
    }
    // The window's sessions read only in part are gaps too, as they are in
    // `vessa sessions` and the line.
    // Gaps are accounted over the whole window, not only what is new: a
    // session already shown that has become partially readable is still
    // incomplete evidence, and the digest must not exit 0 over it.
    let mut gaps = not_read(&collected, in_window.iter().map(|(session, _)| *session));
    if refresh_failed {
        let failed = "no fresh snapshot (said below)";
        gaps = if gaps.is_empty() {
            failed.to_owned()
        } else {
            format!("{failed}; {gaps}")
        };
    }
    // A cursor or snapshot anomaly is a gap like any other: said, exit 4,
    // and — because the frontier advances only over an empty gaps — frozen.
    if let Some(cursor_gap) = &cursor_gap {
        gaps = if gaps.is_empty() {
            cursor_gap.clone()
        } else {
            format!("{cursor_gap}; {gaps}")
        };
    }
    if !gaps.is_empty() {
        text.push_str(&format!("\nnot all read: {}\n", clean(&gaps)));
    }
    // How old the snapshot is, in whole seconds, by the clock read now,
    // after any wait: its collect may have begun after `now` and written
    // during it, so this reading is fresh, not the run's first. Unknown
    // when its time cannot be read or the clock is unavailable; below zero
    // only when the clock went back.
    let age =
        parse(&collected.at).and_then(|at| line::now().map(|fresh| (fresh - at).num_seconds()));
    if let Some(unfinished) = &unfinished {
        text.push_str(&format!(
            "\n{}; this snapshot is from {}\n",
            clean(&unfinished.said()),
            age.map_or_else(
                || "an unknown time".to_owned(),
                |age| format!("{} ago", self::age(chrono::TimeDelta::seconds(age)))
            )
        ));
    }
    let record = serde_json::json!({
        "schema": "vessa-digest.v2",
        "since": from.to_rfc3339(),
        "collected_at": collected.at,
        "snapshot_age_seconds": age,
        "collect_pending": pending,
        "collect_unfinished": unfinished.as_ref().map(Unfinished::said),
        "already_shown": already_shown,
        "earlier_unshown": earlier_unshown,
        "dropped_older": collected.dropped_older,
        "cursor_import": legacy_import,
        "cursor_gap": cursor_gap.as_deref(),
        "gaps": gaps.as_str(),
        "sessions": candidates.iter().map(|(session, _)| serde_json::json!({
            "agent": session.agent, "id": session.id, "key": session.key,
            "started_at": session.started_at, "last_at": session.last_at,
            "subagents": session.subagents,
            "cwd": session.cwd, "limitations": session.limitations,
        })).collect::<Vec<_>>(),
        "by_agent": by_agent.iter().map(|(agent, sessions)| serde_json::json!({
            "agent": agent, "sessions": sessions,
        })).collect::<Vec<_>>(),
        "live": live.iter().map(|session| session.agent.clone()).collect::<Vec<_>>(),
        "warnings": collected.warnings,
        "unplaced": collected.unplaced,
        "repos": collected.repos,
        "work_unread": collected.work_unread,
        "waiting": collected.waiting,
        "waiting_unread": collected.waiting_unread,
        "now": collected.now,
    });
    if json {
        // This record is data for declared machine consumers, including
        // Toimija. JSON encoding preserves the exact evidence strings; raw
        // JSON is not terminal-safe text and is not recursively rewritten.
        // Written through an explicit writer: a failed render is said,
        // never a panic (D-16).
        write_json_digest(out, &record)
            .map_err(|error| anyhow!("the digest could not be written ({error})"))?;
        return Ok(if gaps.is_empty() { 0 } else { 4 });
    }
    // The frontier moves only when a person at a terminal catches up, not
    // for a question asked with --since, and not in an agent's shell — and
    // only over a complete digest, after the text actually reached the
    // terminal: emit_text_digest writes the cursor after the render, so a
    // render failure is said and leaves the cursor where it was (WP-07B,
    // LOCK-004, CUR-004). A partial digest or a cursor or snapshot anomaly
    // moves nothing (CUR-003..CUR-006), and the high-water mark is the
    // snapshot's time, never the run's clock, so no activity falls between
    // windows and the cursor never moves backwards (CUR-003).
    let cursor = (since.is_none() && tty && watching && gaps.is_empty() && cursor_lock.is_some())
        .then(|| {
            // The frontier keeps only the identities this snapshot holds: a
            // session that aged out can never be a candidate again, and the
            // set stays bounded by the snapshot's own coverage.
            let held: std::collections::HashSet<&str> = collected
                .sessions
                .iter()
                .map(|session| session.key())
                .collect();
            if envelopes {
                // V-5: under the gate the cursor is written as v3, its
                // frontier the envelope ids of the facts shown. What a v2
                // cursor had shown (an import's frontier) is preserved
                // through the sessions' current fact ids; a session with no
                // fact id cannot enter the frontier and is said above.
                let held_ids: std::collections::HashMap<&str, &str> = collected
                    .sessions
                    .iter()
                    .filter_map(|session| session.fact_id.as_deref().map(|id| (session.key(), id)))
                    .collect();
                let mut ids: std::collections::BTreeSet<String> = match &v3_frontier {
                    Some(old) => old
                        .iter()
                        .filter(|id| held_ids.values().any(|held| held == *id))
                        .cloned()
                        .collect(),
                    None => frontier
                        .keys()
                        .filter(|key| held.contains(key.as_str()))
                        .filter_map(|key| held_ids.get(key.as_str()))
                        .map(|id| id.to_string())
                        .collect(),
                };
                for (session, _) in &candidates {
                    if let Some(id) = &session.fact_id {
                        ids.insert(id.clone());
                    }
                }
                serde_json::to_vec(&CursorV3::new(
                    ids.into_iter().collect(),
                    &[],
                    not_before.clone(),
                ))
            } else {
                let mut shown: std::collections::BTreeMap<String, String> = frontier
                    .iter()
                    .filter(|(key, _)| held.contains(key.as_str()))
                    .map(|(key, at)| (key.clone(), at.to_rfc3339()))
                    .collect();
                for (session, at) in &candidates {
                    // Candidates are exactly what the frontier had not shown at
                    // this activity time, so this time is the later one.
                    shown.insert(session.key().to_owned(), at.to_rfc3339());
                }
                serde_json::to_vec(&Cursor {
                    schema: CURSOR_SCHEMA.to_owned(),
                    shown,
                    high_water: as_of.to_rfc3339(),
                    not_before: not_before.clone(),
                })
            }
        })
        .transpose()?;
    let cursor_path = dir.join("digest.json");
    emit_text_digest(
        out,
        &format!("what happened since {} UTC", from.format("%Y-%m-%d %H:%M")),
        &text,
        cursor
            .as_deref()
            .map(|bytes| (cursor_path.as_path(), bytes)),
    )?;
    Ok(if gaps.is_empty() { 0 } else { 4 })
}

/// The window a v2 cursor opens: its shown frontier, its high-water mark
/// and its import floor, with the lookback overlap (CUR-003..CUR-005).
/// Shared by the current v2 read and — under the shadow gate — the v2
/// legacy import (V-5), whose window logic is identical.
fn v2_window(
    cursor: &Cursor,
    now: chrono::DateTime<chrono::Utc>,
    frontier: &mut std::collections::BTreeMap<String, chrono::DateTime<chrono::Utc>>,
    high_water: &mut Option<chrono::DateTime<chrono::Utc>>,
    not_before: &mut Option<String>,
    cursor_gap: &mut Option<String>,
) -> chrono::DateTime<chrono::Utc> {
    match parse(&cursor.high_water) {
        Some(at) => {
            *not_before = cursor.not_before.clone();
            for (key, shown_at) in &cursor.shown {
                match parse(shown_at) {
                    Some(shown_at) => {
                        frontier.insert(key.clone(), shown_at);
                    }
                    None => {
                        *cursor_gap = Some(format!(
                            "the cursor's shown time for {key:?} is unreadable; the cursor is frozen"
                        ));
                    }
                }
            }
            *high_water = Some(at);
            // The window looks back over the overlap: a session that
            // first appears with activity just before the high-water
            // mark (created during a collect's scan, resumed from an
            // older file) is shown now, not skipped forever. What the
            // frontier already showed there is deduplicated below.
            // The lookback never reaches before a legacy import's
            // floor, so the migration replays nothing it promised
            // not to.
            let lookback = at - LIVE_WITHIN;
            match &not_before {
                Some(floor) => match parse(floor) {
                    // A floor after the high-water mark is
                    // inconsistent state, not a window: the cursor
                    // is unreadable and frozen, never silently
                    // excluding new activity (review look).
                    Some(floor) if floor > at => {
                        *cursor_gap = Some(
                            "the cursor's import floor is after its high-water mark; the cursor is inconsistent and frozen"
                                .to_owned(),
                        );
                        lookback
                    }
                    Some(floor) => lookback.max(floor),
                    None => {
                        *cursor_gap = Some(
                            "the cursor's import floor is unreadable; the cursor is frozen"
                                .to_owned(),
                        );
                        lookback
                    }
                },
                None => lookback,
            }
        }
        None => {
            *cursor_gap = Some(
                "the cursor's high-water time is unreadable; the first window is shown instead, and the cursor is frozen"
                    .to_owned(),
            );
            now - FIRST_WINDOW
        }
    }
}

/// One clone of the work, as the digest says it: its name, then origin's
/// default branch, its commit and that commit's proof with sykli's reason;
/// or why sykli names no default branch; or why sykli could not be asked.
/// What was readable is said even beside a gap: a gap never erases the
/// branch, commit, proof or reason sykli did read.
fn work_line(repo: &RepoState) -> String {
    let clean = crate::scrub::for_terminal;
    let mut line = clean(&repo.name);
    match (&repo.branch, &repo.commit) {
        (Some(branch), Some(commit)) => {
            let branch = match &repo.remote {
                Some(remote) => format!("{remote}/{branch}"),
                None => branch.clone(),
            };
            line.push_str(&format!(
                "  {} {} {}",
                clean(&branch),
                clean(&commit.chars().take(7).collect::<String>()),
                clean(&repo.proof)
            ));
        }
        // Nothing readable beside the gap: the gap stands alone, as
        // before. With no gap, the unknown default branch is said.
        _ if repo.warning.is_some() => {}
        _ => line.push_str("  default branch unknown"),
    }
    if let Some(why) = &repo.reason {
        line.push_str(&format!(" (sykli: {})", clean(why)));
    }
    if let Some(why) = &repo.warning {
        line.push_str(&format!("  not judged ({})", clean(why)));
    }
    line
}

/// A session's place in time: its last record, else its start.
fn time_of(session: &SnapSession) -> Option<chrono::DateTime<chrono::Utc>> {
    session
        .last_at
        .as_deref()
        .or(session.started_at.as_deref())
        .and_then(parse)
}

fn parse(text: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    chrono::DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|at| at.with_timezone(&chrono::Utc))
}

/// One clone the work touched: its common git folder, and the worktrees of
/// it that sessions ran in, in the order found.
struct WorkClone {
    common: PathBuf,
    worktrees: Vec<PathBuf>,
}

impl WorkClone {
    /// The folder that holds the common folder when it is named `.git`: the
    /// main worktree of a clone that has one, or the folder a bare
    /// repository named `.git` sits in.
    fn holder(&self) -> Option<&Path> {
        (self.common.file_name()? == ".git")
            .then(|| self.common.parent())
            .flatten()
    }

    /// The worktree vessa asks about the clone in: its main worktree
    /// whenever it is a checkout, so the clone's proof does not depend on
    /// where a session ran (receipts kept in a worktree are found from it);
    /// else the first worktree a session ran in. The main worktree is the
    /// folder that holds the `.git` that is the common folder, a checkout
    /// when git, asked there, says it is inside a work tree: the folder a
    /// bare repository named `.git` sits in is none. One git call per
    /// clone, made only when no session ran in the main worktree. git that
    /// cannot answer there is an error, never a quiet fall back to another
    /// worktree.
    fn root(&self) -> Result<PathBuf, String> {
        let fallback = || self.worktrees[0].clone();
        let Some(main) = self.holder() else {
            return Ok(fallback());
        };
        if self.worktrees.iter().any(|root| root.as_path() == main) {
            return Ok(main.to_path_buf());
        }
        match git(main, &["rev-parse", "--is-inside-work-tree"]) {
            Ok(Some(inside)) if inside == "true" => Ok(main.to_path_buf()),
            Ok(Some(inside)) if inside == "false" => Ok(fallback()),
            Ok(None) => Ok(fallback()),
            Ok(Some(other)) => Err(format!(
                "git in {} said {other:?} for whether it is a checkout",
                main.display()
            )),
            Err(why) => Err(why),
        }
    }

    /// The clone's name: the folder that holds its `.git` (the main
    /// worktree's, for a clone that has one); else its common folder's name
    /// less `.git`.
    fn name(&self) -> String {
        let named = self.holder().unwrap_or(&self.common);
        let name = named
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| named.display().to_string());
        match name.strip_suffix(".git") {
            Some(bare) if !bare.is_empty() => bare.to_owned(),
            _ => name,
        }
    }
}

/// `git rev-parse` in `cwd`: what it prints, trimmed, `None` when `cwd` is
/// in no repository, an error for any other failure (dubious ownership, a
/// broken repository, no answer in time) so it is said, never read as
/// "none". git's messages are asked for in English (`LC_ALL=C`) to tell
/// them apart.
fn git(cwd: &Path, args: &[&str]) -> Result<Option<String>, String> {
    let mut command = std::process::Command::new("git");
    command.args(args).current_dir(cwd).env("LC_ALL", "C");
    let output = output_within(command, PROGRAM_WAITS)?;
    if output.status.success() {
        return Ok(Some(
            String::from_utf8_lossy(&output.stdout).trim().to_owned(),
        ));
    }
    let why = String::from_utf8_lossy(&output.stderr);
    if why.lines().next().is_some_and(|first| {
        // Not `fatal: not a git repository: <path>`: that is a worktree
        // whose repository is gone or moved, a repository unknown.
        first.starts_with("fatal: not a git repository (or any of the parent directories)")
    }) {
        return Ok(None);
    }
    Err(format!(
        "git failed in {}: {}",
        cwd.display(),
        why.lines().next().unwrap_or("").trim()
    ))
}

/// What this machine's sykli says of the clone at `root`: the commit
/// origin's default branch points to, as the clone last fetched it, and
/// that commit's proof. Two questions: `sykli status --json` names the
/// default branch and its commit, and `sykli status --commit REV --json`
/// judges that commit. sykli's own reason for a proof it cannot give is
/// kept as `reason`, a fact. sykli absent, failing, or an answer vessa
/// cannot read is the `warning`, a gap — never a guess.
fn repo_state(name: &str, root: &Path) -> RepoState {
    let mut state = RepoState {
        traces: Vec::new(),
        trace_warning: None,
        name: name.to_owned(),
        root: root.display().to_string(),
        remote: None,
        branch: None,
        commit: None,
        proof: "unknown".to_owned(),
        reason: None,
        ahead: None,
        behind: None,
        warning: None,
        evidence_gaps: Vec::new(),
    };
    if let Err(why) = judge(root, &mut state) {
        state.proof = "unknown".to_owned();
        state.reason = None;
        state.warning = Some(why);
    }
    state
}

/// Fill `state` from sykli's two answers; an error is a gap.
fn judge(root: &Path, state: &mut RepoState) -> Result<(), String> {
    // `sykli-branch-status.v1`: the remote, its default branch and commit
    // (`base`, null when sykli cannot name it), and this clone's branches.
    // The branch surface stays v1: no branch v2 exists (ratified D-05).
    let (_, read) = sykli(
        root,
        &["status", "--json"],
        &["sykli-branch-status.v1"],
        false,
    )?
    .map_err(|why| format!("sykli status failed: {why}"))?;
    state.remote = read["remote"].as_str().map(str::to_owned);
    // `base` is there, null when sykli names no default branch; absent is
    // an answer vessa cannot read.
    let Some(base) = read.get("base") else {
        return Err("sykli's answer does not say its base".to_owned());
    };
    if base.is_null() {
        // `base: null` is a gap, not a fact (ratified 2026-12-25, aligned
        // with Toimija): sykli names no default branch, so no commit is
        // judged and the digest says so. Every readable warning the
        // document carries is kept in the gap; those about this clone's
        // own branches open with the branch's name and stay out of it.
        let own: Vec<&str> = read["branches"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|entry| entry["branch"].as_str())
            .collect();
        let why: Vec<&str> = read["warnings"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(serde_json::Value::as_str)
            .filter(|warning| {
                !own.iter()
                    .any(|branch| warning.starts_with(&format!("{branch}: ")))
            })
            .collect();
        state.warning = Some(if why.is_empty() {
            "sykli names no default branch".to_owned()
        } else {
            format!("sykli names no default branch: {}", why.join("; "))
        });
        return Ok(());
    }
    let (Some(branch), Some(commit)) = (base["branch"].as_str(), base["commit"].as_str()) else {
        return Err("sykli's base names no branch and commit".to_owned());
    };
    state.branch = Some(branch.to_owned());
    state.commit = Some(commit.to_owned());
    // This clone's own branch of that name, against it: kept, not the proof.
    if let Some(own) = read["branches"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|entry| entry["branch"].as_str() == Some(branch))
    {
        state.ahead = own["ahead"].as_u64();
        state.behind = own["behind"].as_u64();
    }
    // The commit's proof: `sykli-commit-status.v1` or the shadow
    // `sykli-commit-status.v2`, whichever this sykli answers — vessa opts
    // into the shadow, and an older sykli ignores the opt-in and answers
    // v1 — or sykli's reason it cannot give one (exit 2, said on stderr).
    match sykli(
        root,
        &[
            "status",
            "--commit",
            commit,
            "--contract",
            "sykli.json",
            "--json",
        ],
        &["sykli-commit-status.v1", "sykli-commit-status.v2"],
        true,
    )? {
        Ok((schema, read)) => {
            // An answer for another commit is no answer for this one.
            if read["commit"].as_str() != Some(commit) {
                return Err(format!(
                    "sykli answered for another commit than {}",
                    commit.chars().take(12).collect::<String>()
                ));
            }
            match schema.as_str() {
                "sykli-commit-status.v1" => judge_v1(&read, root, commit, state),
                "sykli-commit-status.v2" => {
                    // A tip that carries sykli.rs too is gated by sykli.rs:
                    // a verdict by its sykli.json is not the gate's.
                    if has_sykli_rs(root, commit)? {
                        return Err("both contracts present; sykli's gate uses sykli.rs".to_owned());
                    }
                    judge_v2(&read, state)
                }
                // sykli() answers only with one of the schemas above.
                _ => unreachable!("sykli() accepted a schema it was not given"),
            }
        }
        // A commit that carries no contract is a fact about it, once git
        // says the commit has no sykli.rs either: vessa judges only
        // sykli.json contracts, and one governed by sykli.rs was never
        // judged, a gap. Any other reason is sykli not reading what it
        // needs: a gap.
        Err(why) if no_contract(&why, commit) => {
            if has_sykli_rs(root, commit)? {
                return Err("its contract is sykli.rs, which vessa does not judge".to_owned());
            }
            state.reason = Some(why);
            Ok(())
        }
        Err(why) => Err(format!(
            "sykli cannot judge {}: {why}",
            commit.chars().take(12).collect::<String>()
        )),
    }
}

/// The `sykli-commit-status.v1` answer, mapped by its documented legacy
/// semantics: `passed` means `proven` here and only here. An old producer's
/// v1 document carries no timestamps or ordering, so nothing stronger is
/// re-derived from it than it carries (the ratified old-producer
/// limitation); what it does carry is applied fail-closed.
fn judge_v1(
    read: &serde_json::Value,
    root: &Path,
    commit: &str,
    state: &mut RepoState,
) -> Result<(), String> {
    // Only the verdicts sykli documents; any other is unreadable.
    let verdict = match read["verdict"].as_str() {
        Some(verdict @ ("passed" | "partial" | "failed" | "none" | "pending" | "conflict")) => {
            verdict
        }
        Some(other) => return Err(format!("sykli's verdict {other:?} is not one vessa knows")),
        None => return Err("sykli's answer for the commit has no verdict".to_owned()),
    };
    // Runs of the commit's tree sykli could not read are evidence
    // missing, whatever the verdict says.
    let Some(unreadable) = read["unreadable_runs"].as_array() else {
        return Err(
            "sykli's answer for the commit does not say which runs it could not read".to_owned(),
        );
    };
    if let Some(first) = unreadable.first() {
        return Err(format!(
            "sykli could not read {} of the commit's tree ({})",
            crate::render::many(unreadable.len(), "run"),
            first
                .as_str()
                .map_or_else(|| first.to_string(), str::to_owned)
        ));
    }
    // A tip that carries sykli.rs too is gated by sykli.rs: a verdict by
    // its sykli.json is not the gate's.
    if has_sykli_rs(root, commit)? {
        return Err("both contracts present; sykli's gate uses sykli.rs".to_owned());
    }
    state.proof = match verdict {
        "passed" => "proven".to_owned(),
        other => other.to_owned(),
    };
    state.reason = read["conflict"].as_str().map(str::to_owned);
    // A partial reason comes from explicit coverage or gap data; the v1
    // document carries none behind the token but the conflict field, so
    // without one the ratified text is said, never an invented reason.
    if state.proof == "partial" && state.reason.is_none() {
        state.reason = Some("partial proof; reason unknown".to_owned());
    }
    Ok(())
}

/// The shadow `sykli-commit-status.v2` answer, mapped by the ratified token
/// table: the verdict token becomes the proof, the `evidence_gaps` are kept
/// structured and apart from the display `warning`, a gap that affects the
/// current proof forces `unknown` whatever the verdict says, and gaps that
/// affect only history stay visible beside a readable proof without making
/// the digest partial. Pure: no git, no file system.
fn judge_v2(read: &serde_json::Value, state: &mut RepoState) -> Result<(), String> {
    // The ratified verdict tokens, `stale` among them for legacy and
    // future documents; any other token is unreadable, never proof.
    let verdict = match read["verdict"].as_str() {
        Some(
            verdict @ ("proven" | "failed" | "conflict" | "none" | "pending" | "partial" | "stale"
            | "unknown"),
        ) => verdict,
        Some(other) => return Err(format!("sykli's verdict {other:?} is not one vessa knows")),
        None => return Err("sykli's answer for the commit has no verdict".to_owned()),
    };
    // The structured gaps are part of the document, not an optional extra:
    // an answer that does not carry them cannot be mapped.
    let Some(gaps) = read["evidence_gaps"].as_array() else {
        return Err("sykli's answer for the commit does not say its evidence gaps".to_owned());
    };
    let mut structured = Vec::with_capacity(gaps.len());
    for gap in gaps {
        structured.push(read_gap(gap)?);
    }
    // What is said beside the proof, in order: sykli's conflict word (the
    // one explicit datum a document carries about its own verdict), then
    // the ratified partial text when nothing explains the partial proof,
    // then the gaps that affect only history — visible, and not a partial
    // digest. A gap that affects only history is never a reason the
    // CURRENT proof is partial or unknown: it is appended after the
    // verdict's own words, never instead of them (first independent
    // review, blocking).
    let conflict = read["conflict"].as_str();
    let mut reason: Vec<String> = Vec::new();
    if let Some(conflict) = conflict {
        reason.push(conflict.to_owned());
    }
    let mut current: Vec<String> = Vec::new();
    let mut historical: Vec<String> = Vec::new();
    for gap in &structured {
        if gap.affects_current {
            current.push(gap_line(gap));
        } else {
            historical.push(gap_line(gap));
        }
    }
    // A current-affecting gap forces `unknown` whatever the verdict says;
    // the readable verdict is overridden by that rule, not discarded, and
    // sykli's own words stay in `reason`.
    let proof = if current.is_empty() {
        verdict.to_owned()
    } else {
        "unknown".to_owned()
    };
    if proof == "partial" && conflict.is_none() {
        // A partial reason comes from explicit coverage or gap data; the
        // conflict word is the only such data the document carries about
        // its own verdict, so without it the ratified text is said,
        // never an invented reason — and never suppressed by a gap that
        // affects only history.
        reason.push("partial proof; reason unknown".to_owned());
    }
    reason.extend(historical);
    state.proof = proof;
    // An `unknown` proof is never quiet: a current-affecting gap is the
    // warning, and an answer that says unknown without one — which no
    // ratified producer emits — fails closed with vessa's own word for
    // it, while everything readable stays visible beside it (first
    // independent review, look).
    state.warning = if !current.is_empty() {
        Some(current.join("; "))
    } else if verdict == "unknown" {
        Some("sykli says the proof is unknown without saying why".to_owned())
    } else {
        None
    };
    if !reason.is_empty() {
        state.reason = Some(reason.join("; "));
    }
    state.evidence_gaps = structured;
    Ok(())
}

/// One `evidence_gaps` entry of a v2 answer, read fail-closed: the fields
/// the mapping depends on must be there and well-typed, or the whole answer
/// is a gap. The identifiers are carried as sykli sanitized them.
fn read_gap(value: &serde_json::Value) -> Result<EvidenceGap, String> {
    if !value.is_object() {
        return Err("sykli's evidence gap is not an object".to_owned());
    }
    let code = value["code"]
        .as_str()
        .ok_or_else(|| "sykli's evidence gap has no code".to_owned())?
        .to_owned();
    let scope = value["scope"]
        .as_str()
        .ok_or_else(|| "sykli's evidence gap has no scope".to_owned())?
        .to_owned();
    let affects_current = value["affects_current"].as_bool().ok_or_else(|| {
        "sykli's evidence gap does not say whether it affects the current proof".to_owned()
    })?;
    let message = value["message"]
        .as_str()
        .ok_or_else(|| "sykli's evidence gap has no message".to_owned())?
        .to_owned();
    Ok(EvidenceGap {
        code,
        run: value["run"].as_str().map(str::to_owned),
        record: value["record"].as_str().map(str::to_owned),
        path: value["path"].as_str().map(str::to_owned),
        scope,
        affects_current,
        message,
    })
}

/// One gap as it is said beside the proof: its ratified safe identifiers
/// and sykli's message, in the same shape sykli itself uses.
fn gap_line(gap: &EvidenceGap) -> String {
    match (&gap.run, &gap.record) {
        (Some(run), Some(record)) => format!("run {run} record {record}: {}", gap.message),
        (Some(run), None) => format!("run {run}: {}", gap.message),
        (None, Some(record)) => format!("record {record}: {}", gap.message),
        (None, None) => gap.message.clone(),
    }
}

/// Whether `commit` carries a `sykli.rs` at its top, as `git ls-tree` in
/// `root` lists it: one git call per tip sykli answers for. git failing is
/// an error, never "no".
fn has_sykli_rs(root: &Path, commit: &str) -> Result<bool, String> {
    let mut command = std::process::Command::new("git");
    command
        .args(["ls-tree", "--name-only", commit, "--", "sykli.rs"])
        .current_dir(root)
        .env("LC_ALL", "C");
    let output = output_within(command, PROGRAM_WAITS)?;
    if !output.status.success() {
        return Err(format!(
            "git could not look for sykli.rs in {}: {}",
            commit.chars().take(12).collect::<String>(),
            String::from_utf8_lossy(&output.stderr)
                .lines()
                .next()
                .unwrap_or("")
                .trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .any(|name| name == "sykli.rs"))
}

/// Whether sykli's reason is that `commit` carries no `sykli.json`, as
/// sykli words it: `commit <hex> has no sykli.json`, the hex being the
/// commit's id or a prefix of at least 7 of it. vessa knows that one
/// wording, of that commit and that contract; anything else is a gap.
fn no_contract(why: &str, commit: &str) -> bool {
    let Some((hex, contract)) = why
        .strip_prefix("commit ")
        .and_then(|rest| rest.split_once(" has no "))
    else {
        return false;
    };
    hex.len() >= 7
        && hex.chars().all(|c| c.is_ascii_hexdigit())
        && commit.starts_with(hex)
        && contract == "sykli.json"
}

/// Ask this machine's sykli, in `root`, for one JSON document of one of
/// `schemas`. `Ok(Err(why))` is sykli's own reason for not answering: exit
/// 2, with what it said on stderr. Anything else that is not the document
/// is an error. The answer's `schema` must be one of `schemas` and is
/// returned with the document, so each version is mapped by its own rules;
/// any other version is a gap, never a guess. When `shadow_v2` holds the
/// invocation opts into sykli's shadow `sykli-commit-status.v2` projector
/// (`SYKLI_COMMIT_STATUS_V2=1`, default off at the producer); an older
/// sykli ignores the variable and answers v1, which is read too. Without
/// it the variable is removed, so the branch surface stays v1 whatever the
/// caller's environment says.
fn sykli(
    root: &Path,
    args: &[&str],
    schemas: &[&str],
    shadow_v2: bool,
) -> Result<Result<(String, serde_json::Value), String>, String> {
    let mut command = std::process::Command::new("sykli");
    command.args(args).current_dir(root);
    if shadow_v2 {
        command.env("SYKLI_COMMIT_STATUS_V2", "1");
    } else {
        command.env_remove("SYKLI_COMMIT_STATUS_V2");
    }
    let output = output_within(command, PROGRAM_WAITS)?;
    let said = String::from_utf8_lossy(&output.stderr);
    let said = said.lines().next().unwrap_or("").trim();
    match output.status.code() {
        Some(0) => {}
        Some(2) if !said.is_empty() => {
            return Ok(Err(said.strip_prefix("error: ").unwrap_or(said).to_owned()));
        }
        code => {
            return Err(format!(
                "sykli {} exited {}{}",
                args[..args.len() - 1].join(" "),
                code.map_or_else(|| "on a signal".to_owned(), |code| code.to_string()),
                if said.is_empty() {
                    String::new()
                } else {
                    format!(": {said}")
                }
            ))
        }
    }
    let read: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("sykli's answer is not JSON: {error}"))?;
    let schema = read["schema"].as_str().unwrap_or("");
    if !schemas.contains(&schema) {
        return Err(if schemas.len() == 1 {
            format!("sykli's answer is not {}", schemas[0])
        } else {
            format!(
                "sykli's answer is not one vessa reads ({})",
                schemas.join(" or ")
            )
        });
    }
    Ok(Ok((schema.to_owned(), read)))
}

/// The digest's `now` section: the open pull requests, latest change first,
/// [`NOW_SHOWN`] of them and the rest counted; or why GitHub was not read.
fn now_text(team: &Now, as_of: chrono::DateTime<chrono::Utc>) -> String {
    let clean = crate::scrub::for_terminal;
    // No repository of the work is on GitHub: nothing was asked.
    if team.owners.is_empty() && team.warning.is_none() {
        return String::new();
    }
    if let Some(why) = &team.warning {
        if team.pull_requests.is_empty() {
            return format!("\nnow on GitHub: not read ({})\n", clean(why));
        }
    }
    let mut text = format!(
        "\nnow on GitHub (open pull requests of {}, latest change first)\n",
        clean(&team.owners.join(", "))
    );
    if team.pull_requests.is_empty() {
        text.push_str("  none open\n");
    }
    for pr in team.pull_requests.iter().take(NOW_SHOWN) {
        let ago = parse(&pr.updated_at).map_or_else(|| "?".to_owned(), |at| age(as_of - at));
        let name = if team.owners.len() > 1 {
            pr.repository.as_str()
        } else {
            pr.repository.rsplit('/').next().unwrap_or(&pr.repository)
        };
        text.push_str(&format!(
            "  {ago:>4}  {}#{}  {}  {}{}\n",
            clean(name),
            pr.number,
            clean(&pr.author),
            if pr.draft { "draft  " } else { "" },
            clean(&pr.title)
        ));
    }
    // The rest, by GitHub's own count when it gave one.
    let shown = team.pull_requests.len().min(NOW_SHOWN) as u64;
    let rest = team
        .total
        .unwrap_or(team.pull_requests.len() as u64)
        .saturating_sub(shown);
    // GitHub's count is exact only when nothing was left unread.
    if rest > 0 {
        let at_least = if team.warning.is_some() {
            "at least "
        } else {
            ""
        };
        text.push_str(&format!("  and {at_least}{rest} more\n"));
    }
    if let Some(why) = &team.warning {
        text.push_str(&format!("  not all read: {}\n", clean(why)));
    }
    text
}

/// A short age: minutes, hours or days.
fn age(delta: chrono::TimeDelta) -> String {
    let minutes = delta.num_minutes().max(0);
    match minutes {
        m if m < 60 => format!("{m}m"),
        m if m < 48 * 60 => format!("{}h", m / 60),
        m => format!("{}d", m / (24 * 60)),
    }
}

/// The URL of the clone's `origin` at `root`, as `git remote get-url` gives it;
/// `None` when it has none. Any other failure is an error, said.
fn origin_url(root: &Path) -> Result<Option<String>, String> {
    // `git remote get-url` applies `url.*.insteadOf`, as a fetch would:
    // an alias that resolves to github.com is github.com.
    let mut command = std::process::Command::new("git");
    command
        .args(["remote", "get-url", "origin"])
        .current_dir(root)
        .env("LC_ALL", "C");
    let output = output_within(command, PROGRAM_WAITS)?;
    let why = String::from_utf8_lossy(&output.stderr);
    match output.status.code() {
        Some(0) => Ok(Some(
            String::from_utf8_lossy(&output.stdout).trim().to_owned(),
        )),
        Some(2) if why.starts_with("error: No such remote") => Ok(None),
        code => Err(format!(
            "git remote get-url exited {}: {}",
            code.unwrap_or(-1),
            String::from_utf8_lossy(&output.stderr)
                .lines()
                .next()
                .unwrap_or("")
                .trim()
        )),
    }
}

/// The GitHub owner in an `origin` URL: `https://github.com/OWNER/…`,
/// `git@github.com:OWNER/…` or `ssh://git@github.com/OWNER/…`. `Ok(None)`
/// for another host; an error for a github.com URL vessa cannot read, so
/// an owner is never dropped unsaid.
fn github_owner(url: &str) -> Result<Option<String>, String> {
    // The host and the path after it, for the three forms git writes:
    // `https://[user[:token]@]host[:port]/path`, `ssh://[user@]host/path`
    // and `user@host:path`. What is before `@` is read past, and no
    // message repeats the URL, which may hold a token.
    let (host, path) = if let Some(rest) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("ssh://"))
    {
        let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
        let host = authority.rsplit('@').next().unwrap_or(authority);
        (host.split(':').next().unwrap_or(host), path)
    } else if let Some((authority, path)) = url.split_once(':') {
        if authority.contains('/') {
            return Ok(None);
        }
        (authority.rsplit('@').next().unwrap_or(authority), path)
    } else {
        return Ok(None);
    };
    // ssh.github.com is GitHub's documented SSH-over-443 endpoint.
    if !host.eq_ignore_ascii_case("github.com") && !host.eq_ignore_ascii_case("ssh.github.com") {
        return Ok(None);
    }
    let mut parts = path.split('/');
    match (parts.next(), parts.next()) {
        // GitHub owner names are letters, digits and hyphens: anything
        // else is no owner GitHub has, and must not reach a search query.
        (Some(owner), Some(repository))
            if !owner.is_empty()
                && owner.len() <= 39
                && owner.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                && !repository.is_empty() =>
        {
            Ok(Some(owner.to_owned()))
        }
        _ => Err("its origin on github.com names no owner/repository".to_owned()),
    }
}

/// How long a collect waits for GitHub's answer.
const GH_WAITS: Duration = Duration::from_secs(30);
/// How long a collect waits for one git or sykli answer on this machine.
const PROGRAM_WAITS: Duration = Duration::from_secs(30);

/// The owners' open pull requests, latest change first, from one question
/// to GitHub's search API through `gh api` (which, unlike `gh search prs
/// --json`, keeps GitHub's `incomplete_results` and `total_count`);
/// `unread` names the clones whose owner could not be read. gh absent,
/// failing, slow, an answer vessa cannot read, or GitHub saying its results
/// are incomplete is the warning — never an empty list said as none open.
fn read_now(owners: &[String], unread: &[String]) -> Now {
    let mut now = Now {
        owners: owners.to_vec(),
        pull_requests: Vec::new(),
        more: false,
        total: None,
        warning: None,
    };
    let mut problems: Vec<String> = unread.to_vec();
    if !owners.is_empty() {
        let query: Vec<String> = ["is:pr", "is:open"]
            .iter()
            .map(|term| (*term).to_owned())
            .chain(owners.iter().map(|owner| format!("user:{owner}")))
            .collect();
        let mut command = std::process::Command::new("gh");
        // The owners were found on github.com: ask github.com, whatever
        // host this shell's GH_HOST names.
        command.env("GH_HOST", "github.com");
        command.args([
            "api",
            "-X",
            "GET",
            "search/issues",
            "-f",
            &format!("q={}", query.join(" ")),
            "-f",
            "sort=updated",
            "-f",
            "order=desc",
            "-f",
            &format!("per_page={SEARCH_LIMIT}"),
        ]);
        match output_within(command, GH_WAITS) {
            Err(why) => problems.push(why),
            Ok(output) if !output.status.success() => {
                let why = String::from_utf8_lossy(&output.stderr);
                problems.push(format!(
                    "gh api search/issues exited {}: {}",
                    output.status.code().unwrap_or(-1),
                    why.lines().next().unwrap_or("").trim()
                ));
            }
            Ok(output) => match search(&output.stdout) {
                Err(why) => problems.push(why),
                Ok(read) => {
                    let listed = (read.pull_requests.len() + read.unreadable) as u64;
                    now.more = read.total > listed;
                    now.total = Some(read.total);
                    now.pull_requests = read.pull_requests;
                    // A page holds up to 100: fewer than the count allows is
                    // a list cut short, said, never taken as the whole.
                    if listed > read.total {
                        problems.push(format!("GitHub listed {listed} but counted {}", read.total));
                    }
                    if listed < read.total.min(SEARCH_LIMIT as u64) {
                        problems.push(format!(
                            "GitHub counted {} open and listed {listed}",
                            read.total
                        ));
                    }
                    if read.incomplete {
                        problems.push("GitHub said its search results are incomplete".to_owned());
                    }
                    if read.unreadable > 0 {
                        problems.push(format!(
                            "{} vessa cannot read",
                            crate::render::many(read.unreadable, "pull request")
                        ));
                    }
                }
            },
        }
    }
    if !problems.is_empty() {
        now.warning = Some(problems.join("; "));
    }
    now
}

/// What one answer of the search API holds.
struct Search {
    /// Latest change first.
    pull_requests: Vec<OpenPr>,
    /// Items vessa cannot read: every field must be there with its type.
    unreadable: usize,
    /// How many GitHub says match, beyond the page it gave.
    total: u64,
    /// GitHub's own word that the search timed out before it was whole.
    incomplete: bool,
}

/// Read one answer of `GET search/issues`. An answer without its counts or
/// its items is an error; an item missing a field, or with a field of
/// another type, is counted, never defaulted.
fn search(answer: &[u8]) -> Result<Search, String> {
    let read: serde_json::Value = serde_json::from_slice(answer)
        .map_err(|error| format!("GitHub's answer is not JSON: {error}"))?;
    let (Some(total), Some(incomplete), Some(items)) = (
        read["total_count"].as_u64(),
        read["incomplete_results"].as_bool(),
        read["items"].as_array(),
    ) else {
        return Err("GitHub's answer lacks its counts or its items".to_owned());
    };
    let mut pull_requests = Vec::new();
    let mut unreadable = 0;
    for item in items {
        let text = |value: &serde_json::Value| value.as_str().map(str::to_owned);
        match (
            item["repository_url"]
                .as_str()
                .and_then(|url| url.strip_prefix("https://api.github.com/repos/"))
                .filter(|name| name.split('/').count() == 2)
                .map(str::to_owned),
            item["number"].as_u64(),
            text(&item["user"]["login"]),
            item["draft"].as_bool(),
            text(&item["title"]),
            item["updated_at"]
                .as_str()
                .and_then(parse)
                .map(|at| at.to_rfc3339()),
            text(&item["html_url"]),
        ) {
            (
                Some(repository),
                Some(number),
                Some(author),
                Some(draft),
                Some(title),
                Some(updated_at),
                Some(url),
            ) => pull_requests.push(OpenPr {
                repository,
                number,
                author,
                draft,
                title,
                updated_at,
                url,
            }),
            _ => unreadable += 1,
        }
    }
    pull_requests.sort_by_key(|pr| std::cmp::Reverse(parse(&pr.updated_at)));
    Ok(Search {
        pull_requests,
        unreadable,
        total,
        incomplete,
    })
}

/// The per-stream output cap for a bounded child (WP-03B, ratified
/// 2026-12-27): a child that writes more is stopped and said, never read
/// whole.
pub(crate) const OUTPUT_CAP: usize = 1 << 20;

/// Wait for `child` within `waits`, taking at most `cap` bytes from each of
/// stdout and stderr. On timeout or over-cap the child is killed and reaped
/// and the failure is said — a visible gap, never a shorter answer taken as
/// the whole. A descendant still holding a pipe is not waited for: the
/// drains share the deadline and a reader still blocked is left behind
/// (WP-03B, ratified 2026-12-27; process-group kill would need a new libc
/// dependency — offered as a follow-up decision).
pub(crate) fn wait_bounded(
    mut child: std::process::Child,
    program: &str,
    waits: Duration,
    cap: usize,
) -> Result<std::process::Output, String> {
    use std::io::Read as _;
    // Read both pipes while waiting, so a long answer cannot fill one and
    // stall the program. Each drain reads at most cap+1 bytes: one past the
    // cap says over, and the limit stops a flooding child at the cap rather
    // than reading it whole.
    let drain = |pipe: Option<Box<dyn std::io::Read + Send>>| {
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let read = match pipe {
                Some(pipe) => pipe
                    .take(cap as u64 + 1)
                    .read_to_end(&mut bytes)
                    .map(|_| bytes),
                None => Ok(bytes),
            };
            let _ = send.send(read);
        });
        receive
    };
    let stdout = drain(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
    );
    let stderr = drain(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
    );
    let deadline = std::time::Instant::now() + waits;
    // A drain that finished early hands its bytes over now: over-cap stops
    // the child at once instead of waiting out the deadline.
    let mut stdout_early = None;
    let mut stderr_early = None;
    let status = loop {
        for (slot, receive) in [(&mut stdout_early, &stdout), (&mut stderr_early, &stderr)] {
            if slot.is_some() {
                continue;
            }
            match receive.try_recv() {
                Ok(read) => {
                    if read.as_ref().is_ok_and(|bytes| bytes.len() > cap) {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(format!(
                            "{program} wrote more than {cap} bytes; stopped and said"
                        ));
                    }
                    *slot =
                        Some(read.map_err(|error| {
                            format!("{program}'s output cannot be read: {error}")
                        }));
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    *slot = Some(Err(format!(
                        "{program}'s output cannot be read: the drain stopped"
                    )));
                }
            }
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "{program} did not answer within {} s",
                    waits.as_secs_f64()
                ));
            }
            Err(error) => return Err(format!("{program} cannot be waited for: {error}")),
        }
    };
    // An output that cannot be read in full within the cap is an error,
    // never a shorter answer taken as the whole.
    let left = |receive: std::sync::mpsc::Receiver<std::io::Result<Vec<u8>>>,
                early: Option<Result<Vec<u8>, String>>|
     -> Result<Vec<u8>, String> {
        let read = match early {
            Some(read) => read,
            None => receive
                .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                .map_err(|_| {
                    format!(
                        "{program} ended, but its output did not within {} s",
                        waits.as_secs_f64()
                    )
                })?
                .map_err(|error| format!("{program}'s output cannot be read: {error}")),
        };
        let bytes = read?;
        if bytes.len() > cap {
            return Err(format!(
                "{program} wrote more than {cap} bytes; the output is refused"
            ));
        }
        Ok(bytes)
    };
    Ok(std::process::Output {
        status,
        stdout: left(stdout, stdout_early)?,
        stderr: left(stderr, stderr_early)?,
    })
}

/// Run `command` and take its output within `waits` and [`OUTPUT_CAP`]
/// (WP-03B, ratified 2026-12-27): a stalled or flooding program must not
/// hold the collect lock or a hook.
pub(crate) fn output_within(
    mut command: std::process::Command,
    waits: Duration,
) -> Result<std::process::Output, String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let child = command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|error| format!("{program} cannot run: {error}"))?;
    wait_bounded(child, &program, waits, OUTPUT_CAP)
}

/// ohjaa's proposals folder, found as ohjaa finds it: under
/// `$XDG_STATE_HOME` when it is set and not empty, else under
/// `~/.local/state`.
fn ohjaa_proposals() -> Result<PathBuf, String> {
    let set = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    let state = match (set("XDG_STATE_HOME"), set("HOME")) {
        (Some(state), _) => PathBuf::from(state),
        (None, Some(home)) => PathBuf::from(home).join(".local").join("state"),
        (None, None) => {
            return Err("neither XDG_STATE_HOME nor HOME names ohjaa's state".to_owned())
        }
    };
    Ok(state.join("ohjaa").join("proposals"))
}

/// The proposal files waiting for a person, the ones `ohjaa review --list`
/// takes up: the `.md` files directly in the `mine` and `machine` folders,
/// and in each repository's folder under `repo`. A folder that is not
/// there holds none, as ohjaa reads it. What cannot be read is said, and
/// the rest still counted: the count is then a floor, never none. vessa
/// does not read ohjaa's format: whether each file reads as a proposal
/// (ohjaa lists one that does not as unreadable, for a person to fix), and
/// proposed nodes already inside a knowledge scope, are ohjaa's to say.
fn count_proposals(proposals: &Path) -> (usize, Vec<String>) {
    let mut count = 0;
    let mut unread = Vec::new();
    for scope in ["mine", "machine"] {
        count += count_markdown(&proposals.join(scope), &mut unread);
    }
    let repo = proposals.join("repo");
    match entries(&repo) {
        Ok(None) => {}
        Err(why) => unread.push(why),
        Ok(Some(entries)) => {
            for entry in entries {
                match entry {
                    Err(error) => {
                        unread.push(format!("{} cannot be read: {error}", repo.display()))
                    }
                    Ok(entry) => match looked_at(&entry.path()) {
                        Err(why) => unread.push(why),
                        Ok(Some(meta)) if meta.is_dir() => {
                            count += count_markdown(&entry.path(), &mut unread);
                        }
                        Ok(_) => {}
                    },
                }
            }
        }
    }
    (count, unread)
}

/// What `path` is, following a link as ohjaa does: `None` when nothing is
/// there (a link to nothing), an error when it cannot be looked at.
fn looked_at(path: &Path) -> Result<Option<std::fs::Metadata>, String> {
    match std::fs::metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("{} cannot be looked at: {error}", path.display())),
    }
}

/// The `.md` files directly in `dir`, as ohjaa takes them; none when `dir`
/// is not there. What cannot be read goes to `unread`.
fn count_markdown(dir: &Path, unread: &mut Vec<String>) -> usize {
    let entries = match entries(dir) {
        Ok(Some(entries)) => entries,
        Ok(None) => return 0,
        Err(why) => {
            unread.push(why);
            return 0;
        }
    };
    let mut count = 0;
    for entry in entries {
        let path = match entry {
            Ok(entry) => entry.path(),
            Err(error) => {
                unread.push(format!("{} cannot be read: {error}", dir.display()));
                continue;
            }
        };
        if path.extension().is_none_or(|ext| ext != "md") {
            continue;
        }
        match looked_at(&path) {
            Ok(Some(meta)) if meta.is_file() => count += 1,
            Ok(_) => {}
            Err(why) => unread.push(why),
        }
    }
    count
}

/// A folder's entries, `None` when it is not there; any other failure is
/// said.
fn entries(dir: &Path) -> Result<Option<std::fs::ReadDir>, String> {
    match std::fs::read_dir(dir) {
        Ok(entries) => Ok(Some(entries)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("{} cannot be read: {error}", dir.display())),
    }
}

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

/// The last snapshot, wherever this command runs: what the line reads for
/// what waits. Old snapshots parse too — their absent parts are defaults.
/// An unreadable one is said, never silently treated as none (CUR-006).
pub(crate) fn read_snapshot() -> Option<Collected> {
    state_dir().and_then(|dir| match read(&dir) {
        SnapshotState::Current(collected, _) => Some(*collected),
        SnapshotState::Absent => None,
        SnapshotState::Unreadable(why) => {
            eprintln!(
                "vessa line: the snapshot is unreadable ({why}); what waits cannot be said from it"
            );
            None
        }
    })
}

/// Whether a snapshot's main native id is safe to project.  Snapshot
/// records do not carry separate subagent ids, so a standalone Claude
/// compound is parsed by the same shared-record grammar as a share.
fn snapshot_id(agent: &str, id: &str) -> bool {
    crate::session_id::agent_name(agent)
        && crate::scrub::Redactions::default().text(id) == id
        && crate::session_id::parse_shared(agent, id)
            .is_some_and(|parsed| parsed.version == crate::session_id::VERSION)
}

/// Quarantine unsafe identities in an old snapshot in memory.  The file is
/// evidence and is never rewritten; the added warnings make the gap visible
/// to digest and to every later reader.
fn quarantine_snapshot(collected: &mut Collected) {
    let mut withheld = 0;
    collected.sessions.retain(|session| {
        let safe = snapshot_id(&session.agent, &session.id);
        if !safe {
            withheld += 1;
        }
        safe
    });
    if withheld > 0 {
        collected.warnings.push(format!(
            "{} with an unsafe session id quarantined from an older snapshot; no identity was formatted",
            crate::render::many(withheld, "session"),
        ));
    }
    for repo in &mut collected.repos {
        let before = repo.traces.len();
        repo.traces.retain(|trace| {
            crate::session_id::agent_name(&trace.agent)
                && crate::team::plain_id(&trace.agent)
                && crate::team::plain_id(&trace.session)
        });
        if repo.traces.len() != before {
            let note =
                "unsafe session ids in older traces were quarantined; history was not changed";
            repo.trace_warning = Some(match repo.trace_warning.take() {
                Some(existing) => format!("{existing}; {note}"),
                None => note.to_owned(),
            });
        }
    }
}

/// What reading the snapshot found. As with the cursor, a corrupt or
/// foreign-schema snapshot is unreadable, never absent (CUR-006): a digest
/// must not say "nothing collected" over a file it could not read, nor
/// silently shrink its window.
enum SnapshotState {
    Absent,
    /// A snapshot read whole; the second field names the legacy schema it
    /// was read as (`None` when it is the current one): a legacy v3 one,
    /// whose missing identities were derived and whose uncounted age-drops
    /// are said, or — under the shadow gate — a v4 one, whose sessions
    /// carry no fact ids or structured coverage (V-6).
    Current(Box<Collected>, Option<&'static str>),
    Unreadable(String),
}

impl SnapshotState {
    /// The snapshot's time, when one was read: the refresh loop compares
    /// these to see whether a collect wrote a new snapshot.
    fn at(&self) -> Option<&str> {
        match self {
            SnapshotState::Current(collected, _) => Some(&collected.at),
            _ => None,
        }
    }
}

fn read(dir: &Path) -> SnapshotState {
    // The gate is a probe a test cannot fake, so it is passed in (as
    // digest_inner's tty/watching/now are); production reads it here.
    read_with_gate(dir, crate::envelope::shadow_gate())
}

fn read_with_gate(dir: &Path, gate: bool) -> SnapshotState {
    let path = dir.join("collected.json");
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return SnapshotState::Absent,
        Err(error) => {
            return SnapshotState::Unreadable(format!("{}: {error}", path.display()));
        }
    };
    let mut collected: Collected = match serde_json::from_str(&text) {
        Ok(collected) => collected,
        Err(error) => {
            return SnapshotState::Unreadable(format!("{}: {error}", path.display()));
        }
    };
    // CL-02-V V-6/X-2: the version negotiation follows the shadow gate.
    // Without it, v4 is current and a v5 snapshot is an unknown schema,
    // failed closed exactly like any other unknown (X-5). Under the gate,
    // v5 is current and a v4 snapshot reads as legacy, said.
    let legacy_schema: Option<&'static str> = match collected.schema.as_str() {
        COLLECTED_SCHEMA => gate.then_some(COLLECTED_SCHEMA),
        COLLECTED_V5_SCHEMA if gate => None,
        LEGACY_COLLECTED_SCHEMA => Some(LEGACY_COLLECTED_SCHEMA),
        other => {
            return SnapshotState::Unreadable(format!(
                "{}: unknown schema {other:?}",
                path.display()
            ));
        }
    };
    // A v5 snapshot's new fields are validated fail-closed: an unreadable
    // fact id or coverage is an unreadable snapshot, never a silently
    // dropped field (X-5).
    if collected.schema == COLLECTED_V5_SCHEMA {
        for session in &collected.sessions {
            if let Some(id) = &session.fact_id {
                if !crate::envelope::valid_id(id) {
                    return SnapshotState::Unreadable(format!(
                        "{}: a session carries an unreadable fact id",
                        path.display()
                    ));
                }
            }
            if let Some(coverage) = &session.coverage {
                if let Err(why) = valid_coverage(coverage) {
                    return SnapshotState::Unreadable(format!(
                        "{}: a session's coverage is unreadable: {why}",
                        path.display()
                    ));
                }
            }
        }
    }
    // A session whose identity the snapshot did not carry — a legacy v3
    // one, or a hand-written one — has it derived, so an old snapshot and
    // a new one agree on what a session is.
    for session in &mut collected.sessions {
        if session.key.is_empty() {
            session.key = format!("{}/{}", session.agent, session.id);
        }
    }
    if let Some(schema) = legacy_schema {
        // Say what the legacy snapshot did not carry.
        collected.warnings.push(legacy_snapshot_note(schema));
    }
    quarantine_snapshot(&mut collected);
    SnapshotState::Current(Box::new(collected), legacy_schema)
}

/// The said limitation of a legacy snapshot, one sentence, used by the
/// reader's warning and the digest's text line alike.
fn legacy_snapshot_note(schema: &str) -> String {
    let limitation = match schema {
        LEGACY_COLLECTED_SCHEMA => "the sessions age dropped are not counted",
        COLLECTED_SCHEMA => "its sessions carry no fact ids or structured coverage (V-6)",
        _ => "it predates the current schema",
    };
    format!("the snapshot is legacy {schema}: {limitation}; run vessa collect to refresh it")
}

/// Whether a v5 session's structured coverage is readable: a ratified
/// state token, a `gaps` array that is present, and gaps that all parse as
/// `vessa-gap.v1` — and the state agreeing with the gaps (`complete` over
/// none, `partial` over some; a contradiction is refused, X-5, V-7).
fn valid_coverage(value: &serde_json::Value) -> Result<(), String> {
    let state = value
        .get("state")
        .and_then(|state| state.as_str())
        .ok_or_else(|| "coverage names no state".to_owned())?;
    if !matches!(state, "complete" | "partial") {
        return Err(format!("unrecognized coverage state {state:?}"));
    }
    let gaps = value
        .get("gaps")
        .and_then(|gaps| gaps.as_array())
        .ok_or_else(|| "coverage carries no gaps array".to_owned())?;
    for gap in gaps {
        crate::envelope::Gap::from_value(gap)?;
    }
    match (state, gaps.is_empty()) {
        ("complete", true) | ("partial", false) => Ok(()),
        _ => Err(format!(
            "coverage state {state:?} contradicts its {} gaps",
            gaps.len()
        )),
    }
}

/// `path` holds `bytes` in place of what it held, or, should anything fail,
/// still what it held. Publication is unique, no-follow and atomic
/// (WP-07B, LOCK-004, vessa#75; D-09 ratified 2026-12-26): the bytes go to
/// a temporary beside the target created with `create_new`, so an existing
/// name — a pre-planted symlink included — is refused, never followed; the
/// temporary is synced, then renamed over the target, and a rename replaces
/// a destination symlink itself rather than following it. A reader — a
/// digest reading while a collect writes — never sees a partial file, which
/// would read as an empty snapshot and report the digest as having collected
/// nothing. The temporary's name carries the pid and an attempt counter, so
/// concurrent writers never share one and cannot clobber each other's.
/// Leftover temporaries from a writer that did not finish are inert —
/// readers ignore them and `create_new` refuses them — so they are said on
/// stderr and left in place: a name alone cannot prove its writer dead, and
/// vessa says, never guesses. Shared with `line`, whose cursor is published
/// by the same rule.
pub(crate) fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    // Say what already lies beside the target before adding to it.
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    if let Some(parent) = path.parent() {
        if let Ok(entries) = std::fs::read_dir(parent) {
            let mut leftovers: Vec<String> = entries
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|candidate| candidate.starts_with(&format!("{name}.tmp-")))
                .collect();
            leftovers.sort();
            for leftover in leftovers {
                // Scrubbed like every other terminal boundary: a leftover's
                // name and the path are read from the disk, not trusted
                // (first independent review, blocking; D-16).
                eprintln!(
                    "vessa: publication temporary {} beside {} is not this writer's; \
                     readers ignore it and new writers refuse it — left in place, removed by \
                     hand once its writer has exited",
                    clean(&leftover),
                    clean(&path.display().to_string())
                );
            }
        }
    }
    for attempt in 0..100u32 {
        let mut beside = path.as_os_str().to_owned();
        beside.push(format!(".tmp-{}-{attempt}", std::process::id()));
        let beside = PathBuf::from(beside);
        // create_new is O_CREAT|O_EXCL: an existing name, a symlink
        // included, is refused rather than followed.
        let mut file = match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&beside)
        {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(error).with_context(|| format!("{} cannot be written", path.display()))
            }
        };
        let written = (|| -> std::io::Result<()> {
            file.write_all(bytes)?;
            file.sync_all()?;
            // No-follow, like the publication itself: only a regular
            // file's own permissions carry over. A destination symlink is
            // never followed to its referent, whose permissions could
            // grant unintended access (first independent review, look).
            if let Ok(old) = std::fs::symlink_metadata(path) {
                if old.file_type().is_file() {
                    std::fs::set_permissions(&beside, old.permissions())?;
                }
            }
            Ok(())
        })();
        // Closed before the rename, as Windows requires.
        drop(file);
        let written = written.and_then(|()| std::fs::rename(&beside, path));
        match written {
            Ok(()) => return Ok(()),
            Err(error) => {
                let _ = std::fs::remove_file(&beside);
                return Err(error).with_context(|| format!("{} cannot be written", path.display()));
            }
        }
    }
    Err(anyhow!(
        "{} cannot be written: every temporary name beside it is taken",
        path.display()
    ))
}

/// The text digest written to `out`, and only then — when a cursor was
/// passed — the cursor published. A render failure is returned as an error
/// naming the cursor standing still, never a panic, and the cursor never
/// advances past a digest the person did not receive (WP-07B, LOCK-004;
/// D-16: a panic is never a safe outcome).
fn emit_text_digest(
    out: &mut dyn std::io::Write,
    header: &str,
    text: &str,
    cursor: Option<(&Path, &[u8])>,
) -> Result<()> {
    let rendered = writeln!(out, "{header}")
        .and_then(|()| out.write_all(text.as_bytes()))
        .and_then(|()| out.flush());
    if let Err(error) = rendered {
        return Err(anyhow!(
            "the digest could not be written to the terminal ({error}); the cursor did not move"
        ));
    }
    if let Some((path, bytes)) = cursor {
        write(path, bytes)?;
    }
    Ok(())
}

/// The JSON digest written to `out` whole, or an error returned: a failed
/// render is said, never a panic (D-16).
fn write_json_digest(out: &mut dyn std::io::Write, record: &serde_json::Value) -> Result<()> {
    serde_json::to_writer_pretty(&mut *out, record)?;
    out.write_all(b"\n")?;
    out.flush()?;
    Ok(())
}

/// What became of a collect a digest started when no new snapshot came.
enum Unfinished {
    /// Still running when the digest stopped waiting.
    Running,
    /// Ended without writing one: another collect may hold the lock, or
    /// the sessions could not be read (`vessa collect` says why).
    Ended,
    /// It could not be started, and why.
    NotStarted(String),
}

impl Unfinished {
    /// The raw data message. JSON keeps it as data; text callers apply
    /// [`clean`] at their output boundary.
    fn said(&self) -> String {
        match self {
            Unfinished::Running => "a collect goes on in the background".to_owned(),
            Unfinished::Ended => "the collect this digest started ended without a new snapshot \
                 (another collect may hold its lock; vessa collect says why)"
                .to_owned(),
            Unfinished::NotStarted(why) => {
                format!("a collect could not be started ({why})")
            }
        }
    }
}

/// Start a collect detached, as `digest` does: it finishes whether or not
/// this waits for it. The child, so the digest can tell it running from
/// ended, or why it could not start.
fn start_collect(paths: &[PathBuf]) -> Result<std::process::Child, String> {
    let exe = std::env::current_exe()
        .map_err(|error| format!("this vessa's own path is unknown: {error}"))?;
    let mut command = std::process::Command::new(exe);
    command.arg("collect").arg("--background");
    for path in paths {
        command.arg("--input").arg(path);
    }
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|error| error.to_string())
}

/// One collect at a time, owned by an OS lock on an open file descriptor.
/// The descriptor, not the file's mtime or continued existence, is the
/// ownership record: a live holder is never taken over, and process death
/// closes the descriptor and releases the lock. The path is only a
/// rendezvous for that descriptor and may remain after its owner exits.
struct Lock {
    // Held for this value's whole lifetime; dropping it unlocks and closes.
    _file: std::fs::File,
}

impl Lock {
    /// The lock, or `None` when another collect holds it: said, unless the
    /// caller is the background one, which says nothing.  Unsupported
    /// platforms return an error rather than falling back to mtime or a
    /// check-then-create race.
    fn take(path: &Path, background: bool) -> Result<Option<Self>> {
        #[cfg(not(unix))]
        {
            let _ = (path, background);
            anyhow::bail!("collect locks are unsupported on this platform; no collect was started")
        }
        #[cfg(unix)]
        {
            // Re-check after locking and retry a bounded number of times when
            // the path was already replaced. This detects a replacement visible
            // at the check; advisory opens follow symlinks, and a non-cooperating
            // replacement after the check remains outside the cooperating-
            // collector threat model rather than being claimed impossible.
            for _ in 0..8 {
                let file = std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .open(path)
                    .with_context(|| format!("{} cannot be locked", path.display()))?;
                match file.try_lock() {
                    Ok(()) if same_file(path, &file) => {
                        return Ok(Some(Self { _file: file }));
                    }
                    Ok(()) => {
                        // The locked inode is no longer the path's inode.
                        // Dropping it releases the lock; never enter on it.
                    }
                    Err(std::fs::TryLockError::WouldBlock) => {
                        if !background {
                            crate::diagnostic(
                                75,
                                "vessa collect: a collect is running already",
                                Some(&clean(&format!(
                                    "its snapshot is the next one ({})",
                                    path.display()
                                ))),
                            );
                        }
                        return Ok(None);
                    }
                    Err(std::fs::TryLockError::Error(error)) => {
                        return Err(error)
                            .with_context(|| format!("{} cannot be locked", path.display()));
                    }
                }
            }
            anyhow::bail!("{} changed repeatedly while being locked", path.display())
        }
    }
}

/// Whether `path` still names the exact inode locked by `file` at this check.
/// It detects an already-visible replacement; a later non-cooperating path
/// replacement is the documented limitation. Mtime plays no part.
#[cfg(unix)]
fn same_file(path: &Path, file: &std::fs::File) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    let Ok(at_path) = std::fs::metadata(path) else {
        return false;
    };
    let Ok(held) = file.metadata() else {
        return false;
    };
    at_path.dev() == held.dev() && at_path.ino() == held.ino()
}

#[cfg(unix)]
impl Drop for Lock {
    fn drop(&mut self) {
        // Release this inode's lock explicitly before closing the descriptor.
        // A different thread can fork between open and exec; close-only drop
        // can otherwise leave a transient reference in that child until exec.
        // This unlocks only the descriptor this owner held, never a successor's
        // replacement inode. Process death still relies on the OS close.
        let _ = self._file.unlock();
    }
}

// Lock deliberately has no unlink-on-drop cleanup. An inode check followed by
// remove_file would still be a race: a successor could replace the path between
// the check and the unlink. Leaving the rendezvous file in place makes an old
// owner unable to remove a successor's lock at all; unlocking and closing
// `_file` releases the OS lock, and the next collector can lock the same inode.

#[cfg(test)]
mod tests {
    use super::*;

    /// D-18's successor-cleanup regression with a legal new precondition:
    /// the rendezvous path is replaced, rather than a live lock being taken
    /// over by mtime.  The old descriptor must not unlink the successor's
    /// inode or release its busy state.
    #[cfg(unix)]
    #[test]
    fn an_old_owner_cannot_unlink_a_replaced_successors_lock() {
        let root = std::env::temp_dir().join(format!(
            "vessa-lock-successor-{}-{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("collect.lock");
        let old = Lock::take(&path, true).unwrap().unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - Duration::from_secs(11 * 60))
            .unwrap();
        assert!(
            Lock::take(&path, true).unwrap().is_none(),
            "mtime must never take a live holder's lock over"
        );

        // Simulate stale cleanup replacing the rendezvous path.  The old
        // descriptor still holds the retired inode; the successor holds the
        // new one.  No collector critical sections overlap in this unit
        // scenario: these are lock owners only.
        let retired = root.join("retired.lock");
        std::fs::rename(&path, &retired).unwrap();
        let successor = Lock::take(&path, true).unwrap().unwrap();
        drop(old);
        assert!(path.exists(), "the old owner unlinked its successor's path");
        assert!(
            Lock::take(&path, true).unwrap().is_none(),
            "the successor's OS lock must still be busy after the old owner exits"
        );

        // Once the successor releases its descriptor, the remaining file is
        // recoverable; no mtime judgment is involved.
        drop(successor);
        let recovered = Lock::take(&path, true).unwrap().unwrap();
        drop(recovered);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A fork can temporarily share the open file description with a child.
    /// Normal owner exit must explicitly unlock it rather than leaving the
    /// lock referenced by that duplicate until the child execs or exits.
    #[cfg(unix)]
    #[test]
    fn drop_unlocks_even_when_a_duplicated_descriptor_remains() {
        let root = std::env::temp_dir().join(format!(
            "vessa-lock-duplicate-{}-{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("collect.lock");
        let owner = Lock::take(&path, true).unwrap().unwrap();
        let duplicate = owner._file.try_clone().unwrap();
        drop(owner);

        let recovered = Lock::take(&path, true)
            .unwrap()
            .expect("dropping the owner must unlock despite the duplicate descriptor");
        drop(recovered);
        drop(duplicate);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_owner_is_read_from_github_urls_only() {
        for (url, owner) in [
            ("https://github.com/acme/demo.git", Some("acme")),
            ("git@github.com:acme/demo.git", Some("acme")),
            ("ssh://git@github.com/acme/demo", Some("acme")),
            ("https://gitlab.com/acme/demo.git", None),
        ] {
            assert_eq!(github_owner(url).unwrap().as_deref(), owner, "{url}");
        }
        // github.com with no owner, or no repository, is said; a host that
        // only contains the name is another host.
        for url in [
            "https://github.com/",
            "https://github.com/acme",
            "git@github.com:acme/",
            "git@github.com:acme user:other/demo.git",
            "https://github.com/ac%20me/demo",
        ] {
            assert!(github_owner(url).is_err(), "{url}");
        }
        for url in [
            "https://www.github.com/acme/demo",
            "https://git.example.org/github.com/demo.git",
            "git@notgithub.com:acme/demo.git",
            "https://github.com.evil.example/acme/demo",
        ] {
            assert_eq!(github_owner(url).unwrap(), None, "{url}");
        }
        for url in [
            "ssh://git@github.com:22/acme/demo",
            "ssh://git@ssh.github.com:443/acme/demo.git",
        ] {
            assert_eq!(github_owner(url).unwrap().as_deref(), Some("acme"), "{url}");
        }
        // A token in the URL is read past and never repeated.
        assert_eq!(
            github_owner("https://x-access-token:SECRET@github.com/acme/demo.git")
                .unwrap()
                .as_deref(),
            Some("acme")
        );
        let why = github_owner("https://user:SECRET@github.com/").unwrap_err();
        assert!(!why.contains("SECRET") && !why.contains("user"), "{why}");
    }

    /// git reads its own config: a quoted URL and comments, which a parser
    /// of vessa's own missed, give the owner; no origin gives none.
    #[cfg(unix)]
    #[test]
    fn git_reads_origin_however_the_config_spells_it() {
        let repo = std::env::temp_dir().join(format!("vessa-origin-{}", std::process::id()));
        std::fs::create_dir_all(&repo).unwrap();
        std::process::Command::new("git")
            .args(["init", "--quiet"])
            .current_dir(&repo)
            .output()
            .unwrap();
        assert_eq!(origin_url(&repo).unwrap(), None);
        let config = repo.join(".git/config");
        let mut text = std::fs::read_to_string(&config).unwrap();
        text.push_str(
            "[Remote \"origin\"] # the team's\n\turl = \"git@github.com:acme/demo.git\" ; quoted\n",
        );
        std::fs::write(&config, text).unwrap();
        let url = origin_url(&repo).unwrap().unwrap();
        assert_eq!(github_owner(&url).unwrap().as_deref(), Some("acme"));
        // An alias git rewrites with `insteadOf` is where a fetch goes.
        let mut text = std::fs::read_to_string(&config).unwrap();
        text = text.replace("git@github.com:acme/demo.git", "gh:beta/demo.git");
        text.push_str("[url \"git@github.com:\"]\n\tinsteadOf = gh:\n");
        std::fs::write(&config, text).unwrap();
        let url = origin_url(&repo).unwrap().unwrap();
        assert_eq!(github_owner(&url).unwrap().as_deref(), Some("beta"));
        std::fs::remove_dir_all(repo).unwrap();
    }

    /// The search API's answer: `items` with the counts GitHub gives.
    fn answer(items: &[&serde_json::Value]) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "total_count": items.len(), "incomplete_results": false, "items": items
        }))
        .unwrap()
    }

    /// Every field of a pull request is read as GitHub names it; one that
    /// is missing or of another type is said, never a default.
    #[test]
    fn a_pull_request_vessa_cannot_read_is_said_never_defaulted() {
        let whole = serde_json::json!({
            "user": {"login": "dima"}, "draft": true, "number": 7,
            "repository_url": "https://api.github.com/repos/acme/demo",
            "title": "Enrol", "updated_at": "2026-12-02T00:00:00Z",
            "html_url": "https://github.com/acme/demo/pull/7"
        });
        let read = search(&answer(&[&whole])).unwrap();
        assert_eq!((read.pull_requests.len(), read.unreadable), (1, 0));
        assert!(read.pull_requests[0].draft);
        assert_eq!(read.pull_requests[0].repository, "acme/demo");
        for field in [
            "draft",
            "title",
            "user",
            "number",
            "updated_at",
            "html_url",
            "repository_url",
        ] {
            let mut broken = whole.clone();
            broken.as_object_mut().unwrap().remove(field);
            let read = search(&answer(&[&whole, &broken])).unwrap();
            assert_eq!(
                (read.pull_requests.len(), read.unreadable),
                (1, 1),
                "without {field}"
            );
        }
        let mut odd = whole.clone();
        odd["draft"] = serde_json::json!("yes");
        assert_eq!(search(&answer(&[&odd])).unwrap().unreadable, 1);
        // A time that is not RFC 3339 is unreadable; one in another offset
        // is read as UTC, so the order is the time's.
        let mut undated = whole.clone();
        undated["updated_at"] = serde_json::json!("yesterday");
        assert_eq!(search(&answer(&[&undated])).unwrap().unreadable, 1);
        let mut later = whole.clone();
        later["number"] = serde_json::json!(8);
        later["updated_at"] = serde_json::json!("2026-12-02T01:30:00+02:00");
        let mut earlier = whole.clone();
        earlier["updated_at"] = serde_json::json!("2026-12-01T23:00:00Z");
        let read = search(&answer(&[&earlier, &later])).unwrap().pull_requests;
        // 01:30+02:00 is 23:30 UTC the day before: after 23:00.
        assert_eq!(read[0].number, 8);
        assert_eq!(read[0].updated_at, "2026-12-01T23:30:00+00:00");
        // Half a second later is later.
        let mut whole_second = whole.clone();
        whole_second["number"] = serde_json::json!(1);
        let mut half_past = whole.clone();
        half_past["number"] = serde_json::json!(2);
        half_past["updated_at"] = serde_json::json!("2026-12-02T00:00:00.5Z");
        let read = search(&answer(&[&whole_second, &half_past]))
            .unwrap()
            .pull_requests;
        assert_eq!(read[0].number, 2);
        // Not the API's answer at all: an error.
        assert!(search(b"[]").is_err());
        assert!(search(b"{\"items\": []}").is_err(), "no counts");
    }

    /// GitHub's own word that its results are incomplete, or that it has
    /// more than it gave, is kept: never read as the whole.
    #[test]
    fn an_incomplete_or_longer_search_is_kept_as_such() {
        let item = serde_json::json!({
            "user": {"login": "dima"}, "draft": false, "number": 7,
            "repository_url": "https://api.github.com/repos/acme/demo",
            "title": "Enrol", "updated_at": "2026-12-02T00:00:00Z",
            "html_url": "https://github.com/acme/demo/pull/7"
        });
        let partial = serde_json::to_vec(&serde_json::json!({
            "total_count": 250, "incomplete_results": true, "items": [item]
        }))
        .unwrap();
        let read = search(&partial).unwrap();
        assert!(read.incomplete);
        assert_eq!(read.total, 250);
    }

    /// With more than one owner, a row names its owner: two `demo#7` of
    /// two owners are two pull requests.
    #[test]
    fn rows_name_the_owner_when_more_than_one_was_asked() {
        let pr = |owner: &str| OpenPr {
            repository: format!("{owner}/demo"),
            number: 7,
            author: "dima".into(),
            draft: false,
            title: "Enrol".into(),
            updated_at: "2026-12-02T00:00:00Z".into(),
            url: String::new(),
        };
        let as_of = parse("2026-12-02T01:00:00Z").unwrap();
        let one = Now {
            owners: vec!["acme".into()],
            pull_requests: vec![pr("acme")],
            more: false,
            total: None,
            warning: None,
        };
        assert!(now_text(&one, as_of).contains("  demo#7  dima"));
        // An owner from a clone's config is cleaned before it is printed.
        let odd = Now {
            owners: vec!["ac\u{1b}[2Jme".into()],
            pull_requests: vec![],
            more: false,
            total: None,
            warning: None,
        };
        assert!(!now_text(&odd, as_of).contains('\u{1b}'));
        let two = Now {
            owners: vec!["acme".into(), "beta".into()],
            pull_requests: vec![pr("acme"), pr("beta")],
            more: false,
            total: None,
            warning: None,
        };
        let said = now_text(&two, as_of);
        assert!(
            said.contains("acme/demo#7") && said.contains("beta/demo#7"),
            "{said}"
        );
    }

    /// A program that does not answer in time is stopped and said.
    #[cfg(unix)]
    #[test]
    fn a_program_that_hangs_is_stopped_and_said() {
        let started = std::time::Instant::now();
        let mut sleeper = std::process::Command::new("sleep");
        sleeper.arg("5");
        let said = output_within(sleeper, Duration::from_millis(200));
        assert!(said.is_err_and(|why| why.contains("did not answer")));
        assert!(started.elapsed() < Duration::from_secs(3));
        // A child that keeps the pipe open after the program ended.
        let started = std::time::Instant::now();
        let mut held = std::process::Command::new("sh");
        held.args(["-c", "sleep 5 & echo hi"]);
        let said = output_within(held, Duration::from_millis(300));
        assert!(said.is_err_and(|why| why.contains("output did not")));
        assert!(started.elapsed() < Duration::from_secs(3));
        let mut echo = std::process::Command::new("echo");
        echo.arg("hi");
        let out = output_within(echo, Duration::from_secs(5)).unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "hi");
    }

    /// WP-03B (ratified 2026-12-27): a child that writes past the cap is
    /// stopped and said at the cap — not read whole, not waited out to the
    /// deadline. The cap removed, the flood is read whole and this goes red.
    #[cfg(unix)]
    #[test]
    fn a_program_that_floods_is_stopped_at_the_cap_and_said() {
        // Over the cap: stopped early with the cap said, not at the deadline.
        let started = std::time::Instant::now();
        let mut flood = std::process::Command::new("sh");
        flood.args(["-c", "yes x | head -c 2000000"]);
        let said = output_within(flood, Duration::from_secs(30));
        match said {
            Err(why) => assert!(why.contains("wrote more than"), "{why}"),
            Ok(out) => panic!("the flood was read whole: {} bytes", out.stdout.len()),
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "stopped at the cap, not waited out to the deadline"
        );
        // Exactly at the cap: read whole, not refused.
        let mut exact = std::process::Command::new("sh");
        exact.args(["-c", &format!("head -c {} /dev/zero", OUTPUT_CAP)]);
        let out = output_within(exact, Duration::from_secs(30)).unwrap();
        assert_eq!(out.stdout.len(), OUTPUT_CAP);
        // One past the cap: refused.
        let mut over = std::process::Command::new("sh");
        over.args(["-c", &format!("head -c {} /dev/zero", OUTPUT_CAP + 1)]);
        let said = output_within(over, Duration::from_secs(30));
        match said {
            Err(why) => assert!(why.contains("wrote more than"), "{why}"),
            Ok(out) => panic!(
                "one past the cap was read whole: {} bytes",
                out.stdout.len()
            ),
        }
    }

    /// A repo state as `repo_state` starts it, for the mapping tests.
    fn fresh_state() -> RepoState {
        RepoState {
            traces: Vec::new(),
            trace_warning: None,
            name: "demo".to_owned(),
            root: "/tmp/demo".to_owned(),
            remote: None,
            branch: None,
            commit: None,
            proof: "unknown".to_owned(),
            reason: None,
            ahead: None,
            behind: None,
            warning: None,
            evidence_gaps: Vec::new(),
        }
    }

    /// A v2 commit document with the given verdict and evidence gaps.
    fn v2(verdict: &str, gaps: serde_json::Value) -> serde_json::Value {
        serde_json::json!({
            "schema": "sykli-commit-status.v2", "commit": "abc123",
            "verdict": verdict, "conflict": null, "evidence_gaps": gaps
        })
    }

    fn gap(code: &str, affects_current: bool, message: &str) -> serde_json::Value {
        serde_json::json!({
            "code": code, "run": "run-1", "record": "rcpt-0001.json",
            "path": null, "scope": "tree", "affects_current": affects_current,
            "message": message
        })
    }

    /// The v2 mapping is the ratified token table, tested at the judge
    /// level: each token becomes the proof of the same name.
    #[test]
    fn judge_v2_maps_each_ratified_token() {
        for verdict in [
            "proven", "failed", "none", "pending", "conflict", "partial", "stale",
        ] {
            let mut state = fresh_state();
            judge_v2(&v2(verdict, serde_json::json!([])), &mut state)
                .unwrap_or_else(|why| panic!("{verdict}: {why}"));
            assert_eq!(state.proof, verdict, "{verdict}");
            assert!(state.warning.is_none(), "{verdict}");
            assert!(state.evidence_gaps.is_empty(), "{verdict}");
        }
    }

    /// A current-affecting gap forces `unknown` whatever the verdict says,
    /// and the readable words stay beside it.
    #[test]
    fn judge_v2_forces_unknown_on_a_current_gap_and_keeps_the_readable_words() {
        let mut document = v2(
            "conflict",
            serde_json::json!([gap(
                "unreadable_receipt",
                true,
                "the receipt cannot be read"
            )]),
        );
        document["conflict"] = serde_json::json!("a pass no run recorded, and a failure");
        let mut state = fresh_state();
        judge_v2(&document, &mut state).unwrap();
        assert_eq!(state.proof, "unknown");
        assert_eq!(
            state.reason.as_deref(),
            Some("a pass no run recorded, and a failure")
        );
        assert_eq!(
            state.warning.as_deref(),
            Some("run run-1 record rcpt-0001.json: the receipt cannot be read")
        );
        assert_eq!(state.evidence_gaps.len(), 1);
        assert_eq!(state.evidence_gaps[0].code, "unreadable_receipt");
        assert!(state.evidence_gaps[0].affects_current);
    }

    /// A gap that affects only history stays visible beside a readable
    /// proof, without a warning.
    #[test]
    fn judge_v2_keeps_historical_gaps_visible_without_a_warning() {
        let mut state = fresh_state();
        judge_v2(
            &v2(
                "proven",
                serde_json::json!([gap(
                    "unreadable_journal",
                    false,
                    "an old journal cannot be read"
                )]),
            ),
            &mut state,
        )
        .unwrap();
        assert_eq!(state.proof, "proven");
        assert!(state.warning.is_none());
        assert_eq!(
            state.reason.as_deref(),
            Some("run run-1 record rcpt-0001.json: an old journal cannot be read")
        );
        assert_eq!(state.evidence_gaps.len(), 1);
        assert!(!state.evidence_gaps[0].affects_current);
    }

    /// A partial reason comes from explicit data or the ratified text.
    #[test]
    fn judge_v2_partial_falls_back_to_the_ratified_text() {
        let mut state = fresh_state();
        judge_v2(&v2("partial", serde_json::json!([])), &mut state).unwrap();
        assert_eq!(state.proof, "partial");
        assert_eq!(
            state.reason.as_deref(),
            Some("partial proof; reason unknown")
        );
        // Explicit data is used as it is, not replaced by the fallback.
        let mut document = v2("partial", serde_json::json!([]));
        document["conflict"] = serde_json::json!("only the fmt task proved");
        let mut state = fresh_state();
        judge_v2(&document, &mut state).unwrap();
        assert_eq!(state.reason.as_deref(), Some("only the fmt task proved"));
        // A gap that affects only history never suppresses the ratified
        // text and never stands in as the reason: it is appended after
        // it (first independent review, blocking).
        let mut state = fresh_state();
        judge_v2(
            &v2(
                "partial",
                serde_json::json!([gap(
                    "unreadable_journal",
                    false,
                    "an old journal cannot be read"
                )]),
            ),
            &mut state,
        )
        .unwrap();
        assert_eq!(state.proof, "partial");
        assert!(state.warning.is_none());
        assert_eq!(
            state.reason.as_deref(),
            Some(
                "partial proof; reason unknown; run run-1 record rcpt-0001.json: an old journal cannot be read"
            )
        );
    }

    /// `unknown` is never quiet: without a current-affecting gap to
    /// explain it, vessa's own word for it is the warning, and everything
    /// readable stays visible beside it.
    #[test]
    fn judge_v2_unknown_without_a_current_cause_is_a_warning() {
        // Unknown with nothing said why.
        let mut state = fresh_state();
        judge_v2(&v2("unknown", serde_json::json!([])), &mut state).unwrap();
        assert_eq!(state.proof, "unknown");
        assert_eq!(
            state.warning.as_deref(),
            Some("sykli says the proof is unknown without saying why")
        );
        // Unknown with only historical gaps: they do not explain the
        // current unknown, so the warning stands and they stay visible.
        let mut state = fresh_state();
        judge_v2(
            &v2(
                "unknown",
                serde_json::json!([gap(
                    "unreadable_journal",
                    false,
                    "an old journal cannot be read"
                )]),
            ),
            &mut state,
        )
        .unwrap();
        assert_eq!(state.proof, "unknown");
        assert_eq!(
            state.warning.as_deref(),
            Some("sykli says the proof is unknown without saying why")
        );
        assert_eq!(
            state.reason.as_deref(),
            Some("run run-1 record rcpt-0001.json: an old journal cannot be read")
        );
        assert_eq!(state.evidence_gaps.len(), 1);
        // Unknown with a current gap maps: the gap is the warning.
        let mut state = fresh_state();
        judge_v2(
            &v2(
                "unknown",
                serde_json::json!([gap("unreadable_run", true, "the run cannot be read")]),
            ),
            &mut state,
        )
        .unwrap();
        assert_eq!(state.proof, "unknown");
        assert_eq!(
            state.warning.as_deref(),
            Some("run run-1 record rcpt-0001.json: the run cannot be read")
        );
    }

    /// What the mapping cannot read fails closed, at the judge level.
    #[test]
    fn judge_v2_refuses_what_it_cannot_read() {
        for (document, expected) in [
            (
                v2("probably", serde_json::json!([])),
                "is not one vessa knows",
            ),
            (
                serde_json::json!({"schema": "sykli-commit-status.v2", "commit": "abc123",
                                   "verdict": "proven", "conflict": null}),
                "does not say its evidence gaps",
            ),
            (
                v2("proven", serde_json::json!(["not an object"])),
                "is not an object",
            ),
            (
                v2("proven", serde_json::json!([{"code": "unreadable_run"}])),
                "has no scope",
            ),
            (
                v2(
                    "proven",
                    serde_json::json!([{"code": "unreadable_run", "scope": "tree", "message": "x"}]),
                ),
                "does not say whether it affects the current proof",
            ),
            (
                v2(
                    "proven",
                    serde_json::json!([{"code": "unreadable_run", "scope": "tree",
                                        "affects_current": false}]),
                ),
                "has no message",
            ),
        ] {
            let mut state = fresh_state();
            let why = judge_v2(&document, &mut state).unwrap_err();
            assert!(why.contains(expected), "{expected}: {why}");
        }
    }

    /// A gap entry is read field by field, fail-closed on what the mapping
    /// depends on, lenient on the optional identifiers.
    #[test]
    fn read_gap_reads_the_ratified_fields() {
        let read = read_gap(&gap(
            "unreadable_receipt",
            true,
            "the receipt cannot be read",
        ))
        .unwrap();
        assert_eq!(read.code, "unreadable_receipt");
        assert_eq!(read.run.as_deref(), Some("run-1"));
        assert_eq!(read.record.as_deref(), Some("rcpt-0001.json"));
        assert_eq!(read.path, None);
        assert_eq!(read.scope, "tree");
        assert!(read.affects_current);
        assert_eq!(read.message, "the receipt cannot be read");
        // The optional identifiers may be absent.
        let bare = serde_json::json!({
            "code": "evaluation_error", "scope": "clone-unknown",
            "affects_current": true, "message": "the store cannot be read"
        });
        let read = read_gap(&bare).unwrap();
        assert_eq!(read.run, None);
        assert_eq!(read.record, None);
        assert_eq!(read.scope, "clone-unknown");
    }

    /// A gap is said with its safe identifiers, in sykli's own shape.
    #[test]
    fn gap_line_names_the_safe_identifiers() {
        let mut gap = read_gap(&gap("unreadable_run", true, "cannot be read")).unwrap();
        assert_eq!(
            gap_line(&gap),
            "run run-1 record rcpt-0001.json: cannot be read"
        );
        gap.record = None;
        assert_eq!(gap_line(&gap), "run run-1: cannot be read");
        gap.run = None;
        gap.record = Some("rcpt-0001.json".to_owned());
        assert_eq!(gap_line(&gap), "record rcpt-0001.json: cannot be read");
        gap.record = None;
        assert_eq!(gap_line(&gap), "cannot be read");
    }

    /// WP-07B, LOCK-004: publication is no-follow. A pre-planted symlink at
    /// the temporary's name is refused, never followed, and the write goes
    /// to the next attempt; the victim behind the symlink is untouched.
    /// Planted at both the previous publication's name and the first
    /// attempt's name now, so the previous code fails this test by writing
    /// through its symlink into the victim.
    #[cfg(unix)]
    #[test]
    fn publication_refuses_a_planted_symlink() {
        let root = std::env::temp_dir().join(format!(
            "vessa-publish-symlink-{}-{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let target = root.join("collected.json");
        std::fs::write(&target, b"{\"old\":true}").unwrap();
        let victim_old_name = root.join("victim-old");
        let victim_new_name = root.join("victim-new");
        std::fs::write(&victim_old_name, b"keep-old").unwrap();
        std::fs::write(&victim_new_name, b"keep-new").unwrap();
        let pid = std::process::id();
        std::os::unix::fs::symlink(
            &victim_old_name,
            root.join(format!("collected.json.tmp-{pid}")),
        )
        .unwrap();
        std::os::unix::fs::symlink(
            &victim_new_name,
            root.join(format!("collected.json.tmp-{pid}-0")),
        )
        .unwrap();
        write(&target, b"{\"new\":true}").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"{\"new\":true}");
        assert_eq!(std::fs::read(&victim_old_name).unwrap(), b"keep-old");
        assert_eq!(std::fs::read(&victim_new_name).unwrap(), b"keep-new");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// WP-07B, LOCK-004: concurrent writers never share a temporary name,
    /// so neither clobbers the other's; every publication completes, the
    /// final content is one whole document, and no temporary is left. The
    /// previous code named the temporary by pid alone, so two threads of one
    /// process shared it and failed this test.
    #[test]
    fn concurrent_writers_do_not_clobber_siblings() {
        let root = std::env::temp_dir().join(format!(
            "vessa-publish-concurrent-{}-{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let target = root.join("digest.json");
        std::fs::write(&target, b"{\"v\":-1}").unwrap();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let mut handles = Vec::new();
        for writer in 0..2u8 {
            let barrier = barrier.clone();
            let target = target.clone();
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                let mut results = Vec::new();
                for i in 0..25 {
                    // Different lengths per writer, so an interleaved
                    // temporary would show as a mixture.
                    let payload = format!(
                        "{{\"writer\":{writer},\"i\":{i},\"pad\":\"{}\"}}",
                        "x".repeat(20 + writer as usize * 40)
                    );
                    results.push(write(&target, payload.as_bytes()).is_ok());
                }
                results
            }));
        }
        let mut all_ok = true;
        for handle in handles {
            all_ok &= handle.join().unwrap().into_iter().all(|ok| ok);
        }
        assert!(all_ok, "a concurrent publication failed");
        let final_text = std::fs::read_to_string(&target).unwrap();
        let parsed: serde_json::Value =
            serde_json::from_str(&final_text).unwrap_or_else(|_| panic!("mixture: {final_text}"));
        assert!(parsed["writer"].is_u64(), "mixture: {final_text}");
        let leftovers: Vec<String> = std::fs::read_dir(&root)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".tmp-"))
            .collect();
        assert!(leftovers.is_empty(), "leftovers: {leftovers:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// WP-07B, LOCK-004: a reader never sees a partial file — every read
    /// during repeated publication is one complete document, old or new.
    #[test]
    fn readers_see_old_or_new_complete_content() {
        let root = std::env::temp_dir().join(format!(
            "vessa-publish-readers-{}-{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let target = root.join("collected.json");
        std::fs::write(&target, b"{\"v\":0}").unwrap();
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let writer = {
            let done = done.clone();
            let target = target.clone();
            std::thread::spawn(move || {
                for v in 1..60 {
                    write(&target, format!("{{\"v\":{v}}}").as_bytes()).unwrap();
                }
                done.store(true, std::sync::atomic::Ordering::SeqCst);
            })
        };
        let mut reads = 0;
        // Bounded, so a writer that panics fails this test instead of
        // hanging it forever (second independent review, look).
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !done.load(std::sync::atomic::Ordering::SeqCst) {
            assert!(
                std::time::Instant::now() < deadline,
                "the writer did not finish; the reader would hang"
            );
            // A read that fails is a failure of the guarantee, not a skip:
            // atomic rename means the path always resolves to old or new.
            let text = std::fs::read_to_string(&target)
                .unwrap_or_else(|error| panic!("read failed during publication: {error}"));
            let parsed: serde_json::Value =
                serde_json::from_str(&text).unwrap_or_else(|_| panic!("partial read: {text:?}"));
            assert!(parsed["v"].is_u64(), "mixture: {text}");
            reads += 1;
        }
        writer.join().unwrap();
        assert!(reads > 0, "the reader never read during publication");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// WP-07B, LOCK-004 with D-16: a render failure is an error naming the
    /// cursor standing still — never a panic — and no cursor file appears;
    /// a successful render publishes it.
    #[test]
    fn a_render_failure_leaves_the_cursor_untouched() {
        struct Failing;
        impl std::io::Write for Failing {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "closed",
                ))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "closed",
                ))
            }
        }
        let root = std::env::temp_dir().join(format!(
            "vessa-publish-cursor-{}-{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let cursor = root.join("digest.json");
        let error =
            emit_text_digest(&mut Failing, "header", "text", Some((&cursor, b"{}"))).unwrap_err();
        assert!(error.to_string().contains("cursor did not move"), "{error}");
        assert!(
            !cursor.exists(),
            "the cursor must not advance past a failed render"
        );
        let mut out = Vec::new();
        emit_text_digest(&mut out, "header", "text", Some((&cursor, b"{}"))).unwrap();
        assert_eq!(std::fs::read(&cursor).unwrap(), b"{}");
        assert!(String::from_utf8(out).unwrap().contains("header"));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// D-16: a JSON render failure is an error returned, never a panic.
    #[test]
    fn a_json_render_failure_is_an_error_not_a_panic() {
        struct Failing;
        impl std::io::Write for Failing {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "closed",
                ))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let result = write_json_digest(&mut Failing, &serde_json::json!({"a": 1}));
        assert!(result.is_err(), "a failed JSON render must be an error");
    }

    /// First independent review, look: the permission carry-over must not
    /// follow a destination symlink to its referent — the referent's
    /// permissions could grant unintended access to the published file.
    /// The previous code used `metadata`, which follows the symlink, so it
    /// fails this test by copying the referent's mode onto the publication.
    #[cfg(unix)]
    #[test]
    fn permission_carryover_does_not_follow_a_destination_symlink() {
        use std::os::unix::fs::PermissionsExt as _;
        let root = std::env::temp_dir().join(format!(
            "vessa-publish-symlink-perms-{}-{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let victim = root.join("victim");
        std::fs::write(&victim, b"secret").unwrap();
        std::fs::set_permissions(&victim, std::fs::Permissions::from_mode(0o777)).unwrap();
        let target = root.join("collected.json");
        std::os::unix::fs::symlink(&victim, &target).unwrap();
        write(&target, b"{\"new\":true}").unwrap();
        // The rename replaced the symlink itself; the referent is untouched.
        assert_eq!(std::fs::read(&victim).unwrap(), b"secret");
        assert_eq!(
            std::fs::metadata(&victim).unwrap().permissions().mode() & 0o777,
            0o777,
            "the referent's own permissions changed"
        );
        let published = std::fs::metadata(&target).unwrap().permissions().mode() & 0o777;
        assert_ne!(
            published, 0o777,
            "the referent's permissions were copied through the symlink"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod cursor_tests {
    //! WP-10's CUR-001..CUR-008 vectors, driven through `digest_inner` with
    //! the terminal, the watcher, the clock and the writer injected, so the
    //! frontier's advancing path — which a piped test process can never
    //! reach — is tested end to end at the file level.
    use super::*;

    const T0: &str = "2026-12-28T12:00:00+00:00";

    fn at(minutes: i64) -> chrono::DateTime<chrono::Utc> {
        parse(T0).unwrap() + chrono::TimeDelta::minutes(minutes)
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "vessa-wp10-{name}-{}-{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Write a v4 snapshot at `as_of` holding `sessions`, each
    /// `(agent, id, last_at, cwd)`, into `dir`.
    fn snapshot(
        dir: &Path,
        as_of: chrono::DateTime<chrono::Utc>,
        sessions: &[(&str, &str, chrono::DateTime<chrono::Utc>, &str)],
        unplaced: usize,
    ) {
        let sessions: Vec<serde_json::Value> = sessions
            .iter()
            .map(|(agent, id, last_at, cwd)| {
                serde_json::json!({
                    "agent": agent, "id": id, "key": format!("{agent}/{id}"),
                    "started_at": null, "last_at": last_at.to_rfc3339(),
                    "subagents": 0, "cwd": cwd, "limitations": 0,
                })
            })
            .collect();
        std::fs::write(
            dir.join("collected.json"),
            serde_json::to_string(&serde_json::json!({
                "schema": "vessa-collected.v4", "at": as_of.to_rfc3339(),
                "sessions": sessions, "unplaced": unplaced, "dropped_older": 0,
                "warnings": [], "waiting": 0,
                "now": {"owners": [], "pull_requests": [], "more": false,
                        "total": null, "warning": null},
            }))
            .unwrap(),
        )
        .unwrap();
    }

    /// A catch-up digest at a terminal, with a person watching.
    fn run(dir: &Path, now: chrono::DateTime<chrono::Utc>, tty: bool) -> (i32, String) {
        let mut out = Vec::new();
        let code = digest_inner(
            dir,
            &[],
            None,
            true,
            false,
            tty,
            true,
            false,
            Some(now),
            &mut out,
        )
        .expect("the digest runs");
        (code, String::from_utf8(out).unwrap())
    }

    fn cursor_file(dir: &Path) -> Option<serde_json::Value> {
        std::fs::read_to_string(dir.join("digest.json"))
            .ok()
            .map(|text| serde_json::from_str(&text).unwrap())
    }

    /// CUR-001 and CUR-003: activity exactly at the snapshot's time is shown
    /// once, and the high-water mark is the snapshot's time, never the run's
    /// clock — so the next digest neither loses nor silently duplicates it.
    #[test]
    fn cur001_boundary_shown_once_and_cur003_high_water_is_the_snapshots_time() {
        let dir = temp("cur001");
        snapshot(&dir, at(0), &[("claude", "a", at(0), "/work/alpha")], 0);
        // The run's clock is five minutes past the snapshot: the cursor must
        // not advance to it.
        let (code, text) = run(&dir, at(5), true);
        assert_eq!(code, 0, "{text}");
        assert!(text.contains("alpha"), "{text}");
        let cursor = cursor_file(&dir).expect("a terminal catch-up advances the frontier");
        assert_eq!(cursor["schema"], "vessa-digest-cursor.v2");
        assert_eq!(
            cursor["high_water"],
            at(0).to_rfc3339(),
            "CUR-003: the high-water mark is the snapshot's time, never the run's clock"
        );
        assert_eq!(
            cursor["shown"],
            serde_json::json!({"claude/a": at(0).to_rfc3339()})
        );
        // The next digest over the same snapshot shows nothing new and does
        // not duplicate the boundary session.
        let (code, text) = run(&dir, at(10), true);
        assert_eq!(code, 0, "{text}");
        assert!(text.contains("no new sessions"), "{text}");
        assert!(
            !text.contains("alpha"),
            "CUR-001: no silent duplicate: {text}"
        );
        assert!(!text.contains("by agent"), "{text}");
        assert_eq!(
            cursor_file(&dir).unwrap()["high_water"],
            at(0).to_rfc3339(),
            "the cursor never moves backwards"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// CUR-002: the LIVE_WITHIN overlap deduplicates by stable identity, and
    /// simultaneous distinct records are all preserved; activity after the
    /// last high-water mark is shown, never skipped (CUR-003).
    #[test]
    fn cur002_overlap_deduplicates_and_distinct_records_survive() {
        let dir = temp("cur002");
        // Snapshot one: A was active after its collect began, inside the
        // overlap a wall-clock cursor used to duplicate.
        snapshot(&dir, at(0), &[("claude", "a", at(20), "/work/alpha")], 0);
        let (code, text) = run(&dir, at(25), true);
        assert_eq!(code, 0, "{text}");
        assert!(text.contains("alpha"), "{text}");
        // Snapshot two, forty minutes later: A again, and B, C, D — C and D
        // distinct records at the same minute.
        snapshot(
            &dir,
            at(40),
            &[
                ("claude", "a", at(20), "/work/alpha"),
                ("claude", "b", at(35), "/work/beta"),
                ("codex", "c", at(35), "/work/gamma"),
                ("codex", "d", at(35), "/work/delta"),
            ],
            0,
        );
        let (code, text) = run(&dir, at(45), true);
        assert_eq!(code, 0, "{text}");
        assert!(
            !text.contains("alpha"),
            "CUR-002: A is not re-shown: {text}"
        );
        for seen in ["beta", "gamma", "delta"] {
            assert!(text.contains(seen), "CUR-003: no permanent skip: {text}");
        }
        let cursor = cursor_file(&dir).unwrap();
        assert_eq!(cursor["high_water"], at(40).to_rfc3339());
        assert_eq!(
            cursor["shown"],
            serde_json::json!({
                "claude/a": at(20).to_rfc3339(),
                "claude/b": at(35).to_rfc3339(),
                "codex/c": at(35).to_rfc3339(),
                "codex/d": at(35).to_rfc3339(),
            })
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// CUR-004: a render that fails leaves the cursor where it was; a partial
    /// digest and a run with no terminal advance nothing either.
    #[test]
    fn cur004_render_failure_and_partial_digest_move_no_cursor() {
        let dir = temp("cur004");
        snapshot(&dir, at(0), &[("claude", "a", at(0), "/work/alpha")], 0);
        // A writer whose every write fails, as a closed terminal does.
        struct Closed;
        impl std::io::Write for Closed {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "closed",
                ))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut out = Closed;
        let result = digest_inner(
            &dir,
            &[],
            None,
            true,
            false,
            true,
            true,
            false,
            Some(at(5)),
            &mut out,
        );
        assert!(result.is_err(), "a failed render is said as an error");
        assert!(
            cursor_file(&dir).is_none(),
            "CUR-004: the cursor did not move"
        );
        // A partial digest — a session no record places in time — exits 4
        // and advances nothing, even at a terminal with a working render.
        snapshot(&dir, at(0), &[("claude", "a", at(0), "/work/alpha")], 1);
        let (code, text) = run(&dir, at(5), true);
        assert_eq!(code, 4, "{text}");
        assert!(
            cursor_file(&dir).is_none(),
            "a partial digest moves no cursor"
        );
        // A piped run — no terminal — advances nothing either.
        snapshot(&dir, at(0), &[("claude", "a", at(0), "/work/alpha")], 0);
        let (code, _) = run(&dir, at(5), false);
        assert_eq!(code, 0);
        assert!(cursor_file(&dir).is_none(), "no terminal, no advance");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// CUR-005: a legacy cursor imports with its limitation said; one ahead
    /// of the snapshot is a said gap, frozen, never blindly rewound.
    #[test]
    fn cur005_legacy_cursor_imports_said_and_ahead_is_frozen() {
        let dir = temp("cur005");
        snapshot(&dir, at(0), &[("claude", "a", at(-60), "/work/alpha")], 0);
        std::fs::write(
            dir.join("digest.json"),
            serde_json::to_string(&serde_json::json!({
                "schema": "vessa-digest-cursor.v1", "at": at(-180).to_rfc3339(),
                "shown_at": at(-180).to_rfc3339(),
            }))
            .unwrap(),
        )
        .unwrap();
        let (code, text) = run(&dir, at(5), true);
        assert_eq!(code, 0, "{text}");
        assert!(
            text.contains("cursor imported from vessa-digest-cursor.v1"),
            "{text}"
        );
        assert!(text.contains("not replayed"), "{text}");
        assert!(text.contains("alpha"), "{text}");
        let cursor = cursor_file(&dir).unwrap();
        assert_eq!(cursor["schema"], "vessa-digest-cursor.v2");
        assert_eq!(cursor["high_water"], at(0).to_rfc3339());
        assert_eq!(
            cursor["shown"],
            serde_json::json!({"claude/a": at(-60).to_rfc3339()})
        );
        std::fs::remove_dir_all(dir).unwrap();

        // A legacy cursor AHEAD of the snapshot: said, exit 4, frozen.
        let dir = temp("cur005-ahead");
        snapshot(&dir, at(0), &[("claude", "a", at(-60), "/work/alpha")], 0);
        let ahead = serde_json::to_string(&serde_json::json!({
            "schema": "vessa-digest-cursor.v1", "at": at(60).to_rfc3339(),
            "shown_at": at(60).to_rfc3339(),
        }))
        .unwrap();
        std::fs::write(dir.join("digest.json"), &ahead).unwrap();
        let (code, text) = run(&dir, at(65), true);
        assert_eq!(code, 4, "{text}");
        assert!(text.contains("ahead of the snapshot"), "{text}");
        assert_eq!(
            std::fs::read_to_string(dir.join("digest.json")).unwrap(),
            ahead,
            "frozen, never blindly rewound"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// CUR-006: corrupt or foreign-schema state is unreadable, never absent;
    /// a question asked with --since reads no cursor at all.
    #[test]
    fn cur006_corrupt_state_is_said_not_absent() {
        // A corrupt cursor.
        let dir = temp("cur006-cursor");
        snapshot(&dir, at(0), &[("claude", "a", at(-60), "/work/alpha")], 0);
        std::fs::write(dir.join("digest.json"), b"{not json").unwrap();
        let (code, text) = run(&dir, at(5), true);
        assert_eq!(code, 4, "{text}");
        assert!(text.contains("the cursor is unreadable"), "{text}");
        assert!(!text.contains("nothing was collected"), "{text}");
        assert_eq!(
            std::fs::read_to_string(dir.join("digest.json")).unwrap(),
            "{not json",
            "frozen"
        );
        std::fs::remove_dir_all(dir).unwrap();

        // A foreign-schema cursor.
        let dir = temp("cur006-foreign");
        snapshot(&dir, at(0), &[("claude", "a", at(-60), "/work/alpha")], 0);
        std::fs::write(
            dir.join("digest.json"),
            serde_json::to_string(&serde_json::json!({"schema": "other.v9"})).unwrap(),
        )
        .unwrap();
        let (code, text) = run(&dir, at(5), true);
        assert_eq!(code, 4, "{text}");
        assert!(text.contains("the cursor is unreadable"), "{text}");
        std::fs::remove_dir_all(dir).unwrap();

        // A question asked with --since reads no cursor: the corrupt one
        // above does not touch it.
        let dir = temp("cur006-question");
        snapshot(&dir, at(0), &[("claude", "a", at(-60), "/work/alpha")], 0);
        std::fs::write(dir.join("digest.json"), b"{not json").unwrap();
        let mut out = Vec::new();
        let since = at(-120).to_rfc3339();
        let code = digest_inner(
            &dir,
            &[],
            Some(&since),
            true,
            false,
            true,
            true,
            false,
            Some(at(5)),
            &mut out,
        )
        .expect("the question runs");
        assert_eq!(code, 0, "{}", String::from_utf8_lossy(&out));
        let text = String::from_utf8(out).unwrap();
        assert!(
            text.contains("alpha"),
            "a question shows its window: {text}"
        );
        assert!(
            !text.contains("unreadable"),
            "a question reads no cursor: {text}"
        );
        std::fs::remove_dir_all(dir).unwrap();

        // A corrupt snapshot.
        let dir = temp("cur006-snapshot");
        std::fs::write(dir.join("collected.json"), b"{not json").unwrap();
        let (code, text) = run(&dir, at(5), true);
        assert_eq!(code, 4, "{text}");
        assert!(text.contains("the snapshot is unreadable"), "{text}");
        assert!(!text.contains("nothing was collected yet"), "{text}");
        std::fs::remove_dir_all(dir).unwrap();

        // A legacy v3 snapshot is read, with what it did not count said, and
        // its sessions identified by derivation.
        let dir = temp("cur006-legacy");
        std::fs::write(
            dir.join("collected.json"),
            serde_json::to_string(&serde_json::json!({
                "schema": "vessa-collected.v3", "at": at(0).to_rfc3339(),
                "sessions": [{"agent": "claude", "id": "a", "started_at": null,
                              "last_at": at(-60).to_rfc3339(), "subagents": 0,
                              "cwd": "/work/alpha", "limitations": 0}],
                "unplaced": 0, "warnings": [], "waiting": 0,
                "now": {"owners": [], "pull_requests": [], "more": false,
                        "total": null, "warning": null},
            }))
            .unwrap(),
        )
        .unwrap();
        let (code, text) = run(&dir, at(5), true);
        assert_eq!(code, 4, "the legacy warning is a said gap: {text}");
        assert!(text.contains("legacy vessa-collected.v3"), "{text}");
        assert!(
            text.contains("alpha"),
            "the session is read with its derived identity: {text}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// CUR-008: an unavailable clock is a said gap, never a panic.
    #[test]
    fn cur008_unavailable_clock_is_said() {
        let dir = temp("cur008");
        snapshot(&dir, at(0), &[("claude", "a", at(-60), "/work/alpha")], 0);
        let mut out = Vec::new();
        let code = digest_inner(
            &dir,
            &[],
            None,
            true,
            false,
            true,
            true,
            false,
            None,
            &mut out,
        )
        .expect("no panic");
        assert_eq!(code, 4);
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("clock is unavailable"), "{text}");
        assert!(cursor_file(&dir).is_none(), "the cursor did not move");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The frontier stays bounded by the snapshot's own coverage: identities
    /// that aged out are pruned at the next advance.
    #[test]
    fn the_frontier_is_pruned_to_the_snapshots_coverage() {
        let dir = temp("cur-prune");
        snapshot(
            &dir,
            at(0),
            &[
                ("claude", "a", at(-60), "/work/alpha"),
                ("claude", "b", at(-30), "/work/beta"),
            ],
            0,
        );
        let (code, _) = run(&dir, at(5), true);
        assert_eq!(code, 0);
        // The next snapshot no longer holds A: the advance prunes it, and
        // the high-water mark moves to the new snapshot's time over a
        // complete digest that showed nothing new.
        snapshot(&dir, at(40), &[("claude", "b", at(-30), "/work/beta")], 0);
        let (code, text) = run(&dir, at(45), true);
        assert_eq!(code, 0, "{text}");
        let cursor = cursor_file(&dir).unwrap();
        assert_eq!(
            cursor["shown"],
            serde_json::json!({"claude/b": at(-30).to_rfc3339()})
        );
        assert_eq!(cursor["high_water"], at(40).to_rfc3339());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The JSON record carries the frontier's coverage — what was already
    /// shown, what age dropped — and a JSON run moves no cursor.
    #[test]
    fn the_json_record_carries_the_frontiers_coverage() {
        let dir = temp("cur-json");
        // A was active inside the overlap, so it stays in the next window.
        snapshot(&dir, at(0), &[("claude", "a", at(20), "/work/alpha")], 0);
        let (code, _) = run(&dir, at(25), true);
        assert_eq!(code, 0);
        let mut out = Vec::new();
        let code = digest_inner(
            &dir,
            &[],
            None,
            true,
            true,
            false,
            true,
            false,
            Some(at(30)),
            &mut out,
        )
        .expect("the JSON digest runs");
        assert_eq!(code, 0, "{}", String::from_utf8_lossy(&out));
        let record: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(record["schema"], "vessa-digest.v2");
        assert_eq!(
            record["since"],
            (at(0) - LIVE_WITHIN).to_rfc3339(),
            "the window looks back over the overlap: {record}"
        );
        assert_eq!(record["already_shown"], 1, "{record}");
        assert!(record["cursor_gap"].is_null(), "{record}");
        assert_eq!(
            record["sessions"].as_array().unwrap().len(),
            0,
            "catch-up deduplicates: {record}"
        );
        assert_eq!(record["dropped_older"], 0, "{record}");
        assert_eq!(
            cursor_file(&dir).unwrap()["high_water"],
            at(0).to_rfc3339(),
            "a JSON run moves no cursor"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Review finding: deduplicating by identity alone would hide a shown
    /// session's later activity forever. The frontier records the activity
    /// time shown, so activity advanced past it is new and shown again.
    #[test]
    fn a_session_whose_activity_advanced_is_shown_again() {
        let dir = temp("review-advanced");
        snapshot(&dir, at(0), &[("claude", "a", at(-10), "/work/alpha")], 0);
        let (code, text) = run(&dir, at(5), true);
        assert_eq!(code, 0, "{text}");
        assert!(text.contains("alpha"), "{text}");
        // The same session, active again past the time it was shown at.
        snapshot(&dir, at(40), &[("claude", "a", at(30), "/work/alpha")], 0);
        let (code, text) = run(&dir, at(45), true);
        assert_eq!(code, 0, "{text}");
        assert!(
            text.contains("alpha"),
            "later activity in a shown session is new: {text}"
        );
        let cursor = cursor_file(&dir).unwrap();
        assert_eq!(
            cursor["shown"],
            serde_json::json!({"claude/a": at(30).to_rfc3339()})
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Review finding: a session that first appears with activity before the
    /// high-water mark (created during a collect's scan) is not skipped
    /// forever — the lookback shows the recent ones, and the rest are said.
    #[test]
    fn a_late_appearing_session_is_shown_or_said_never_silently_skipped() {
        let dir = temp("review-late");
        snapshot(&dir, at(0), &[("claude", "a", at(-10), "/work/alpha")], 0);
        let (code, _) = run(&dir, at(5), true);
        assert_eq!(code, 0);
        // The next snapshot first holds X, whose activity is before the
        // high-water mark but inside the lookback: shown now.
        snapshot(
            &dir,
            at(40),
            &[
                ("claude", "a", at(-10), "/work/alpha"),
                ("codex", "x", at(-5), "/work/xi"),
            ],
            0,
        );
        let (code, text) = run(&dir, at(45), true);
        assert_eq!(code, 0, "{text}");
        assert!(text.contains("xi"), "inside the lookback: {text}");
        // And one beyond the lookback is said, not silent.
        snapshot(
            &dir,
            at(80),
            &[
                ("claude", "a", at(-10), "/work/alpha"),
                ("codex", "x", at(-5), "/work/xi"),
                ("pi", "y", at(-90), "/work/why"),
            ],
            0,
        );
        let (code, text) = run(&dir, at(85), true);
        assert_eq!(code, 0, "{text}");
        assert!(
            text.contains("not shown before"),
            "beyond the lookback is said: {text}"
        );
        assert!(
            !text.contains(
                "why
"
            ),
            "old news is not re-rendered: {text}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Review finding: gap accounting covers the whole window, so a session
    /// already shown that has become partially readable still makes the
    /// digest partial, and the frontier does not advance over it.
    #[test]
    fn a_shown_session_that_becomes_partial_is_still_a_gap() {
        let dir = temp("review-partial");
        snapshot(&dir, at(0), &[("claude", "a", at(-10), "/work/alpha")], 0);
        let (code, _) = run(&dir, at(5), true);
        assert_eq!(code, 0);
        // The same session now reads only in part.
        std::fs::write(
            dir.join("collected.json"),
            serde_json::to_string(&serde_json::json!({
                "schema": "vessa-collected.v4", "at": at(40).to_rfc3339(),
                "sessions": [{"agent": "claude", "id": "a", "key": "claude/a",
                              "started_at": null, "last_at": at(-10).to_rfc3339(),
                              "subagents": 0, "cwd": "/work/alpha", "limitations": 1}],
                "unplaced": 0, "dropped_older": 0, "warnings": [], "waiting": 0,
                "now": {"owners": [], "pull_requests": [], "more": false,
                        "total": null, "warning": null},
            }))
            .unwrap(),
        )
        .unwrap();
        let before = std::fs::read_to_string(dir.join("digest.json")).unwrap();
        let (code, text) = run(&dir, at(45), true);
        assert_eq!(code, 4, "incomplete evidence is a gap: {text}");
        assert!(text.contains("with limitations"), "{text}");
        assert_eq!(
            std::fs::read_to_string(dir.join("digest.json")).unwrap(),
            before,
            "the frontier does not advance over a gap"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Review finding: an unreadable snapshot is never overwritten by an
    /// automatic collect — it is said, and the file is left as it was.
    #[test]
    fn an_unreadable_snapshot_is_not_auto_collected_over() {
        let dir = temp("review-unreadable");
        std::fs::write(dir.join("collected.json"), b"{not json").unwrap();
        let started = std::time::Instant::now();
        let mut out = Vec::new();
        // no_collect is false: an automatic collect would be started here if
        // the unreadable state did not refuse it.
        let code = digest_inner(
            &dir,
            &[],
            None,
            false,
            false,
            true,
            true,
            false,
            Some(at(5)),
            &mut out,
        )
        .expect("the digest runs");
        assert_eq!(code, 4, "{}", String::from_utf8_lossy(&out));
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("the snapshot is unreadable"), "{text}");
        assert_eq!(
            std::fs::read_to_string(dir.join("collected.json")).unwrap(),
            "{not json",
            "the corrupt file is left as it was"
        );
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "no collect was started and waited on"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Review finding: a legacy snapshot's dropped_older is unknown (null),
    /// never zero; and a cursor error appears in the JSON record.
    #[test]
    fn json_says_unknown_counts_and_cursor_errors() {
        // Legacy v3 snapshot: dropped_older is null, not 0.
        let dir = temp("review-json-legacy");
        std::fs::write(
            dir.join("collected.json"),
            serde_json::to_string(&serde_json::json!({
                "schema": "vessa-collected.v3", "at": at(0).to_rfc3339(),
                "sessions": [], "unplaced": 0, "warnings": [], "waiting": 0,
                "now": {"owners": [], "pull_requests": [], "more": false,
                        "total": null, "warning": null},
            }))
            .unwrap(),
        )
        .unwrap();
        let mut out = Vec::new();
        let code = digest_inner(
            &dir,
            &[],
            None,
            true,
            true,
            false,
            true,
            false,
            Some(at(5)),
            &mut out,
        )
        .expect("the JSON digest runs");
        assert_eq!(code, 4, "the legacy warning is a gap");
        let record: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert!(
            record["dropped_older"].is_null(),
            "unknown, never zero: {record}"
        );
        std::fs::remove_dir_all(dir).unwrap();

        // A corrupt cursor: the JSON record carries the error.
        let dir = temp("review-json-cursor");
        snapshot(&dir, at(0), &[("claude", "a", at(-60), "/work/alpha")], 0);
        std::fs::write(dir.join("digest.json"), b"{not json").unwrap();
        let mut out = Vec::new();
        let code = digest_inner(
            &dir,
            &[],
            None,
            true,
            true,
            false,
            true,
            false,
            Some(at(5)),
            &mut out,
        )
        .expect("the JSON digest runs");
        assert_eq!(code, 4);
        let record: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert!(
            record["cursor_gap"]
                .as_str()
                .is_some_and(|gap| gap.contains("unreadable")),
            "the record says why: {record}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Review finding (look): a digest that cannot take the cursor lock
    /// renders but moves nothing, and says so.
    #[cfg(unix)]
    #[test]
    fn a_digest_that_cannot_take_the_cursor_lock_moves_nothing() {
        let dir = temp("review-lock");
        snapshot(&dir, at(0), &[("claude", "a", at(-10), "/work/alpha")], 0);
        let held = Lock::take(&dir.join("digest.lock"), true)
            .unwrap()
            .expect("the test holds the lock");
        let (code, text) = run(&dir, at(5), true);
        assert_eq!(code, 0, "{text}");
        assert!(
            text.contains("holds the cursor lock"),
            "said, not silent: {text}"
        );
        assert!(cursor_file(&dir).is_none(), "the frontier did not move");
        drop(held);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Review finding: on a fresh installation the state directory does not
    /// exist when the lock is taken; the advancing path makes it first, so
    /// the first terminal digest after a collect can advance.
    #[cfg(unix)]
    #[test]
    fn a_fresh_state_directory_is_made_for_the_cursor_lock() {
        let root = temp("review-fresh");
        let dir = root.join("state");
        assert!(!dir.exists());
        let mut out = Vec::new();
        // No snapshot yet: the digest says so and exits 4, but the advancing
        // path has made the directory for its lock.
        let code = digest_inner(
            &dir,
            &[],
            None,
            true,
            false,
            true,
            true,
            false,
            Some(at(5)),
            &mut out,
        )
        .expect("the digest runs");
        assert_eq!(code, 4);
        assert!(
            dir.exists(),
            "the advancing path makes the state directory for its lock"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Review finding: a legacy import less than the lookback before the
    /// snapshot must not replay sessions before the imported time on the
    /// next catch-up; the cursor keeps the import floor.
    #[test]
    fn a_legacy_import_floor_survives_the_lookback() {
        let dir = temp("review-floor");
        // The snapshot is ten minutes after the legacy cursor: the lookback
        // would reach before it without the floor.
        snapshot(
            &dir,
            at(0),
            &[
                ("claude", "old", at(-20), "/work/old"),
                ("claude", "new", at(-5), "/work/new"),
            ],
            0,
        );
        std::fs::write(
            dir.join("digest.json"),
            serde_json::to_string(&serde_json::json!({
                "schema": "vessa-digest-cursor.v1", "at": at(-10).to_rfc3339(),
                "shown_at": at(-10).to_rfc3339(),
            }))
            .unwrap(),
        )
        .unwrap();
        // The import itself starts exactly at the legacy time.
        let (code, text) = run(&dir, at(5), true);
        assert_eq!(code, 0, "{text}");
        assert!(
            !text.contains(
                "old
"
            ),
            "before the floor: {text}"
        );
        assert!(text.contains("new"), "{text}");
        let cursor = cursor_file(&dir).unwrap();
        assert_eq!(cursor["not_before"], at(-10).to_rfc3339());
        // The next catch-up looks back, but not before the floor: the old
        // session is not replayed.
        let (code, text) = run(&dir, at(10), true);
        assert_eq!(code, 0, "{text}");
        assert!(
            !text.contains(
                "old
"
            ),
            "the floor holds against the lookback: {text}"
        );
        assert!(text.contains("no new sessions"), "{text}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Review look: an import floor after the high-water mark is
    /// inconsistent state — the cursor is unreadable and frozen, never
    /// silently excluding new activity.
    #[test]
    fn an_import_floor_after_the_high_water_mark_is_inconsistent() {
        let dir = temp("review-floor-inconsistent");
        snapshot(&dir, at(0), &[("claude", "a", at(-5), "/work/alpha")], 0);
        std::fs::write(
            dir.join("digest.json"),
            serde_json::to_string(&serde_json::json!({
                "schema": "vessa-digest-cursor.v2",
                "shown": {},
                "high_water": at(0).to_rfc3339(),
                "not_before": at(60).to_rfc3339(),
            }))
            .unwrap(),
        )
        .unwrap();
        let before = std::fs::read_to_string(dir.join("digest.json")).unwrap();
        let (code, text) = run(&dir, at(5), true);
        assert_eq!(code, 4, "{text}");
        assert!(text.contains("inconsistent"), "{text}");
        assert_eq!(
            std::fs::read_to_string(dir.join("digest.json")).unwrap(),
            before,
            "frozen"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Review finding: the JSON record carries the said gaps, so a partial
    /// result is explained for machine consumers too.
    #[test]
    fn json_carries_the_said_gaps() {
        let dir = temp("review-gaps");
        snapshot(&dir, at(0), &[("claude", "a", at(-10), "/work/alpha")], 1);
        let mut out = Vec::new();
        let code = digest_inner(
            &dir,
            &[],
            None,
            true,
            true,
            false,
            true,
            false,
            Some(at(5)),
            &mut out,
        )
        .expect("the JSON digest runs");
        assert_eq!(code, 4);
        let record: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert!(
            record["gaps"]
                .as_str()
                .is_some_and(|gaps| gaps.contains("not placed in time")),
            "the record says why it is partial: {record}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod cl02v_tests {
    //! CL-02-V (vessa#86): the shadow gate's version negotiation (X-2,
    //! X-5), the v5 snapshot's new fields (V-6) and the stage-A fact
    //! emission (V-1..V-3). The gate is passed in as a probe, never read
    //! from the environment here, so these tests cannot race.
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "vessa-cl02v-{name}-{}-{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A v4 snapshot's exact bytes, as today's collect writes them: the new
    /// fields are absent, so the shape is byte-identical (X-2).
    fn v4_snapshot() -> serde_json::Value {
        serde_json::json!({
            "schema": "vessa-collected.v4", "at": "2026-12-28T12:00:00+00:00",
            "sessions": [{
                "agent": "claude", "id": "s-1", "key": "claude/s-1",
                "started_at": null, "last_at": "2026-12-28T11:00:00+00:00",
                "subagents": 0, "cwd": "/tmp/work", "limitations": 0,
            }],
            "unplaced": 0, "dropped_older": 0, "warnings": [], "waiting": 0,
            "repos": [], "work_unread": null, "waiting_unread": null,
            "now": {"owners": [], "pull_requests": [], "more": false,
                    "total": null, "warning": null},
        })
    }

    fn write_snapshot(dir: &Path, value: &serde_json::Value) {
        std::fs::write(
            dir.join("collected.json"),
            serde_json::to_string(value).unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn a_v4_snapshot_writes_byte_identically_without_the_gate() {
        // X-2: the compatibility projector emits today's artifact
        // byte-identically. A Collected whose new fields are None
        // serializes to exactly the v4 shape.
        let dir = temp("v4-bytes");
        write_snapshot(&dir, &v4_snapshot());
        let before = std::fs::read(dir.join("collected.json")).unwrap();
        let SnapshotState::Current(collected, legacy) = read_with_gate(&dir, false) else {
            panic!("a v4 snapshot reads current without the gate");
        };
        assert_eq!(legacy, None, "v4 is current without the gate");
        let after = serde_json::to_vec(&*collected).unwrap();
        let before: serde_json::Value = serde_json::from_slice(&before).unwrap();
        let after: serde_json::Value = serde_json::from_slice(&after).unwrap();
        assert_eq!(after, before, "the v4 shape is unchanged");
        assert!(after["sessions"][0].get("fact_id").is_none());
        assert!(after["sessions"][0].get("coverage").is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_v5_snapshot_is_unknown_without_the_gate() {
        // X-5: fail-closed. Without the gate a v5 snapshot is an unknown
        // schema — unreadable, never silently read or silently absent.
        let dir = temp("v5-locked");
        let mut v5 = v4_snapshot();
        v5["schema"] = serde_json::Value::String(COLLECTED_V5_SCHEMA.to_owned());
        write_snapshot(&dir, &v5);
        assert!(
            matches!(read_with_gate(&dir, false), SnapshotState::Unreadable(_)),
            "a v5 snapshot without the gate is unreadable, never absent"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_v5_snapshot_is_current_under_the_gate() {
        let dir = temp("v5-current");
        let mut v5 = v4_snapshot();
        v5["schema"] = serde_json::Value::String(COLLECTED_V5_SCHEMA.to_owned());
        v5["sessions"][0]["fact_id"] = serde_json::Value::String(
            "sha256:bf69914b999ddc8bc8129e7f0d19b364351c368f47b35a99b7638b68600620eb".to_owned(),
        );
        v5["sessions"][0]["coverage"] = serde_json::json!({
            "state": "complete", "gaps": [],
        });
        write_snapshot(&dir, &v5);
        let SnapshotState::Current(collected, legacy) = read_with_gate(&dir, true) else {
            panic!("a v5 snapshot reads current under the gate");
        };
        assert_eq!(legacy, None);
        assert_eq!(
            collected.sessions[0].fact_id.as_deref(),
            Some("sha256:bf69914b999ddc8bc8129e7f0d19b364351c368f47b35a99b7638b68600620eb")
        );
        assert_eq!(
            collected.sessions[0].coverage.as_ref().unwrap()["state"],
            serde_json::Value::String("complete".to_owned())
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_v4_snapshot_reads_as_legacy_under_the_gate() {
        // V-6: under the gate a v4 snapshot reads as legacy, said.
        let dir = temp("v4-legacy");
        write_snapshot(&dir, &v4_snapshot());
        let SnapshotState::Current(collected, legacy) = read_with_gate(&dir, true) else {
            panic!("a v4 snapshot still reads under the gate");
        };
        assert_eq!(legacy, Some(COLLECTED_SCHEMA));
        assert!(
            collected
                .warnings
                .iter()
                .any(|warning| warning.contains("legacy vessa-collected.v4")),
            "the legacy reading is said: {:?}",
            collected.warnings
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_v5_snapshot_with_unreadable_new_fields_is_unreadable() {
        // X-5: the new fields are validated fail-closed, never silently
        // dropped.
        let dir = temp("v5-bad-fact");
        let mut v5 = v4_snapshot();
        v5["schema"] = serde_json::Value::String(COLLECTED_V5_SCHEMA.to_owned());
        v5["sessions"][0]["fact_id"] = serde_json::Value::String("not-a-digest".to_owned());
        write_snapshot(&dir, &v5);
        assert!(matches!(
            read_with_gate(&dir, true),
            SnapshotState::Unreadable(_)
        ));
        std::fs::remove_dir_all(&dir).ok();
        let dir = temp("v5-bad-coverage");
        let mut v5 = v4_snapshot();
        v5["schema"] = serde_json::Value::String(COLLECTED_V5_SCHEMA.to_owned());
        v5["sessions"][0]["coverage"] = serde_json::json!({
            "state": "complete", "gaps": [{"schema": "vessa-gap.v1", "code": "invented",
                                           "kind": "unreadable", "scope": "session"}],
        });
        write_snapshot(&dir, &v5);
        assert!(matches!(
            read_with_gate(&dir, true),
            SnapshotState::Unreadable(_)
        ));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn coverage_validation_is_fail_closed() {
        assert!(valid_coverage(&serde_json::json!({"state": "complete", "gaps": []})).is_ok());
        assert!(valid_coverage(&serde_json::json!({
            "state": "partial",
            "gaps": [{"schema": "vessa-gap.v1", "code": "unplaced_session",
                      "kind": "incomplete", "scope": "session"}],
        }))
        .is_ok());
        assert!(valid_coverage(&serde_json::json!({"state": "unknown", "gaps": []})).is_err());
        assert!(valid_coverage(&serde_json::json!({"gaps": []})).is_err());
        assert!(
            valid_coverage(&serde_json::json!({
                "state": "complete",
                "gaps": [{"schema": "vessa-gap.v1", "code": "unplaced_session",
                          "kind": "unreadable", "scope": "session"}],
            }))
            .is_err(),
            "a gap whose kind contradicts its code is refused"
        );
    }

    #[test]
    fn emit_facts_writes_facts_into_the_clone_and_says_failures() {
        // V-1..V-3 stage A: a kept session's fact lands in its clone's
        // common folder, content-addressed and indexed; a session in no
        // repository and a source that cannot be read are said, never
        // fatal.
        let root = temp("emit");
        let git = |args: &[&str], dir: &Path| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(dir)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {}: {}",
                args.join(" "),
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git(&["init", "-q", "."], &root);
        let common = root.join(".git");
        let work = root.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let source = root.join("transcript.jsonl");
        std::fs::write(&source, b"{\"type\":\"summary\"}\n").unwrap();
        let now = parse("2026-12-28T12:00:00+00:00").unwrap();
        let session = |id: &str, cwd: &Path, source: &Path, limitations: usize| SnapSession {
            agent: "claude".to_owned(),
            id: id.to_owned(),
            key: format!("claude/{id}"),
            started_at: Some("2026-12-28T09:00:00+00:00".to_owned()),
            last_at: Some("2026-12-28T11:00:00+00:00".to_owned()),
            subagents: 0,
            cwd: cwd.display().to_string(),
            limitations,
            fact_id: None,
            coverage: None,
            source: source.display().to_string(),
            source_sha256: None,
        };
        let mut sessions = vec![
            session("s-1", &work, &source, 0),
            session("s-2", &work, &root.join("missing.jsonl"), 0),
            session("s-3", &root.join("elsewhere"), &source, 2),
        ];
        let folder_clones = vec![(work.clone(), root.clone(), common.clone())];
        emit_facts(&mut sessions, &folder_clones, &now);
        // The placed session with a readable source got its fact.
        let fact_id = sessions[0]
            .fact_id
            .as_ref()
            .expect("a fact id was recorded");
        assert!(crate::envelope::valid_id(fact_id));
        let fact = crate::facts::read_fact(&common, fact_id).expect("the fact verifies");
        assert_eq!(
            fact["schema"],
            serde_json::Value::String("vessa-session-fact.v1".to_owned())
        );
        assert_eq!(
            fact["subject"]["id"],
            serde_json::Value::String("s-1".to_owned())
        );
        assert_eq!(
            fact["payload"]["placement_class"],
            serde_json::Value::String("folder".to_owned())
        );
        assert_eq!(
            sessions[0].coverage.as_ref().unwrap()["state"],
            serde_json::Value::String("complete".to_owned())
        );
        // CL-02-V review round 3, blocking: the fact's source_sha256 is the
        // digest of the original transcript bytes — a single transcript's
        // hash used as-is, never re-hashed as text.
        let expected_source = crate::envelope::content_digest(&std::fs::read(&source).unwrap());
        assert_eq!(
            fact["payload"]["source_sha256"],
            serde_json::Value::String(expected_source),
            "source_sha256 is the transcript bytes' own digest"
        );
        // The index ref points at the fact's blob.
        let reference = crate::facts::fact_ref("claude", "s-1").unwrap();
        let out = std::process::Command::new("git")
            .args(["rev-parse", &reference])
            .current_dir(&root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "the index ref exists");
        // The unreadable source carries no fact id and a said partial
        // coverage, and is not fatal.
        assert!(sessions[1].fact_id.is_none());
        assert_eq!(
            sessions[1].coverage.as_ref().unwrap()["state"],
            serde_json::Value::String("partial".to_owned())
        );
        // The session in no repository gets no fact; its limitations are
        // kept on the snapshot row.
        assert!(sessions[2].fact_id.is_none());
        assert_eq!(sessions[2].limitations, 2);
        // An unchanged session keeps its head's id: a second collect over
        // the same sessions writes nothing new (the cursor's id-based dedup
        // holds, V-5). The second emission uses a LATER clock, so a
        // regression that let the collection time into the identity would
        // mint a new id here and be caught.
        let first_id = sessions[0].fact_id.clone().unwrap();
        let mut again = vec![session("s-1", &work, &source, 0)];
        let later = now + chrono::TimeDelta::hours(3);
        emit_facts(&mut again, &folder_clones, &later);
        assert_eq!(
            again[0].fact_id.as_deref(),
            Some(first_id.as_str()),
            "an unchanged session keeps its head fact's id, whatever the clock"
        );
        // A changed session writes a new fact linking the old head.
        let mut changed = vec![session("s-1", &work, &source, 0)];
        changed[0].last_at = Some("2026-12-28T11:30:00+00:00".to_owned());
        emit_facts(&mut changed, &folder_clones, &now);
        let new_id = changed[0].fact_id.clone().unwrap();
        assert_ne!(new_id, first_id, "a changed session is a new fact");
        let new_fact = crate::facts::read_fact(&common, &new_id).unwrap();
        assert_eq!(
            new_fact["previous"],
            serde_json::json!([first_id]),
            "the new fact links the old head in previous (the DAG)"
        );
        std::fs::remove_dir_all(&root).ok();
    }
    /// Write a v5 snapshot at `as_of` holding `sessions`, each
    /// `(agent, id, last_at, cwd, fact_id)`, into `dir`.
    fn v5_snapshot(
        dir: &Path,
        as_of: chrono::DateTime<chrono::Utc>,
        sessions: &[(&str, &str, chrono::DateTime<chrono::Utc>, &str, &str)],
    ) {
        let sessions: Vec<serde_json::Value> = sessions
            .iter()
            .map(|(agent, id, last_at, cwd, fact_id)| {
                serde_json::json!({
                    "agent": agent, "id": id, "key": format!("{agent}/{id}"),
                    "started_at": null, "last_at": last_at.to_rfc3339(),
                    "subagents": 0, "cwd": cwd, "limitations": 0,
                    "fact_id": fact_id,
                    "coverage": {"state": "complete", "gaps": []},
                })
            })
            .collect();
        std::fs::write(
            dir.join("collected.json"),
            serde_json::to_string(&serde_json::json!({
                "schema": COLLECTED_V5_SCHEMA, "at": as_of.to_rfc3339(),
                "sessions": sessions, "unplaced": 0, "dropped_older": 0,
                "warnings": [], "waiting": 0, "repos": [],
                "work_unread": null, "waiting_unread": null,
                "now": {"owners": [], "pull_requests": [], "more": false,
                        "total": null, "warning": null},
            }))
            .unwrap(),
        )
        .unwrap();
    }

    fn write_cursor(dir: &Path, value: &serde_json::Value) {
        std::fs::write(
            dir.join("digest.json"),
            serde_json::to_string(value).unwrap(),
        )
        .unwrap();
    }

    fn v3_cursor(frontier: &[&str]) -> serde_json::Value {
        serde_json::json!({
            "schema": CURSOR_V3_SCHEMA,
            "store": CursorV3::STORE,
            "subject": CursorV3::SUBJECT,
            "frontier": frontier,
            "coverage": {"state": "complete", "gaps": []},
            "projector_version": "vessa/0.9.0",
            "not_before": null,
        })
    }

    const FACT_A: &str = "sha256:bf69914b999ddc8bc8129e7f0d19b364351c368f47b35a99b7638b68600620eb";
    const FACT_B: &str = "sha256:eef582e693969329f95fa97f08deb712b9c3ed56b3bcced1749014c803913f71";

    #[test]
    fn a_v3_cursor_is_unknown_without_the_gate() {
        // X-5/X-2: without the gate a v3 cursor is an unknown schema —
        // unreadable, never absent, never silently read.
        let dir = temp("v3-locked");
        write_cursor(&dir, &v3_cursor(&[FACT_A]));
        assert!(matches!(
            read_cursor_with_gate(&dir, false),
            CursorState::Unreadable(_)
        ));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_v3_cursor_is_current_under_the_gate() {
        let dir = temp("v3-current");
        write_cursor(&dir, &v3_cursor(&[FACT_A, FACT_B]));
        let CursorState::CurrentV3(cursor) = read_cursor_with_gate(&dir, true) else {
            panic!("a v3 cursor reads current under the gate");
        };
        assert_eq!(cursor.frontier, vec![FACT_A.to_owned(), FACT_B.to_owned()]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_v3_cursor_fails_closed_on_bad_fields() {
        let dir = temp("v3-bad-id");
        write_cursor(&dir, &v3_cursor(&["not-an-id"]));
        assert!(matches!(
            read_cursor_with_gate(&dir, true),
            CursorState::Unreadable(_)
        ));
        std::fs::remove_dir_all(&dir).ok();
        let dir = temp("v3-bad-store");
        let mut bad = v3_cursor(&[]);
        bad["store"] = serde_json::Value::String("elsewhere".to_owned());
        write_cursor(&dir, &bad);
        assert!(matches!(
            read_cursor_with_gate(&dir, true),
            CursorState::Unreadable(_)
        ));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_v2_cursor_imports_as_legacy_under_the_gate() {
        // V-5: under the gate a v2 cursor imports as legacy with its
        // not_before floor preserved; without it, it is current as today.
        let dir = temp("v2-import");
        write_cursor(
            &dir,
            &serde_json::json!({
                "schema": CURSOR_SCHEMA,
                "shown": {"claude/s-1": "2026-12-28T11:00:00+00:00"},
                "high_water": "2026-12-28T12:00:00+00:00",
                "not_before": "2026-12-20T00:00:00+00:00",
            }),
        );
        assert!(matches!(
            read_cursor_with_gate(&dir, false),
            CursorState::Current(_)
        ));
        let CursorState::LegacyV2(cursor) = read_cursor_with_gate(&dir, true) else {
            panic!("a v2 cursor imports as legacy under the gate");
        };
        assert_eq!(
            cursor.not_before.as_deref(),
            Some("2026-12-20T00:00:00+00:00"),
            "the floor is preserved (V-5)"
        );
        assert_eq!(cursor.shown.len(), 1, "the frontier is preserved");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_v3_frontier_deduplicates_by_envelope_id() {
        // V-5 end to end: a catch-up under the gate writes a v3 cursor
        // whose frontier is the shown facts' envelope ids; the next
        // catch-up shows nothing new; a session whose fact CHANGED (a new
        // envelope id) is shown again — the timestamp gap/overlap design
        // is gone.
        let dir = temp("v3-dedup");
        let t0 = parse("2026-12-28T12:00:00+00:00").unwrap();
        v5_snapshot(&dir, t0, &[("claude", "s-1", t0, "/work/alpha", FACT_A)]);
        let run = |now: chrono::DateTime<chrono::Utc>| {
            let mut out = Vec::new();
            let code = digest_inner(
                &dir,
                &[],
                None,
                true,
                false,
                true,
                true,
                true,
                Some(now),
                &mut out,
            )
            .expect("the digest runs");
            (code, String::from_utf8(out).unwrap())
        };
        // First catch-up: the session is shown and the v3 cursor written.
        let (code, text) = run(t0);
        assert_eq!(code, 0, "{text}");
        assert!(text.contains("claude"), "{text}");
        let cursor = std::fs::read_to_string(dir.join("digest.json")).unwrap();
        let cursor: serde_json::Value = serde_json::from_str(&cursor).unwrap();
        assert_eq!(
            cursor["schema"],
            serde_json::Value::String(CURSOR_V3_SCHEMA.to_owned())
        );
        assert_eq!(
            cursor["frontier"],
            serde_json::json!([FACT_A]),
            "the frontier holds the shown fact's envelope id"
        );
        // Second catch-up over the same snapshot: nothing new.
        let (code, text) = run(t0);
        assert_eq!(code, 0, "{text}");
        assert!(
            text.contains("no new sessions"),
            "the shown fact is deduplicated by id: {text}"
        );
        // The session's fact changed (new envelope id): shown again.
        v5_snapshot(&dir, t0, &[("claude", "s-1", t0, "/work/alpha", FACT_B)]);
        let (code, text) = run(t0);
        assert_eq!(code, 0, "{text}");
        assert!(
            text.contains("claude") && !text.contains("no new sessions"),
            "a changed fact is new: {text}"
        );
        let cursor: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("digest.json")).unwrap())
                .unwrap();
        assert_eq!(cursor["frontier"], serde_json::json!([FACT_B]));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_v2_import_under_the_gate_writes_v3_and_preserves_the_floor() {
        // V-5 end to end: a v2 cursor under the gate is said as a legacy
        // import, and the next complete digest writes a v3 cursor whose
        // not_before floor is the v2 cursor's own.
        let dir = temp("v2-to-v3");
        let t0 = parse("2026-12-28T12:00:00+00:00").unwrap();
        v5_snapshot(&dir, t0, &[("claude", "s-1", t0, "/work/alpha", FACT_A)]);
        write_cursor(
            &dir,
            &serde_json::json!({
                "schema": CURSOR_SCHEMA,
                "shown": {},
                "high_water": "2026-12-27T12:00:00+00:00",
                "not_before": "2026-12-20T00:00:00+00:00",
            }),
        );
        let mut out = Vec::new();
        let code = digest_inner(
            &dir,
            &[],
            None,
            true,
            false,
            true,
            true,
            true,
            Some(t0),
            &mut out,
        )
        .expect("the digest runs");
        let text = String::from_utf8(out).unwrap();
        assert_eq!(code, 0, "{text}");
        assert!(
            text.contains("imported from vessa-digest-cursor.v2"),
            "the import is said: {text}"
        );
        let cursor: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("digest.json")).unwrap())
                .unwrap();
        assert_eq!(
            cursor["schema"],
            serde_json::Value::String(CURSOR_V3_SCHEMA.to_owned())
        );
        assert_eq!(
            cursor["not_before"],
            serde_json::Value::String("2026-12-20T00:00:00+00:00".to_owned()),
            "the floor survives the import (V-5)"
        );
        assert_eq!(cursor["frontier"], serde_json::json!([FACT_A]));
        std::fs::remove_dir_all(&dir).ok();
    }
    #[test]
    fn the_digest_json_keeps_its_v2_shape_under_the_gate() {
        // V-8: no version bump for digest.v2 in this slice — under the
        // gate the JSON record is still vessa-digest.v2 with the same
        // session shape; the new fact_id/coverage ride only on the v5
        // snapshot, never on the digest document Toimija consumes.
        let dir = temp("v8-digest-shape");
        let t0 = parse("2026-12-28T12:00:00+00:00").unwrap();
        v5_snapshot(&dir, t0, &[("claude", "s-1", t0, "/work/alpha", FACT_A)]);
        let mut out = Vec::new();
        let code = digest_inner(
            &dir,
            &[],
            None,
            true,
            true,
            true,
            true,
            true,
            Some(t0),
            &mut out,
        )
        .expect("the JSON digest runs");
        assert_eq!(code, 0);
        let record: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(
            record["schema"],
            serde_json::Value::String("vessa-digest.v2".to_owned())
        );
        let session = &record["sessions"][0];
        for classic in [
            "agent",
            "id",
            "key",
            "started_at",
            "last_at",
            "subagents",
            "cwd",
            "limitations",
        ] {
            assert!(
                session.get(classic).is_some(),
                "missing {classic}: {session}"
            );
        }
        assert!(session.get("fact_id").is_none(), "{session}");
        assert!(session.get("coverage").is_none(), "{session}");
        std::fs::remove_dir_all(&dir).ok();
    }
    #[test]
    fn the_family_source_hash_uses_a_single_hash_as_is() {
        // CL-02-V review round 5, look: the combination logic itself is
        // pinned, so the double-hashing regression cannot return through
        // collect even though emit_facts is tested with a None hash.
        assert_eq!(combined_source_hash([].into_iter()), None);
        assert_eq!(
            combined_source_hash([FACT_A].into_iter()),
            Some(FACT_A.to_owned()),
            "a single transcript's hash is used as-is, never re-hashed"
        );
        // Several members: sorted, concatenated, digested — order-insensitive.
        let combined = combined_source_hash([FACT_B, FACT_A].into_iter()).unwrap();
        let mut sorted = [FACT_A, FACT_B];
        sorted.sort_unstable();
        assert_eq!(
            combined,
            crate::envelope::content_digest(sorted.concat().as_bytes())
        );
        assert_eq!(
            combined,
            combined_source_hash([FACT_A, FACT_B].into_iter()).unwrap(),
            "the combination is order-insensitive"
        );
        assert_ne!(combined, FACT_A, "a family is not its first member's hash");
    }
}
