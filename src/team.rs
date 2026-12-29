//! Session traces shared via separate Git refs.
//! Whoever can push to it is its
//! team; there is no server.
//!
//! `share` adds a commit to `refs/vessa/traces/<key>` whose one file holds
//! the person's session records that are new or changed since their latest
//! record, and pushes that ref. Nothing written is ever rewritten: the
//! ref's history is the record. `team` fetches every person's ref into
//! `refs/vessa/remotes/<remote>/traces/` and reads each history, keeping the
//! latest record of each session. Pushing and fetching those refs is these
//! two commands' only network use (`collect` asks GitHub, apart). A record holds
//! times, the names of agents and branches,
//! native session ids and the person's git name and email: no words, no
//! path, no machine name.

use crate::model;
use crate::render::many;
use crate::scrub::{for_terminal as clean, Redactions};
use anyhow::{anyhow, bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Read as _;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// The record's schema.
const RECORD: &str = "vessa-team-trace.v1";
/// The schema of `team --json`.
const TEAM: &str = "vessa-team.v2";
/// Follow-up #78 (wave-1 LOW-4): bounded reads of share records. A record
/// is one file of one commit on a ref; a hostile or corrupted ref must not
/// make vessa parse, slice, or carry unbounded bytes or fields. Over a bound
/// the record is a said gap for that record, never a guess.
const RECORD_READ_CAP: usize = 1 << 20; // bytes per record file (1 MiB)
const RECORD_FIELD_CAP: usize = 4096; // characters per string field
const RECORD_HEADER_CAP: usize = 4096; // bytes per cat-file header line
const STDERR_CAP: usize = 64 * 1024; // bytes of git stderr kept for a message
/// The mark of a cat-file stream that cannot be resynchronised: every
/// record after it is unreadable, so `read_all` reads no further.
const UNRESYNCABLE: &str = "git cat-file's stream cannot be resynchronised";
/// The record's one file in each commit.
const FILE: &str = "traces.json";
/// Where each person's share is kept, by key.
const SHARED: &str = "refs/vessa/traces/";

/// What every fetch is given, so it fetches the refspec it names and
/// nothing else, whatever this clone's settings say: no tags, no
/// submodules, and no FETCH_HEAD written.
const ONLY_THE_REFSPEC: [&str; 4] = [
    "--quiet",
    "--no-tags",
    "--no-recurse-submodules",
    "--no-write-fetch-head",
];

/// Where `remote`'s shares are fetched to: apart from [`SHARED`], so a
/// forced fetch never replaces this clone's own share.
fn fetched(remote: &str) -> String {
    format!("refs/vessa/remotes/{remote}/traces/")
}

/// One share: the one file of a commit on the person's ref.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Record {
    schema: String,
    person: Person,
    shared_at: String,
    /// Warnings of this share alone: sources vessa could not read, sessions
    /// of this repository among them, maybe; and one more when sessions were
    /// left out for their id.
    source_warnings: usize,
    /// The sessions new since, or changed from, their latest record.
    sessions: Vec<Shared>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Person {
    name: String,
    email: String,
}

/// One session with its subagents, as it stood when shared.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Shared {
    agent: String,
    id: String,
    started_at: Option<String>,
    /// Latest observed activity, including subagents.
    ended_at: Option<String>,
    branch: Option<String>,
    subagents: Vec<Subagent>,
    /// How many repositories it touched, when more than one: it counts in
    /// full in each.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    repositories_touched: Option<usize>,
    partial: bool,
    /// vessa's limitations of this session, by kind (see [`kind`]).
    limitations: BTreeMap<String, usize>,
}

/// A subagent link carries no transcript or model data.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Subagent {
    id: String,
    ended_at: Option<String>,
}

/// What `vessa share` was asked.
pub struct Share<'a> {
    pub remote: &'a str,
    pub push: bool,
    pub dry_run: bool,
    pub json: bool,
}

/// Shares the sessions of this repository, read from `paths`: those new or
/// changed since their latest record, as one commit, pushed.
pub fn share(paths: &[PathBuf], not_installed: Vec<String>, asked: Share) -> Result<i32> {
    remote_name(asked.remote)?;
    let mut here = Here::clone()?;
    let person = person()?;
    let key = key(&person.email)?;
    let mut report = crate::import::read(paths)?;
    report.warnings.extend(not_installed);
    let mut found = crate::scrub::report(&mut report);
    for warning in &report.warnings {
        eprintln!("vessa: {}", clean(warning));
    }
    let mut source_warnings = report.warnings.len();
    let mut current = Vec::new();
    let (mut by_folder, mut by_files, mut withheld) = (0, 0, 0);
    for family in model::families(&report.sessions) {
        let Some(placed) = here.placed(&family) else {
            continue;
        };
        // A session is known by its raw id, and its subagents by theirs. One
        // outside the versioned grammar cannot be written as it is, and any
        // stand-in made from it would be a different identity: the whole
        // family is left out, and said.
        let mut known_by = std::iter::once(family.main).chain(family.subagents.iter().copied());
        if !known_by.all(writable_id) {
            withheld += 1;
            continue;
        }
        let repositories = here.places.repositories(&family);
        current.push(shared(&family, repositories, &mut found)?);
        match placed {
            Placed::Folder => by_folder += 1,
            Placed::Files => by_files += 1,
        }
    }
    eprintln!(
        "vessa: {} of this repository: {by_folder} by the folder they recorded, {by_files} by the files they touched",
        many(current.len(), "session"),
    );
    if withheld > 0 {
        eprintln!(
            "vessa: {} of this repository {} an unsafe session id, so {} not shared",
            many(withheld, "session"),
            if withheld == 1 { "has" } else { "have" },
            if withheld == 1 { "it is" } else { "they are" },
        );
        source_warnings += 1;
    }

    // The shares this one follows: this clone's, and the remote's as last
    // fetched, unless one already holds the other.
    let mine = format!("{SHARED}{key}");
    let tracked = format!("{}{key}", fetched(asked.remote));
    let known = refs(&[&mine, &tracked])?;
    let local = known.get(&mine).cloned();
    let theirs = known.get(&tracked).cloned();
    let parents = parents(local.as_deref(), theirs.as_deref())?;
    // Each session's latest record in their history; a session whose record
    // is the same is not written again.
    let mut latest = BTreeMap::new();
    // The warnings of the most recent share, which `team` shows.
    let mut last_warnings = None;
    let mut quarantined_before = HashSet::new();
    let mut legacy_withheld = 0;
    for (commit, read) in history(&parents)? {
        let mut record = read.map_err(|why| {
            // Follow-up #77: the reason embeds what the record held, scrubbed
            // at the site (wave-1 LOW-1).
            anyhow!(
                "the share at {commit} is not a {RECORD} record ({}); nothing was written",
                clean(&why)
            )
        })?;
        let quarantined = quarantine_record(&mut record);
        legacy_withheld += quarantined.len();
        quarantined_before.extend(quarantined_keys(&quarantined));
        last_warnings.get_or_insert(record.source_warnings);
        for s in record.sessions {
            let key = (s.agent.clone(), s.id.clone());
            if !quarantined_before.contains(&key) {
                // Filter at insertion, against the tombstones known at this
                // point of the newest-first walk: a child tombstoned by a
                // newer share must not reappear nested under this older
                // parent, while a newer corrected share keeps its own
                // children — it was inserted before the older tombstone
                // existed (second independent review, blocking).
                let mut s = s;
                drop_tombstoned_subagents(&mut s, &quarantined_before);
                latest.entry(key).or_insert(s);
            }
        }
    }
    if legacy_withheld > 0 {
        // Report a gap, but do not add a new warning record forever for the
        // same immutable history.  `team` independently reports the old
        // records' quarantine whenever it reads them.
        eprintln!(
            "vessa: {} in earlier shares with an unsafe session id left out; history was not changed",
            many(legacy_withheld, "session"),
        );
    }
    let new: Vec<Shared> = current
        .iter()
        .filter(|s| latest.get(&(s.agent.clone(), s.id.clone())) != Some(*s))
        .cloned()
        .collect();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs();
    let record = Record {
        schema: RECORD.into(),
        person,
        shared_at: show(chrono::DateTime::from_timestamp(i64::try_from(now)?, 0).context("clock")?),
        source_warnings,
        sessions: new,
    };
    let mut bytes = serde_json::to_vec_pretty(&record)?;
    bytes.push(b'\n');
    // Review round 1 (blocking): the write side obeys the read bounds — a
    // record over a bound is refused, said, and nothing is written, so no
    // ref ever holds a record that `team` must omit and that every later
    // share would abort reading.
    record_within_bounds(&record, &bytes)
        .map_err(|why| anyhow!("not shared: {}; nothing was written", clean(&why)))?;

    let partial: Vec<&Shared> = current.iter().filter(|s| s.partial).collect();
    let reported_warnings = source_warnings + usize::from(legacy_withheld > 0);
    let finish = |code: i32| -> i32 {
        for s in &partial {
            eprintln!(
                "vessa: {} {}: partial ({}); `vessa status --session {}` says why",
                clean(&s.agent),
                clean(&s.id),
                kinds(&s.limitations),
                clean(&s.id),
            );
        }
        if let Some(said) = found.said() {
            eprintln!("vessa: {said}");
        }
        if code == 4 {
            eprintln!(
                "vessa: partial trace evidence (exit 4): {} with limitations, {reported_warnings} source {}",
                many(partial.len(), "session"),
                if reported_warnings == 1 { "warning" } else { "warnings" },
            );
        }
        code
    };
    let code = if partial.is_empty() && reported_warnings == 0 {
        0
    } else {
        4
    };
    // Two copies of the ref that went apart are joined by a commit on both,
    // whether or not it adds a session; and warnings other than the most
    // recent share's (none before a first share) are new too, since `team`
    // shows those.
    let nothing = record.sessions.is_empty()
        && parents.len() < 2
        && last_warnings.unwrap_or(0) == source_warnings;
    if asked.dry_run {
        // With --json, stdout holds a record — an empty `sessions` is
        // "nothing unshared" — and only that, so a reader can always parse it.
        if asked.json {
            std::io::stdout().lock().write_all(&bytes)?;
            eprintln!("vessa: dry run: nothing was written or pushed");
        } else if nothing {
            eprintln!("vessa: dry run: nothing new to share");
        } else {
            std::io::stdout().lock().write_all(&bytes)?;
            eprintln!("vessa: dry run: nothing was written or pushed");
        }
        return Ok(finish(code));
    }
    if nothing {
        // With --json, stdout holds a record written, and only that.
        let say = |text: String| {
            if asked.json {
                eprintln!("vessa: {text}");
            } else {
                println!("{text}");
            }
        };
        if current.is_empty() {
            say(
                "No session of this repository was found on this machine, so nothing was shared."
                    .into(),
            );
        } else {
            say(format!(
                "Nothing new to share: {} of this repository {} as last shared.",
                many(current.len(), "session"),
                if current.len() == 1 { "is" } else { "are" },
            ));
        }
        // A share this clone made and has not pushed yet is pushed now.
        if let (true, Some(local)) = (asked.push, &local) {
            if theirs.as_ref() != Some(local) && parents == [local.clone()] {
                push(asked.remote, &mine, &tracked, local)?;
                say(format!(
                    "{mine} is at {}; pushed to {}.",
                    short(local),
                    clean(asked.remote)
                ));
            }
        }
        return Ok(finish(code));
    }
    let commit = commit(&record, &bytes, &parents, now)?;
    run(&[
        "update-ref",
        "-m",
        "vessa share",
        &mine,
        &commit,
        local.as_deref().unwrap_or(""),
    ])?;
    let pushed = if asked.push {
        push(asked.remote, &mine, &tracked, &commit)?;
        format!("pushed to {}", clean(asked.remote))
    } else {
        "kept in this clone, not pushed (--no-push)".into()
    };
    if asked.json {
        std::io::stdout().lock().write_all(&bytes)?;
    } else {
        let written = record.sessions.len();
        println!(
            "Shared {} of this repository as {} <{}>, new or changed; {} as last shared.",
            many(written, "session"),
            clean(&record.person.name),
            clean(&record.person.email),
            current.len().saturating_sub(written),
        );
        println!("{mine} is at {}; {pushed}.", short(&commit));
    }
    Ok(finish(code))
}

fn short(commit: &str) -> &str {
    &commit[..12.min(commit.len())]
}

/// One session with its subagents, as the record keeps it; `repositories`
/// is how many it touched.
fn shared(family: &model::Family, repositories: usize, found: &mut Redactions) -> Result<Shared> {
    let main = family.main;
    let mut limitations = BTreeMap::new();
    for said in family.limitations() {
        *limitations.entry(kind(&said).to_owned()).or_insert(0) += 1;
    }
    // Sessions come in id order, so a session's subagents do too.
    let subagents = family
        .subagents
        .iter()
        .map(|s| Subagent {
            id: s.id.clone(),
            ended_at: s.last_at.map(show),
        })
        .collect();
    Ok(Shared {
        agent: main.agent.clone(),
        // Checked by `share`: the id is written as it is.
        id: main.id.clone(),
        started_at: main.started_at.as_deref().and_then(time).map(show),
        ended_at: family.last_at().map(show),
        branch: main.branch.as_deref().map(|b| branch(b, found)),
        subagents,
        repositories_touched: (repositories > 1).then_some(repositories),
        partial: !limitations.is_empty(),
        limitations,
    })
}

/// A branch name a transcript gives, as the record keeps it: as it is when
/// it is a valid git branch name, scrubbed of secrets; else `[path]`.
fn branch(text: &str, found: &mut Redactions) -> String {
    if branch_name(text) {
        found.text(text)
    } else {
        "[path]".into()
    }
}

/// Whether `name` is a valid git branch name, by `git check-ref-format
/// --branch`'s rules, and is not a path from the root, from home or from a
/// dot.
fn branch_name(name: &str) -> bool {
    !name.is_empty()
        && name != "HEAD"
        && !name.starts_with(['-', '/', '~', '.'])
        && !Path::new(name).is_absolute()
        && ref_name(&format!("refs/heads/{name}"))
}

/// Git's rules for a full ref name (git-check-ref-format): no component
/// starts with `.` or ends with `.lock`; no `..`, `@{`, `//` or `\`; no
/// control character, space, `~`, `^`, `:`, `?`, `*` or `[`; it neither
/// starts nor ends with `/`, does not end with `.`, and is not `@`.
fn ref_name(name: &str) -> bool {
    let forbidden = |c: char| {
        c.is_ascii_control() || matches!(c, ' ' | '~' | '^' | ':' | '?' | '*' | '[' | '\\')
    };
    name != "@"
        && !name.contains("..")
        && !name.contains("@{")
        && !name.contains("//")
        && !name.starts_with('/')
        && !name.ends_with('/')
        && !name.ends_with('.')
        && !name.chars().any(forbidden)
        && name
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.') && !part.ends_with(".lock"))
}

/// A provider name a transcript gives, as the record keeps it: scrubbed of
/// secrets, and `[path]` when it reads as one.
#[cfg(test)]
fn name(text: &str, found: &mut Redactions) -> String {
    let text = found.text(text);
    if path_like(&text) {
        "[path]".into()
    } else {
        text
    }
}

/// Whether an ordinary id can be written as it is: the versioned grammar
/// accepts the raw value and the scrub leaves it alone. Validation happens
/// before rendering; a scrubbed or terminal-filtered stand-in is never an
/// identity.
pub(crate) fn plain_id(id: &str) -> bool {
    crate::session_id::ordinary(id) && Redactions::default().text(id) == id
}

/// Whether a session and its native parent can be written as they are. The
/// only compound form is the exact Claude Code `<session>/<agentId>` shape;
/// other agents' ids and malformed compounds are quarantined, not flattened.
pub(crate) fn writable_id(s: &model::Session) -> bool {
    if !crate::session_id::agent_name(&s.agent) || Redactions::default().text(&s.id) != s.id {
        return false;
    }
    let parent = s.subagent_of();
    if parent.is_some_and(|parent| !crate::session_id::ordinary(parent)) {
        return false;
    }
    // A referenced parent identity must itself be ordinary. A Codex fork's
    // `forked_from_id` is exposed as `parent` in session headers and
    // message JSON, while `subagent_of()` names only the root — so the
    // parent field needs its own check (third independent review,
    // blocking). Two parents are not identity claims and are never
    // validated as ids: the unavailable marker, a said gap, and Pi's
    // `parentSession`, which pi-mono's session-manager writes as the parent
    // session's file path — a provenance reference like `cwd`, not an id
    // (fourth independent review, blocking: requiring an ordinary id
    // quarantined every legitimate persisted Pi fork). Pi parents reach
    // only the data-only JSON forms, whose safeguard is a tracked
    // follow-up.
    if s.agent != "pi"
        && s.parent.as_deref().is_some_and(|parent| {
            parent != model::Session::PARENT_UNAVAILABLE && !crate::session_id::ordinary(parent)
        })
    {
        return false;
    }
    crate::session_id::parse(&s.agent, &s.id, parent)
        .is_some_and(|parsed| parsed.version == crate::session_id::VERSION)
}

/// Whether an id read from a share has a safe native identity. Unlike a newly
/// read native session, a shared main record can itself be a Claude subagent
/// standing alone, so its compound parent is carried in the id rather than in
/// a separate field. This identity check is deliberately separate from output
/// redaction: a redacted marker is never substituted into the record's key.
fn shared_id(agent: &str, id: &str) -> bool {
    crate::session_id::agent_name(agent)
        && Redactions::default().text(id) == id
        && crate::session_id::parse_shared(agent, id)
            .is_some_and(|parsed| parsed.version == crate::session_id::VERSION)
}

/// Data-only output projection: replace secret-looking text visibly, while
/// leaving all other bytes (including legitimate multiline and Unicode data)
/// for the JSON encoder. Text output additionally uses [`clean`]. Every
/// untrusted string of a share record goes through it: a legacy share is
/// hostile input, and what crosses to a teammate must not carry a
/// secret-looking value. Bytes no rule redacts are left to the JSON encoder:
/// raw JSON is data, not terminal-safe text.
fn redacted(text: &str) -> String {
    Redactions::default().text(text)
}

/// Project one historical session for team JSON without changing the raw
/// record, its identity key, or the grouping built from that key. Every
/// untrusted string a legacy share can carry is visibly redacted: the
/// agent, the branch, the start and end times, each subagent's end time,
/// and the limitation kind names. Ids are never replaced by a marker:
/// quarantine already refuses any id a scrub would change, so a surviving
/// id is byte-identical to its redacted form, and the raw identity must
/// stay the identity. Grouping still uses the raw values.
fn projected_shared(session: &Shared) -> Shared {
    let mut projected = session.clone();
    projected.agent = redacted(&session.agent);
    projected.branch = session.branch.as_deref().map(redacted);
    projected.started_at = session.started_at.as_deref().map(redacted);
    projected.ended_at = session.ended_at.as_deref().map(redacted);
    projected.subagents = session
        .subagents
        .iter()
        .map(|sub| Subagent {
            id: sub.id.clone(),
            ended_at: sub.ended_at.as_deref().map(redacted),
        })
        .collect();
    // Records vessa writes keep limitation kinds to a fixed vocabulary, but
    // a legacy record can carry any key. Two hostile keys that redact to
    // the same marker keep their total, summed; legitimate keys are left
    // exactly as they are.
    if session
        .limitations
        .keys()
        .any(|kind| redacted(kind) != kind.as_str())
    {
        let mut kinds = BTreeMap::new();
        for (kind, n) in &session.limitations {
            *kinds.entry(redacted(kind)).or_insert(0) += n;
        }
        projected.limitations = kinds;
    }
    projected
}

/// Whether a whole shared family is safe. A bad subagent quarantines its
/// parent too, just as it does for a new share; no safe-looking root can
/// launder an unsafe member.
fn shared_family(session: &Shared) -> bool {
    if !shared_id(&session.agent, &session.id) {
        return false;
    }
    session.subagents.iter().all(|subagent| {
        if Redactions::default().text(&subagent.id) != subagent.id {
            return false;
        }
        crate::session_id::parse(&session.agent, &subagent.id, Some(&session.id))
            .is_some_and(|parsed| parsed.version == crate::session_id::VERSION)
    })
}

/// Remove unsafe families from an in-memory record read from history. The
/// record on disk is never changed; the returned families are tombstones for
/// the caller, so an older safe-looking record cannot become current again.
fn quarantine_record(record: &mut Record) -> Vec<Shared> {
    let mut quarantined = Vec::new();
    record.sessions.retain(|session| {
        if shared_family(session) {
            true
        } else {
            quarantined.push(session.clone());
            false
        }
    });
    quarantined
}

/// The keys a quarantined family occupies, including its subagents.  These
/// stay in memory only and are never formatted into a warning.
fn quarantined_keys(families: &[Shared]) -> HashSet<(String, String)> {
    families
        .iter()
        .flat_map(|session| {
            std::iter::once((session.agent.clone(), session.id.clone())).chain(
                session
                    .subagents
                    .iter()
                    .map(|subagent| (session.agent.clone(), subagent.id.clone())),
            )
        })
        .collect()
}

/// Drop a family's tombstoned subagents, called at insertion time during
/// the newest-first history walk. The tombstone set holds every key a
/// quarantined family occupies, including its subagents, but the insertion
/// check tests only top-level keys, so a quarantined child could otherwise
/// reappear nested under a different, older parent (first independent
/// review, look). Because the filter runs when the family is inserted, only
/// the tombstones of newer — or the same — shares apply to it: a newer
/// corrected share was inserted before an older tombstone existed and keeps
/// its children (second independent review, blocking).
fn drop_tombstoned_subagents(family: &mut Shared, quarantined: &HashSet<(String, String)>) {
    let agent = family.agent.clone();
    family
        .subagents
        .retain(|sub| !quarantined.contains(&(agent.clone(), sub.id.clone())));
}

/// The path-like rule shared by provider/model names and session ids; a
/// branch name has its own ([`branch_name`]). Kept here for the existing
/// provider/model characterization tests.
#[cfg(test)]
fn path_like(text: &str) -> bool {
    crate::session_id::path_like(text)
}

/// The kind of one of vessa's limitations. The record keeps the kind, a
/// name from this fixed list, and never the limitation's own words, which
/// quote record ids, other sessions' ids and names.
fn kind(said: &str) -> &'static str {
    // A subagent's limitation, as its session names it.
    let own = said
        .strip_prefix("subagent ")
        .and_then(|rest| rest.split_once(": "))
        .map_or(said, |(_, own)| own);
    if let Some((head, rest)) = own.split_once(": ") {
        if head.starts_with("line ") || head.starts_with("message ") {
            return if rest.starts_with("malformed JSON") || rest == "its data is not JSON" {
                "malformed_record"
            } else if rest.starts_with("subagent ")
                && rest.contains("was launched, but its transcript was not read")
            {
                "subagent_not_read"
            } else {
                "unreadable_record"
            };
        }
    }
    const OPENINGS: [(&str, &str); 4] = [
        ("Codex subagent lineage loops", "lineage_loop"),
        ("opencode subagent lineage loops", "lineage_loop"),
        (
            "its transcript and another session's hold copies",
            "copied_launch_records",
        ),
        ("messages unreadable", "messages_unreadable"),
    ];
    for (opening, kind) in OPENINGS {
        if own.starts_with(opening) {
            return kind;
        }
    }
    "other"
}

/// Limitation kinds with their counts, for a terminal.
fn kinds(limitations: &BTreeMap<String, usize>) -> String {
    limitations
        .iter()
        .map(|(kind, n)| format!("{} {n}", clean(kind)))
        .collect::<Vec<_>>()
        .join(", ")
}

fn time(text: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    chrono::DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|t| t.with_timezone(&chrono::Utc))
}

/// A time as the record writes it: RFC 3339, in UTC.
fn show(t: chrono::DateTime<chrono::Utc>) -> String {
    t.to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true)
}

// ---- where a session belongs -------------------------------------------------

/// The top folders of this clone's worktrees, the main one first, as git
/// lists them; an error outside a repository.
fn worktrees() -> Result<Vec<PathBuf>> {
    let args = ["worktree", "list", "--porcelain", "-z"];
    let out = output(&args, None, &[])?;
    if !out.status.success() {
        bail!(
            "not inside a git repository: run vessa share and vessa team in a clone of the project ({})",
            clean(String::from_utf8_lossy(&out.stderr).trim())
        );
    }
    Ok(listed(&out.stdout))
}

/// The worktree folders in `git worktree list --porcelain -z` output, the
/// bare repository's own entry left out.
fn listed(bytes: &[u8]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut current: Option<PathBuf> = None;
    let mut bare = false;
    for field in bytes.split(|b| *b == 0) {
        if field.is_empty() {
            if let Some(path) = current.take().filter(|_| !bare) {
                found.push(path);
            }
            bare = false;
        } else if let Some(path) = field.strip_prefix(b"worktree ") {
            current = Some(path_from(path));
        } else if field == b"bare" {
            bare = true;
        }
    }
    if let Some(path) = current.filter(|_| !bare) {
        found.push(path);
    }
    found
}

#[cfg(unix)]
fn path_from(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
}

#[cfg(not(unix))]
fn path_from(bytes: &[u8]) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
}

/// `path` as the file system resolves it, when it exists. One that no
/// longer does is normalized by its words (`.` dropped, `..` taking away
/// the name before it), then its longest part that exists is resolved and
/// the rest kept as given. None for a relative path.
fn canonical(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    if let Ok(real) = path.canonicalize() {
        return Some(real);
    }
    let normal = lexical(path);
    let mut missing = Vec::new();
    let mut at = normal.as_path();
    loop {
        if let Ok(real) = at.canonicalize() {
            return Some(missing.into_iter().rev().fold(real, |p, name| p.join(name)));
        }
        missing.push(at.file_name()?.to_owned());
        at = at.parent()?;
    }
}

/// `path` normalized by its words alone: `.` dropped, and `..` taking away
/// the name before it (never past the root).
fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// Whether the folder a session recorded is inside one of `roots`, the
/// canonical worktree folders: compared as paths, by their parts, after
/// canonicalizing it too. A session that recorded none belongs nowhere.
fn inside(cwd: &str, roots: &[PathBuf]) -> bool {
    !cwd.is_empty()
        && canonical(Path::new(cwd))
            .is_some_and(|cwd| roots.iter().any(|root| cwd.starts_with(root)))
}

/// The clone vessa runs in, and the rule that places a session in it, which
/// `share` and the commit hook both use: a session, with its subagents,
/// belongs to the clone by the folder it recorded, or by the files and
/// folders its structured tool calls name, inside one of its worktrees.
pub(crate) struct Here {
    /// The canonical top folders of the clone's worktrees.
    roots: Vec<PathBuf>,
    places: Places,
}

/// How a session belongs to the clone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Placed {
    /// The folder it recorded is inside a worktree.
    Folder,
    /// It recorded none inside, but named a file or folder inside one.
    Files,
}

impl Here {
    /// The clone of the folder vessa runs in; an error outside one.
    pub(crate) fn clone() -> Result<Self> {
        let roots: Vec<PathBuf> = worktrees()?.iter().filter_map(|w| canonical(w)).collect();
        ensure!(
            !roots.is_empty(),
            "git lists no worktree of this clone, so no session can be placed in it"
        );
        Ok(Here {
            roots,
            places: Places::default(),
        })
    }

    /// How a session with its subagents belongs to this clone, if it does.
    pub(crate) fn placed(&mut self, family: &model::Family) -> Option<Placed> {
        if inside(&family.main.cwd, &self.roots) {
            Some(Placed::Folder)
        } else if self.places.touches(family, &self.roots) {
            Some(Placed::Files)
        } else {
            None
        }
    }
}

/// Where the paths sessions touched are: each resolved once, and the
/// repository each folder is in. On this machine only, to decide: no path
/// is kept past the run, written, logged or printed.
#[derive(Default)]
struct Places {
    resolved: HashMap<PathBuf, Option<PathBuf>>,
    repository: HashMap<PathBuf, Option<PathBuf>>,
}

impl Places {
    fn resolve(&mut self, path: &Path) -> Option<PathBuf> {
        if let Some(known) = self.resolved.get(path) {
            return known.clone();
        }
        let resolved = canonical(path);
        self.resolved.insert(path.to_path_buf(), resolved.clone());
        resolved
    }

    /// The paths a session and its subagents touched.
    fn touched<'a>(family: &'a model::Family) -> impl Iterator<Item = &'a PathBuf> {
        std::iter::once(family.main)
            .chain(family.subagents.iter().copied())
            .flat_map(|s| &s.touched)
    }

    /// Whether a session or its subagents named a file or folder inside one
    /// of `roots` in a structured tool call.
    fn touches(&mut self, family: &model::Family, roots: &[PathBuf]) -> bool {
        Self::touched(family).any(|path| {
            self.resolve(path)
                .is_some_and(|path| roots.iter().any(|root| path.starts_with(root)))
        })
    }

    /// How many repositories a session touched: the one its folder is in,
    /// and those of the files and folders its tool calls name. The
    /// worktrees of one clone are one repository.
    fn repositories(&mut self, family: &model::Family) -> usize {
        let cwd = (!family.main.cwd.is_empty()).then(|| PathBuf::from(&family.main.cwd));
        let paths: Vec<PathBuf> = cwd
            .into_iter()
            .chain(Self::touched(family).cloned())
            .collect();
        let mut repositories = BTreeSet::new();
        for path in paths {
            if let Some(repository) = self.resolve(&path).and_then(|p| self.repository_of(&p)) {
                repositories.insert(repository);
            }
        }
        repositories.len()
    }

    /// The repository a resolved path is in, as its git common folder: the
    /// nearest folder above it with a `.git`, followed to the folder every
    /// worktree of that clone shares. None outside any.
    fn repository_of(&mut self, path: &Path) -> Option<PathBuf> {
        let mut visited = Vec::new();
        let mut found = None;
        for folder in path.ancestors() {
            if let Some(known) = self.repository.get(folder) {
                found = known.clone();
                break;
            }
            visited.push(folder.to_path_buf());
            if let Some(common) = common_dir(folder) {
                found = Some(common);
                break;
            }
        }
        for folder in visited {
            self.repository.insert(folder, found.clone());
        }
        found
    }
}

/// The git folder a worktree's `.git` leads to, shared by every worktree of
/// its clone: `.git` itself when a folder; else the folder its `gitdir:`
/// names, followed by that folder's `commondir` when there is one.
fn common_dir(folder: &Path) -> Option<PathBuf> {
    let git = folder.join(".git");
    let meta = std::fs::metadata(&git).ok()?;
    if meta.is_dir() {
        return git.canonicalize().ok();
    }
    let text = std::fs::read_to_string(&git).ok()?;
    let gitdir = folder.join(text.lines().find_map(|l| l.strip_prefix("gitdir:"))?.trim());
    match std::fs::read_to_string(gitdir.join("commondir")) {
        Ok(common) => gitdir.join(common.trim()).canonicalize().ok(),
        Err(_) => gitdir.canonicalize().ok(),
    }
}

// ---- git -----------------------------------------------------------------------

/// The team Git child's deadline (WP-03B, ratified 2026-12-27): 10 s, with
/// the shared 1 MiB per-stream cap (`crate::digest::OUTPUT_CAP`).
const TEAM_WAITS: std::time::Duration = std::time::Duration::from_secs(10);

/// git, run where vessa was started, saying what it says in one language.
pub(crate) fn output(args: &[&str], input: Option<&[u8]>, env: &[(&str, &str)]) -> Result<Output> {
    output_program(
        "git",
        args,
        input,
        env,
        TEAM_WAITS,
        crate::digest::OUTPUT_CAP,
    )
}

/// One team child, bounded (WP-03B, ratified 2026-12-27): within `waits`
/// and `cap` per stream, on timeout or over-cap the child is killed and
/// reaped and the failure is said — a visible gap, never a shorter answer
/// taken as the whole. `program` is parameterized so the bounds can be
/// vector-tested with a stub program.
fn output_program(
    program: &str,
    args: &[&str],
    input: Option<&[u8]>,
    env: &[(&str, &str)],
    waits: std::time::Duration,
    cap: usize,
) -> Result<Output> {
    let mut command = Command::new(program);
    command
        .args(args)
        .env("LC_ALL", "C")
        .envs(env.iter().copied())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let Some(input) = input else {
        let child = command
            .stdin(Stdio::null())
            .spawn()
            .context("could not start git")?;
        return crate::digest::wait_bounded(child, program, waits, cap).map_err(anyhow::Error::msg);
    };
    let mut child = command
        .stdin(Stdio::piped())
        .spawn()
        .context("could not start git")?;
    let mut stdin = child.stdin.take().context("git's stdin is piped")?;
    let bytes = input.to_vec();
    // Written beside the wait: git may answer before it has read it all.
    let (tx, rx) = std::sync::mpsc::channel();
    // The handle is dropped on purpose: the channel carries the result,
    // and a writer still blocked at the bound is left to die with the
    // process rather than joined.
    std::thread::spawn(move || {
        let result = stdin.write_all(&bytes);
        let _ = tx.send(result);
    });
    let started = std::time::Instant::now();
    let out = crate::digest::wait_bounded(child, program, waits, cap);
    // The child's own failure is said first, without waiting on the
    // writer. On the answer path the writer is waited within the
    // remainder of the same bound, never joined unconditionally and never
    // given a fresh deadline: a killed child hands it EPIPE, but a
    // descendant that inherited stdin without reading it can hold the
    // pipe open past the child's death, and an unconditional join would
    // outlive the deadline (review round 1, look; round 2, look). A
    // writer still blocked then is said, never waited out; the thread
    // dies with the process.
    let out = out.map_err(anyhow::Error::msg)?;
    let remaining = waits.saturating_sub(started.elapsed());
    let written = match rx.recv_timeout(remaining) {
        Ok(result) => result,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            return Err(anyhow!(
                "{program}'s input writer did not finish within the {} s bound; the answer is not trusted",
                waits.as_secs_f64()
            ));
        }
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            return Err(anyhow!("writing to {program} panicked"));
        }
    };
    if out.status.success() {
        written.with_context(|| format!("git {}", args.join(" ")))?;
    }
    Ok(out)
}

fn failed(args: &[&str], out: &Output) -> anyhow::Error {
    // Follow-up #77 (wave-1 LOW-1): git's stderr is external text, scrubbed
    // at the site and not only through main's global handler.
    anyhow!(
        "git {}: {}",
        args.join(" "),
        clean(String::from_utf8_lossy(&out.stderr).trim())
    )
}

/// What git printed, trimmed; an error when it failed.
fn git(args: &[&str], input: Option<&[u8]>, env: &[(&str, &str)]) -> Result<String> {
    let out = output(args, input, env)?;
    if !out.status.success() {
        return Err(failed(args, &out));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

pub(crate) fn run(args: &[&str]) -> Result<String> {
    git(args, None, &[])
}

/// The person git names here: `user.name` and `user.email`.
fn person() -> Result<Person> {
    let args = ["config", "-z", "--get-regexp", r"^user\.(name|email)$"];
    let out = output(&args, None, &[])?;
    // git says it found none with exit 1.
    if !out.status.success() && out.status.code() != Some(1) {
        return Err(failed(&args, &out));
    }
    let (mut name, mut email) = (None, None);
    for field in out.stdout.split(|b| *b == 0) {
        let field = String::from_utf8_lossy(field);
        match field.split_once('\n') {
            Some(("user.name", value)) => name = Some(value.trim().to_owned()),
            Some(("user.email", value)) => email = Some(value.trim().to_owned()),
            _ => {}
        }
    }
    match (name.filter(|n| !n.is_empty()), email.filter(|e| !e.is_empty())) {
        (Some(name), Some(email)) => Ok(Person { name, email }),
        _ => bail!(
            "vessa shares as the person git names here: set `git config user.name` and `git config user.email` first"
        ),
    }
}

/// The person's key: the first 16 hex digits of the git hash of the
/// lower-cased email, so a ref name does not spell the address.
fn key(email: &str) -> Result<String> {
    let lowered = email.trim().to_lowercase();
    let hash = git(&["hash-object", "--stdin"], Some(lowered.as_bytes()), &[])?;
    ensure!(
        hash.len() >= 16 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
        "git hash-object printed {hash:?}, not a hash"
    );
    Ok(hash[..16].to_owned())
}

/// A remote name vessa may hand git and put in a ref name: letters, digits,
/// `-`, `_` and `.`, and never an option.
fn remote_name(remote: &str) -> Result<()> {
    ensure!(
        !remote.is_empty()
            && !remote.starts_with(['-', '.'])
            && !remote.contains("..")
            && !remote.ends_with(".lock")
            && remote
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')),
        "--remote {remote:?} is not a remote name"
    );
    Ok(())
}

/// The commit each ref under `patterns` names, by ref.
fn refs(patterns: &[&str]) -> Result<BTreeMap<String, String>> {
    let mut args = vec!["for-each-ref", "--format=%(objectname) %(refname)"];
    args.extend(patterns);
    Ok(run(&args)?
        .lines()
        .filter_map(|line| line.split_once(' '))
        .map(|(commit, reference)| (reference.to_owned(), commit.to_owned()))
        .collect())
}

/// The record in each of `commits`, read with one git.
/// The records of `commits`, each or the reason it could not be read.
/// Follow-up #78 (wave-1 LOW-4): the read is bounded — a header line over
/// RECORD_HEADER_CAP bytes, a record file over RECORD_READ_CAP bytes, or a
/// string field over RECORD_FIELD_CAP characters is a said gap for that
/// record, never an unbounded parse, slice, or carry. Bytes beyond a cap are
/// drained to the sink in bounded chunks, so memory stays bounded even when
/// git wrote more; git's own output capture is bounded by the same caps here
/// rather than by `output`, which captures whole.
/// Run `work` within `waits`, killing and reaping the shared child when it
/// does not answer (WP-03B, ratified 2026-12-27): a stalled streaming child
/// must not hold a share open forever. The worker polls `try_wait` in brief
/// lock holdings, so the caller can always take the lock to kill; a worker
/// left running after a timeout finishes against the killed child and its
/// answer is dropped.
fn within_deadline<T: Send + 'static>(
    child: std::sync::Arc<std::sync::Mutex<std::process::Child>>,
    program: &str,
    waits: std::time::Duration,
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let result = work();
        let _ = send.send(result);
    });
    match receive.recv_timeout(waits) {
        Ok(result) => result,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            let mut child = child.lock().unwrap_or_else(|e| e.into_inner());
            let _ = child.kill();
            let _ = child.wait();
            Err(anyhow!(
                "{program} did not answer within {} s",
                waits.as_secs_f64()
            ))
        }
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            let mut child = child.lock().unwrap_or_else(|e| e.into_inner());
            let _ = child.kill();
            let _ = child.wait();
            Err(anyhow!("{program}'s worker stopped without answering"))
        }
    }
}

fn records(commits: &[String]) -> Result<Vec<Result<Record, String>>> {
    records_within(commits, TEAM_WAITS)
}

/// The records stream, within `waits` (WP-03B, ratified 2026-12-27). The
/// #78 per-record caps stay this child's bound rather than one total — a
/// single maximal record already exceeds 1 MiB — by the owner's word of
/// 2026-12-27 (review round 1, blocking); the deadline stops and says
/// every misbehavior.
fn records_within(
    commits: &[String],
    waits: std::time::Duration,
) -> Result<Vec<Result<Record, String>>> {
    if commits.is_empty() {
        return Ok(Vec::new());
    }
    let asked: String = commits.iter().map(|c| format!("{c}:{FILE}\n")).collect();
    let mut child = Command::new("git")
        .args(["cat-file", "--batch"])
        .env("LC_ALL", "C")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("could not start git")?;
    let stdin = child.stdin.take().context("git's stdin is piped")?;
    let stdout = child.stdout.take().context("git's stdout is piped")?;
    let stderr = child.stderr.take().context("git's stderr is piped")?;
    let shared = std::sync::Arc::new(std::sync::Mutex::new(child));
    let worker_child = shared.clone();
    let count = commits.len();
    within_deadline(shared, "git", waits, move || {
        let mut stdin = stdin;
        // Written beside the read: git may answer before it has read it all.
        let writer = std::thread::spawn(move || stdin.write_all(asked.as_bytes()));
        // Drained concurrently to EOF, keeping a bounded head: a stderr pipe
        // left unread until the stdout records arrive fills, git blocks
        // writing it, and both sides deadlock (review round 1, blocking); a
        // pipe closed at the cap while git still writes it hands git EPIPE
        // and aborts an otherwise valid share (review round 2, blocking).
        let err_reader = std::thread::spawn(move || {
            let mut stderr = stderr;
            drain_keeping_head(&mut stderr, STDERR_CAP).unwrap_or_default()
        });
        let mut stdout = stdout;
        let read = read_all(&mut stdout, count);
        drop(stdout);
        // Polled in brief lock holdings so a timed-out caller can always
        // take the lock to kill and reap.
        let status = loop {
            let mut guard = worker_child.lock().unwrap_or_else(|e| e.into_inner());
            match guard.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {
                    drop(guard);
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                Err(error) => return Err(anyhow!("git cannot be waited for: {error}")),
            }
        };
        let err_bytes = err_reader
            .join()
            .map_err(|_| anyhow!("reading git's stderr panicked"))?;
        let written = writer
            .join()
            .map_err(|_| anyhow!("writing to git panicked"))?;
        if !status.success() {
            let said = if err_bytes.len() > STDERR_CAP {
                format!("{}…", String::from_utf8_lossy(&err_bytes[..STDERR_CAP]))
            } else {
                String::from_utf8_lossy(&err_bytes).into_owned()
            };
            return Err(failed(
                &["cat-file", "--batch"],
                &Output {
                    status,
                    stdout: Vec::new(),
                    stderr: said.into_bytes(),
                },
            ));
        }
        written.context("writing to git's stdin")?;
        Ok(read)
    })
}

/// One record from git's `cat-file --batch` stream, bounded (see
/// [`records`]). The header line and the body are each read within their
/// caps; an over-cap body is drained in bounded chunks and said as a gap.
fn read_record(stdout: &mut impl std::io::Read) -> Result<Record, String> {
    // The header line, byte by byte within the cap: a line still without its
    // newline at the cap is a broken stream, said as such.
    let mut header = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        match stdout.read(&mut byte) {
            Ok(0) => return Err("git cat-file ended early".into()),
            Ok(_) if byte[0] == b'\n' => break,
            Ok(_) => {
                header.push(byte[0]);
                if header.len() > RECORD_HEADER_CAP {
                    // The rest of the line is drained, keeping the bytes
                    // (bounded), and the body a sized header names is
                    // drained too, so the next record still starts at its
                    // own header (review round 1, round 2 look). A line
                    // that names no size and is not "missing" leaves the
                    // stream unresynchronisable: said, and nothing past it
                    // is read. A drain that fails — the line runs past the
                    // drain bound or the stream errors mid-line — leaves
                    // the position inside the header, just as
                    // unresynchronisable (review round 3, look).
                    let rest = drain_to_newline(stdout, RECORD_READ_CAP)
                        .map_err(|error| format!("{UNRESYNCABLE}: {error}"))?;
                    header.extend_from_slice(&rest);
                    let line = String::from_utf8_lossy(&header).into_owned();
                    let last = line.rsplit(' ').next().unwrap_or("");
                    if last != "missing" {
                        match last.parse::<usize>() {
                            Ok(size) => {
                                std::io::copy(
                                    &mut stdout.by_ref().take((size as u64).saturating_add(1)),
                                    &mut std::io::sink(),
                                )
                                .map_err(|error| format!("draining git cat-file: {error}"))?;
                            }
                            Err(_) => {
                                return Err(format!(
                                    "{UNRESYNCABLE}: its cat-file header is over the {RECORD_HEADER_CAP} byte bound and names no size"
                                ));
                            }
                        }
                    }
                    return Err(format!(
                        "its cat-file header is over the {RECORD_HEADER_CAP} byte bound"
                    ));
                }
            }
            Err(error) => return Err(format!("reading git cat-file: {error}")),
        }
    }
    let header = String::from_utf8_lossy(&header).into_owned();
    let fields: Vec<&str> = header.split(' ').collect();
    match fields[..] {
        [_, "blob", size] => {
            let size: usize = size.parse().map_err(|_| "git cat-file size".to_owned())?;
            if size > RECORD_READ_CAP {
                // Drained in bounded chunks; the record is a said gap.
                std::io::copy(
                    &mut stdout.by_ref().take((size as u64).saturating_add(1)),
                    &mut std::io::sink(),
                )
                .map_err(|error| format!("draining git cat-file: {error}"))?;
                return Err(format!(
                    "its {FILE} is over the {RECORD_READ_CAP} byte read bound"
                ));
            }
            let mut body = vec![0u8; size];
            stdout
                .read_exact(&mut body)
                .map_err(|_| "git cat-file ended early".to_owned())?;
            let mut trailing = [0u8; 1];
            stdout
                .read_exact(&mut trailing)
                .map_err(|_| "git cat-file ended early".to_owned())?;
            let record =
                serde_json::from_slice::<Record>(&body).map_err(|error| error.to_string())?;
            // Fields are bounded before the schema is quoted, so an over-long
            // schema is a said gap, never a near-cap string carried into a
            // warning (review round 1, look).
            bounded_fields(&record)?;
            if record.schema != RECORD {
                return Err(format!("its schema is {:?}", record.schema));
            }
            Ok(record)
        }
        [.., "missing"] => Err(format!("it holds no {FILE}")),
        _ => {
            // Another kind of object: its body follows, and is skipped,
            // drained in bounded chunks like an over-cap record.
            if let Some(size) = fields.get(2).and_then(|s| s.parse::<usize>().ok()) {
                std::io::copy(
                    &mut stdout.by_ref().take((size as u64).saturating_add(1)),
                    &mut std::io::sink(),
                )
                .map_err(|error| format!("draining git cat-file: {error}"))?;
            }
            Err(format!("its {FILE} is no file"))
        }
    }
}

/// Follow-up #78: every string field of a record within RECORD_FIELD_CAP
/// characters, or the record is a said gap. Ids are grammar-checked later;
/// this bound is about what is read and carried, not what is written.
fn bounded_fields(record: &Record) -> Result<(), String> {
    let mut fields: Vec<(&str, &String)> = vec![
        ("schema", &record.schema),
        ("person.name", &record.person.name),
        ("person.email", &record.person.email),
        ("shared_at", &record.shared_at),
    ];
    for session in &record.sessions {
        fields.push(("session agent", &session.agent));
        fields.push(("session id", &session.id));
        if let Some(at) = &session.started_at {
            fields.push(("session started_at", at));
        }
        if let Some(at) = &session.ended_at {
            fields.push(("session ended_at", at));
        }
        if let Some(branch) = &session.branch {
            fields.push(("session branch", branch));
        }
        for subagent in &session.subagents {
            fields.push(("subagent id", &subagent.id));
            if let Some(at) = &subagent.ended_at {
                fields.push(("subagent ended_at", at));
            }
        }
        for kind in session.limitations.keys() {
            fields.push(("limitation kind", kind));
        }
    }
    for (field, value) in fields {
        if value.chars().count() > RECORD_FIELD_CAP {
            return Err(format!(
                "{field} is over the {RECORD_FIELD_CAP} character read bound"
            ));
        }
    }
    Ok(())
}

/// Drain to the next newline or EOF within `bound` bytes, returning the
/// bytes drained (the newline excluded), so an over-cap header does not
/// misalign the records that follow it and the body it names can be drained
/// too (review round 1, round 2 look).
fn drain_to_newline(reader: &mut impl std::io::Read, bound: usize) -> Result<Vec<u8>, String> {
    let mut drained = Vec::new();
    let mut byte = [0u8; 1];
    for _ in 0..bound {
        match reader.read(&mut byte) {
            Ok(0) => return Ok(drained),
            Ok(_) if byte[0] == b'\n' => return Ok(drained),
            Ok(_) => drained.push(byte[0]),
            Err(error) => return Err(format!("draining git cat-file: {error}")),
        }
    }
    Err("git cat-file stream is broken past the drain bound".into())
}

/// Read `reader` to EOF, keeping only the first `cap + 1` bytes for a
/// diagnostic. The pipe is always drained fully: closing it at the cap
/// while the writer still writes hands the writer EPIPE and aborts an
/// otherwise valid operation (review round 2, blocking).
fn drain_keeping_head(reader: &mut impl std::io::Read, cap: usize) -> std::io::Result<Vec<u8>> {
    let mut head = Vec::new();
    {
        let mut limited = reader.by_ref().take((cap as u64).saturating_add(1));
        limited.read_to_end(&mut head)?;
    }
    std::io::copy(reader, &mut std::io::sink())?;
    Ok(head)
}

/// The records of `count` asks, each or the reason it could not be read.
/// Once the stream is unresynchronisable no further record is read: a
/// misaligned read could attribute one commit's bytes to another (review
/// round 2, look).
fn read_all(stdout: &mut impl std::io::Read, count: usize) -> Vec<Result<Record, String>> {
    let mut read = Vec::new();
    let mut broken = false;
    for _ in 0..count {
        if broken {
            read.push(Err(UNRESYNCABLE.to_owned()));
            continue;
        }
        let result = read_record(stdout);
        if result
            .as_ref()
            .err()
            .is_some_and(|error| error.starts_with(UNRESYNCABLE))
        {
            broken = true;
        }
        read.push(result);
    }
    read
}

/// Review round 1 (blocking): the write side obeys the same bounds as the
/// read — a record over a bound is refused, said, and nothing is written,
/// so no ref ever holds a record that `team` must omit and that later
/// shares would abort reading.
fn record_within_bounds(record: &Record, bytes: &[u8]) -> Result<(), String> {
    if bytes.len() > RECORD_READ_CAP {
        return Err(format!(
            "the record is over the {RECORD_READ_CAP} byte read bound"
        ));
    }
    bounded_fields(record)
}

fn is_ancestor(ancestor: &str, descendant: &str) -> Result<bool> {
    let args = ["merge-base", "--is-ancestor", ancestor, descendant];
    let out = output(&args, None, &[])?;
    match out.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(failed(&args, &out)),
    }
}

/// Every commit reachable from `tips`, all parents of a join included, the
/// most recent first (git's date order: a commit before the ones it
/// follows, else by time), with its parents.
fn graph(tips: &[String]) -> Result<Vec<(String, Vec<String>)>> {
    if tips.is_empty() {
        return Ok(Vec::new());
    }
    let mut args = vec!["rev-list", "--date-order", "--parents"];
    args.extend(tips.iter().map(String::as_str));
    Ok(run(&args)?
        .lines()
        .filter_map(|line| {
            let mut ids = line.split(' ').map(str::to_owned);
            Some((ids.next()?, ids.collect()))
        })
        .collect())
}

/// The shares in the history of `tips`, the most recent first.
fn history(tips: &[String]) -> Result<Vec<(String, Result<Record, String>)>> {
    let commits: Vec<String> = graph(tips)?.into_iter().map(|(c, _)| c).collect();
    let read = records(&commits)?;
    Ok(commits.into_iter().zip(read).collect())
}

/// The commits a new share follows: this clone's share, and the remote's
/// as last fetched, each unless the other already holds it.
fn parents(local: Option<&str>, remote: Option<&str>) -> Result<Vec<String>> {
    Ok(match (local, remote) {
        (None, None) => Vec::new(),
        (Some(one), None) | (None, Some(one)) => vec![one.to_owned()],
        (Some(l), Some(r)) if l == r || is_ancestor(r, l)? => vec![l.to_owned()],
        (Some(l), Some(r)) if is_ancestor(l, r)? => vec![r.to_owned()],
        (Some(l), Some(r)) => vec![l.to_owned(), r.to_owned()],
    })
}

/// Writes the record as the one file of a commit on `parents`, made by
/// the person at `now`, exactly as its bytes are.
fn commit(record: &Record, bytes: &[u8], parents: &[String], now: u64) -> Result<String> {
    let blob = git(&["hash-object", "-w", "--stdin"], Some(bytes), &[])?;
    let tree = git(
        &["mktree"],
        Some(format!("100644 blob {blob}\t{FILE}\n").as_bytes()),
        &[],
    )?;
    let message = format!("vessa share: {}", many(record.sessions.len(), "session"));
    let mut args = vec!["commit-tree", "--no-gpg-sign", "-m", &message];
    for parent in parents {
        args.extend(["-p", parent]);
    }
    args.push(&tree);
    let when = format!("{now} +0000");
    let (name, email) = (&record.person.name, &record.person.email);
    git(
        &args,
        None,
        &[
            ("GIT_AUTHOR_NAME", name),
            ("GIT_AUTHOR_EMAIL", email),
            ("GIT_COMMITTER_NAME", name),
            ("GIT_COMMITTER_EMAIL", email),
            ("GIT_AUTHOR_DATE", &when),
            ("GIT_COMMITTER_DATE", &when),
        ],
    )
}

/// Pushes the person's ref. When the remote holds a share under the key
/// that this clone has not seen, it is fetched and nothing is pushed.
fn push(remote: &str, mine: &str, tracked: &str, commit: &str) -> Result<()> {
    let spec = format!("{mine}:{mine}");
    // That ref alone, whatever this clone's settings say of tags and
    // submodules.
    let args = [
        "push",
        "--porcelain",
        "--no-follow-tags",
        "--recurse-submodules=no",
        remote,
        &spec,
    ];
    let out = output(&args, None, &[])?;
    if out.status.success() {
        run(&["update-ref", tracked, commit])?;
        return Ok(());
    }
    let porcelain = String::from_utf8_lossy(&out.stdout);
    let moved = porcelain
        .lines()
        .any(|line| line.starts_with('!') && line.contains("[rejected]"));
    if !moved {
        // Follow-up #77 (wave-1 LOW-1): every external value in the message
        // is scrubbed at the site, not only through main's global handler.
        bail!(
            "your share is kept in this clone as {}, but the push to {} failed: {}",
            clean(mine),
            clean(remote),
            clean(String::from_utf8_lossy(&out.stderr).trim())
        );
    }
    let fetch = [
        "fetch",
        ONLY_THE_REFSPEC[0],
        ONLY_THE_REFSPEC[1],
        ONLY_THE_REFSPEC[2],
        ONLY_THE_REFSPEC[3],
        remote,
        &format!("+{mine}:{tracked}"),
    ];
    let whose = match output(&fetch, None, &[]) {
        Ok(out) if out.status.success() => match refs(&[tracked])?.get(tracked) {
            Some(theirs) => match records(std::slice::from_ref(theirs))?.pop() {
                Some(Ok(r)) => format!(
                    ", shared {} by {} <{}>,",
                    clean(&r.shared_at),
                    clean(&r.person.name),
                    clean(&r.person.email)
                ),
                _ => String::new(),
            },
            None => String::new(),
        },
        Ok(out) => format!(
            " (which could not be fetched: {})",
            clean(String::from_utf8_lossy(&out.stderr).trim())
        ),
        Err(error) => format!(
            " (which could not be fetched: {})",
            clean(&format!("{error:#}"))
        ),
    };
    bail!(
        "not pushed: {} holds a share under your key ({}){} that this clone has not seen. \
         Nothing on {} was overwritten, and your share is kept in this clone. \
         If that share was yours, from another clone or machine, run `vessa share` again: \
         it keeps the sessions of both and pushes. If it was not, someone else shares with your email: \
         give this clone your own with `git config user.email`.",
        clean(remote),
        clean(mine),
        whose,
        clean(remote)
    )
}

// ---- team ----------------------------------------------------------------------

/// How `team` groups the sessions, besides by person.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum By {
    Agent,
    Week,
    Branch,
}

impl By {
    fn name(by: Option<By>) -> &'static str {
        match by {
            None => "person",
            Some(By::Agent) => "agent",
            Some(By::Week) => "week",
            Some(By::Branch) => "branch",
        }
    }

    /// What a group stands for when its key is unknown.
    fn unknown(by: Option<By>) -> &'static str {
        match by {
            Some(By::Week) => "(undated)",
            Some(By::Branch) => "(no branch recorded)",
            _ => "(unknown)",
        }
    }
}

/// What one person shared: the latest record of each session in their
/// ref's history.
struct Shares {
    key: String,
    /// The person, as their most recent share names them.
    person: Person,
    /// When their most recent share was made, and its own warnings.
    shared_at: String,
    source_warnings: usize,
    /// How many shares their history holds.
    shares: usize,
    sessions: Vec<Shared>,
    /// Records of a subagent alone that a session of theirs names: counted
    /// with that session, not apart.
    folded: usize,
    /// Of those, records shared after their session's, with other numbers
    /// than it holds for them: what they add is not counted.
    newer: usize,
    /// This clone's share of theirs is on the remote, as last fetched.
    pushed: bool,
}

impl Shares {
    /// Their most recent share had warnings, a session's latest record is
    /// partial, or a subagent's own record is newer than what its session
    /// holds of it.
    fn partial(&self) -> bool {
        self.source_warnings > 0 || self.newer > 0 || self.sessions.iter().any(|s| s.partial)
    }
}

type SessionKey = (String, String, String);

/// Distinct session families, grouped without reading any conversation.
#[derive(Default)]
struct Group {
    key: Option<String>,
    people: BTreeSet<String>,
    sessions: BTreeSet<SessionKey>,
    partial: BTreeSet<SessionKey>,
    /// Sessions that touched several repositories.
    several: BTreeSet<SessionKey>,
}

impl Group {
    fn add(&mut self, who: &str, s: &Shared) {
        let id = (who.to_owned(), s.agent.clone(), s.id.clone());
        self.people.insert(who.to_owned());
        self.sessions.insert(id.clone());
        if s.partial {
            self.partial.insert(id.clone());
        }
        if s.repositories_touched.is_some() {
            self.several.insert(id.clone());
        }
    }

    fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "key": self.key.as_deref().map(redacted),
            "people": self.people.len(), "sessions": self.sessions.len(),
            "partial_sessions": self.partial.len(),
            "sessions_in_several_repositories": self.several.len(),
        })
    }
}

fn people(n: usize) -> String {
    if n == 1 {
        "1 person".into()
    } else {
        format!("{n} people")
    }
}

/// The ISO week of a time, as `stats --period week` names it.
fn week(text: &str) -> Option<String> {
    use chrono::Datelike;
    let t = time(text)?;
    Some(format!(
        "{}-W{:02}",
        t.iso_week().year(),
        t.iso_week().week()
    ))
}

/// What the team shared, read from this clone's refs after fetching the
/// remote's, unless `fetch` is false: each person's history, this clone's
/// copy and the remote's together, and in it the latest record of each
/// session.
pub fn team(remote: &str, fetch: bool, by: Option<By>, json: bool) -> Result<i32> {
    remote_name(remote)?;
    let probe = ["rev-parse", "--git-dir"];
    let out = output(&probe, None, &[])?;
    if !out.status.success() {
        bail!(
            "not inside a git repository: run vessa share and vessa team in a clone of the project ({})",
            clean(String::from_utf8_lossy(&out.stderr).trim())
        );
    }
    let tracked = fetched(remote);
    let mut warnings = Vec::new();
    let mut was_fetched = false;
    if fetch {
        let refspec = format!("+{SHARED}*:{tracked}*");
        let args = [
            "fetch",
            ONLY_THE_REFSPEC[0],
            ONLY_THE_REFSPEC[1],
            ONLY_THE_REFSPEC[2],
            ONLY_THE_REFSPEC[3],
            "--prune",
            remote,
            &refspec,
        ];
        // Warnings are scrubbed where they are displayed — team's warning
        // loop cleans each one — not only through main's global handler;
        // the construction sites interpolate external text raw on purpose
        // so it is scrubbed exactly once (review round 1, look).
        match output(&args, None, &[]) {
            Ok(out) if out.status.success() => was_fetched = true,
            Ok(out) => warnings.push(format!(
                "could not fetch from {remote}, so shares made since this clone last fetched are missing: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            )),
            Err(error) => warnings.push(format!(
                "could not fetch from {remote}, so shares made since this clone last fetched are missing: {error:#}"
            )),
        }
    }

    // Each person's ref: this clone's copy and the remote's.
    let mut keys: BTreeMap<String, (Option<String>, Option<String>)> = BTreeMap::new();
    for (reference, commit) in refs(&[SHARED, &tracked])? {
        if let Some(key) = reference.strip_prefix(SHARED) {
            keys.entry(key.to_owned()).or_default().0 = Some(commit);
        } else if let Some(key) = reference.strip_prefix(&tracked) {
            keys.entry(key.to_owned()).or_default().1 = Some(commit);
        }
    }
    // Every person's history, read with one git each for the commits and
    // their records.
    let tips: Vec<String> = keys
        .values()
        .flat_map(|(l, r)| l.iter().chain(r))
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let order = graph(&tips)?;
    let parents: HashMap<&str, &[String]> = order
        .iter()
        .map(|(c, p)| (c.as_str(), p.as_slice()))
        .collect();
    let commits: Vec<String> = order.iter().map(|(c, _)| c.clone()).collect();
    let mut records: HashMap<&str, Result<Record, String>> = commits
        .iter()
        .map(String::as_str)
        .zip(records(&commits)?)
        .collect();
    let mut shares = Vec::new();
    for (key, (local, theirs)) in &keys {
        // The commits this person's copies reach.
        let mut reach: HashSet<&str> = HashSet::new();
        let mut todo: Vec<&str> = local.iter().chain(theirs).map(String::as_str).collect();
        while let Some(commit) = todo.pop() {
            if reach.insert(commit) {
                todo.extend(
                    parents
                        .get(commit)
                        .into_iter()
                        .flat_map(|p| p.iter().map(String::as_str)),
                );
            }
        }
        // Each session's latest record, with how recent its share is (0 the
        // most recent).
        let mut latest: BTreeMap<(String, String), (usize, Shared)> = BTreeMap::new();
        let mut newest: Option<(Person, String, usize)> = None;
        let mut count = 0;
        let mut quarantined_before = HashSet::new();
        for commit in commits
            .iter()
            .map(String::as_str)
            .filter(|c| reach.contains(c))
        {
            match records.remove(commit) {
                Some(Ok(mut record)) => {
                    let quarantined = quarantine_record(&mut record);
                    quarantined_before.extend(quarantined_keys(&quarantined));
                    if !quarantined.is_empty() {
                        // This changes only the in-memory projection. The
                        // share's commit and its bytes remain untouched.
                        record.source_warnings += 1;
                        warnings.push(format!(
                            "{} with an unsafe session id in share {commit} left out; history was not changed",
                            many(quarantined.len(), "session"),
                        ));
                    }
                    newest.get_or_insert((record.person, record.shared_at, record.source_warnings));
                    for s in record.sessions {
                        let key = (s.agent.clone(), s.id.clone());
                        if !quarantined_before.contains(&key) {
                            // Insertion-time filter, as in `share`: only the
                            // tombstones of newer shares apply to this older
                            // record, so a newer correction keeps its
                            // children (second independent review, blocking).
                            let mut s = s;
                            drop_tombstoned_subagents(&mut s, &quarantined_before);
                            latest.entry(key).or_insert((count, s));
                        }
                    }
                    count += 1;
                }
                Some(Err(why)) => warnings.push(format!(
                    // Scrubbed at the display site (team's warning loop), once.
                    "the share {commit} under {key} cannot be read, so it is left out: {why}"
                )),
                None => {}
            }
        }
        let Some((person, shared_at, source_warnings)) = newest else {
            continue;
        };
        // A later subagent trace can make its parent snapshot incomplete.
        let mut named = BTreeMap::new();
        for (at, s) in latest.values() {
            for sub in &s.subagents {
                named.insert(
                    (s.agent.clone(), sub.id.clone()),
                    (*at, sub.ended_at.clone()),
                );
            }
        }
        let newer = latest
            .iter()
            .filter(|(key, (at, s))| {
                named.get(*key).is_some_and(|(session_at, held)| {
                    at < session_at && (&s.ended_at != held || s.partial)
                })
            })
            .count();
        let before = latest.len();
        latest.retain(|key, _| !named.contains_key(key));
        let latest: BTreeMap<(String, String), Shared> =
            latest.into_iter().map(|(k, (_, s))| (k, s)).collect();
        let pushed = match (local, theirs) {
            (None, _) => true,
            (Some(_), None) => false,
            (Some(l), Some(r)) => l == r || is_ancestor(l, r)?,
        };
        shares.push(Shares {
            key: key.clone(),
            person,
            shared_at,
            source_warnings,
            shares: count,
            folded: before - latest.len(),
            newer,
            sessions: latest.into_values().collect(),
            pushed,
        });
    }
    shares.sort_by_key(|s| {
        (
            s.person.name.to_lowercase(),
            s.person.email.to_lowercase(),
            s.key.clone(),
        )
    });

    let mut total = Group::default();
    let mut groups: Vec<Group> = Vec::new();
    let mut index: HashMap<Option<String>, usize> = HashMap::new();
    for share in &shares {
        if by.is_none() {
            // A person with no session still has a block.
            index.entry(Some(share.key.clone())).or_insert_with(|| {
                groups.push(Group {
                    key: Some(share.key.clone()),
                    ..Group::default()
                });
                groups.len() - 1
            });
        }
        for s in &share.sessions {
            let key = match by {
                None => Some(share.key.clone()),
                Some(By::Agent) => Some(s.agent.clone()),
                Some(By::Week) => s.started_at.as_deref().and_then(week),
                Some(By::Branch) => s.branch.clone(),
            };
            let at = *index.entry(key.clone()).or_insert_with(|| {
                groups.push(Group {
                    key,
                    ..Group::default()
                });
                groups.len() - 1
            });
            groups[at].add(&share.key, s);
            total.add(&share.key, s);
        }
    }
    if by.is_some() {
        // In key order, the unknown last; by person, in the people's order.
        groups.sort_by(|a, b| (a.key.is_none(), &a.key).cmp(&(b.key.is_none(), &b.key)));
    }
    let partial_people = shares.iter().filter(|s| s.partial()).count();
    let code = if partial_people == 0 && warnings.is_empty() {
        0
    } else {
        4
    };

    if json {
        let people: Vec<serde_json::Value> = shares
            .iter()
            .map(|s| {
                let sessions = s.sessions.iter().map(projected_shared).collect::<Vec<_>>();
                serde_json::json!({
                    "key": redacted(&s.key), "name": redacted(&s.person.name),
                    "email": redacted(&s.person.email),
                    "shared_at": redacted(&s.shared_at), "shares": s.shares, "pushed": s.pushed,
                    "partial": s.partial(), "source_warnings": s.source_warnings,
                    "subagents_counted_with_their_session": s.folded,
                    "subagents_newer_than_their_session": s.newer, "sessions": sessions,
                })
            })
            .collect();
        let warnings = warnings
            .iter()
            .map(|warning| redacted(warning))
            .collect::<Vec<_>>();
        let mut sum = total.json();
        sum.as_object_mut()
            .context("a group is an object")?
            .remove("key");
        crate::json(&serde_json::json!({
            "schema": TEAM, "remote": remote, "fetched": was_fetched, "by": By::name(by),
            "people": people, "groups": groups.iter().map(Group::json).collect::<Vec<_>>(),
            "total": sum, "warnings": warnings,
        }))?;
    } else {
        print_team(remote, fetch, was_fetched, by, &shares, &groups, &total);
    }
    for warning in &warnings {
        eprintln!("vessa: {}", clean(warning));
    }
    if code == 4 {
        eprintln!(
            "vessa: partial team traces (exit 4): {} partial, {}",
            people(partial_people),
            many(warnings.len(), "warning"),
        );
    }
    Ok(code)
}

fn print_team(
    remote: &str,
    fetch: bool,
    was_fetched: bool,
    by: Option<By>,
    shares: &[Shares],
    groups: &[Group],
    total: &Group,
) {
    let source = if was_fetched {
        format!("fetched from {}", clean(remote))
    } else if fetch {
        format!("could not fetch from {}", clean(remote))
    } else {
        "not fetched (--no-fetch)".into()
    };
    if shares.is_empty() {
        println!("Nobody has shared traces for this repository yet ({source}). `vessa share` shares yours.");
        return;
    }
    println!(
        "Team traces of this repository · {} shared · {source}",
        match shares.len() {
            1 => "1 person has".into(),
            n => format!("{n} people have"),
        }
    );
    let about = |s: &Shares| {
        let mut said = format!(
            "{} <{}> · last shared {} · {}",
            clean(&s.person.name),
            clean(&s.person.email),
            clean(&s.shared_at),
            many(s.sessions.len(), "session"),
        );
        let partial = s.sessions.iter().filter(|x| x.partial).count();
        if partial > 0 {
            said += &format!(" · {partial} partial");
        }
        let several = s
            .sessions
            .iter()
            .filter(|x| x.repositories_touched.is_some())
            .count();
        if several > 0 {
            said += &format!(" · {several} also in other repositories");
        }
        if s.folded > 0 {
            said += &format!(
                " · {} counted with {}",
                many(s.folded, "subagent"),
                if s.folded == 1 {
                    "its session"
                } else {
                    "their sessions"
                }
            );
        }
        if s.newer > 0 {
            said += &format!(
                " · partial: {} went on after {} shared, not counted",
                many(s.newer, "subagent"),
                if s.newer == 1 {
                    "its session was"
                } else {
                    "their sessions were"
                }
            );
        }
        if s.source_warnings > 0 {
            said += &format!(
                " · partial: {} unreadable in the latest share",
                many(s.source_warnings, "source")
            );
        }
        if !s.pushed {
            said += " · not pushed";
        }
        said
    };
    if by.is_none() {
        for share in shares {
            println!();
            println!("{}", about(share));
        }
    } else {
        println!();
        println!("By {}", By::name(by));
        for group in groups {
            let mut said = format!(
                "{} · {} · {}",
                group
                    .key
                    .as_deref()
                    .map_or_else(|| By::unknown(by).to_owned(), clean),
                people(group.people.len()),
                many(group.sessions.len(), "session"),
            );
            if !group.partial.is_empty() {
                said += &format!(" · {} partial", group.partial.len());
            }
            println!("{said}");
        }
        println!();
        println!("Shared by");
        for share in shares {
            println!("  {}", about(share));
        }
    }
    println!();
    let mut said = format!(
        "Team total · {} · {}",
        people(total.people.len()),
        many(total.sessions.len(), "session")
    );
    if !total.partial.is_empty() {
        said += &format!(" · {} partial", total.partial.len());
    }
    println!("{said}");
    if !total.several.is_empty() {
        println!();
        println!(
            "{} touched several repositories and {} in full in each; totals across repositories would count {} more than once:",
            many(total.several.len(), "session"),
            if total.several.len() == 1 { "counts" } else { "count" },
            if total.several.len() == 1 { "it" } else { "them" },
        );
        for share in shares {
            for s in &share.sessions {
                if let Some(n) = s.repositories_touched {
                    println!(
                        "  {} · {} {} · {n} repositories",
                        clean(&share.person.name),
                        clean(&s.agent),
                        clean(&s.id),
                    );
                }
            }
        }
    }
    if !total.partial.is_empty() {
        println!();
        println!("Partial sessions: their traces are incomplete");
        for share in shares {
            for s in share.sessions.iter().filter(|s| s.partial) {
                println!(
                    "  {} · {} {} · {}",
                    clean(&share.person.name),
                    clean(&s.agent),
                    clean(&s.id),
                    kinds(&s.limitations)
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WP-03B (ratified 2026-12-27): within_deadline kills and reaps a
    /// child whose work does not answer in time, and says the gap; work
    /// that answers in time passes through whole. The kill removed, the
    /// hang vector goes red.
    #[cfg(unix)]
    #[test]
    fn within_deadline_kills_and_reaps_a_child_that_does_not_answer() {
        let spawn = || {
            std::process::Command::new("sh")
                .args(["-c", "sleep 5"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("sh spawns")
        };
        // A worker that never answers in time: killed, reaped, said.
        let child = std::sync::Arc::new(std::sync::Mutex::new(spawn()));
        let started = std::time::Instant::now();
        let said = within_deadline(
            child.clone(),
            "sh",
            std::time::Duration::from_millis(200),
            || {
                std::thread::sleep(std::time::Duration::from_secs(5));
                Ok(())
            },
        );
        match said {
            Err(why) => assert!(why.to_string().contains("did not answer"), "{why}"),
            Ok(()) => panic!("the hang was waited out whole"),
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(3));
        // Reaped: the shared child reports an exit status now.
        let status = child
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .try_wait()
            .expect("waited")
            .expect("reaped");
        assert!(!status.success(), "the killed child did not succeed");
        // Work that answers in time passes through whole.
        let child = std::sync::Arc::new(std::sync::Mutex::new(spawn()));
        let out = within_deadline(child, "sh", std::time::Duration::from_secs(5), || Ok(42))
            .expect("quick work passes");
        assert_eq!(out, 42);
    }

    /// WP-03B (ratified 2026-12-27): the team child is bounded — a hanging
    /// program is killed and said at the deadline, a flooding one stopped
    /// at the cap, and the stdin path still writes beside the wait. The
    /// bound removed (wait_with_output restored), the hang vector goes red.
    #[cfg(unix)]
    #[test]
    fn the_team_child_is_bounded_by_deadline_and_cap() {
        // A hanging program: killed and said at the deadline, promptly.
        let started = std::time::Instant::now();
        let said = output_program(
            "sh",
            &["-c", "sleep 5"],
            None,
            &[],
            std::time::Duration::from_millis(200),
            crate::digest::OUTPUT_CAP,
        );
        match said {
            Err(why) => assert!(why.to_string().contains("did not answer"), "{why}"),
            Ok(_) => panic!("the hang was waited out whole"),
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(3));
        // A flooding program: stopped at the cap, said.
        let said = output_program(
            "sh",
            &["-c", "yes x | head -c 2000000"],
            None,
            &[],
            std::time::Duration::from_secs(30),
            crate::digest::OUTPUT_CAP,
        );
        match said {
            Err(why) => assert!(why.to_string().contains("wrote more than"), "{why}"),
            Ok(out) => panic!("the flood was read whole: {} bytes", out.stdout.len()),
        }
        // The stdin path still writes beside the wait and answers whole.
        let out = output_program(
            "sh",
            &["-c", "cat"],
            Some(b"hello"),
            &[],
            std::time::Duration::from_secs(5),
            crate::digest::OUTPUT_CAP,
        )
        .expect("cat answers");
        assert_eq!(out.stdout, b"hello");
        // A hanging program with input: said at the deadline; the writer
        // is not waited out past it.
        let said = output_program(
            "sh",
            &["-c", "sleep 5"],
            Some(b"x"),
            &[],
            std::time::Duration::from_millis(200),
            crate::digest::OUTPUT_CAP,
        );
        assert!(said.is_err(), "the hang with input is said");
    }

    /// Review round 1 (look): a descendant that inherited stdin without
    /// reading it holds the pipe open past the child's death, so an
    /// unconditional writer join outlives the deadline. The bounded wait
    /// removed, this test goes red by taking the descendant's whole sleep.
    #[cfg(unix)]
    #[test]
    fn a_writer_blocked_by_a_descendant_is_said_within_the_bound() {
        // The child exits at once; its background sleep keeps the pipe's
        // read end open without reading (fd 3 saved before the shell's
        // async stdin redirection, stdout and stderr sent to /dev/null so
        // the child's own pipes reach EOF at its exit), so a 1 MiB input
        // blocks the writer past the child's death.
        let input = vec![b'x'; 1 << 20];
        let started = std::time::Instant::now();
        let said = output_program(
            "sh",
            &["-c", "exec 3<&0; sleep 6 <&3 >/dev/null 2>&1 & exit 0"],
            Some(&input),
            &[],
            std::time::Duration::from_millis(500),
            crate::digest::OUTPUT_CAP,
        );
        match said {
            Err(why) => assert!(
                why.to_string().contains("input writer did not finish"),
                "{why}"
            ),
            Ok(_) => panic!("the blocked writer was waited out whole"),
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(4));
    }

    /// Review round 2 (look): the writer's wait is the remainder of the
    /// same bound, not a fresh deadline — a child that exits near the
    /// deadline with a descendant holding stdin cannot stretch the
    /// operation to nearly twice the bound. A fresh `recv_timeout(waits)`
    /// spliced back, this test goes red by taking the whole second wait.
    #[cfg(unix)]
    #[test]
    fn a_writer_wait_is_the_remainder_of_the_bound_not_a_fresh_deadline() {
        // The child exits at 0.7 s of a 1 s bound; its background sleep
        // holds the stdin pipe open without reading, so the writer is
        // still blocked when the child stops. Within the remainder the
        // operation answers at about 1 s; a fresh 1 s wait would take
        // about 1.7 s.
        let input = vec![b'x'; 1 << 20];
        let started = std::time::Instant::now();
        let said = output_program(
            "sh",
            &[
                "-c",
                "exec 3<&0; sleep 6 <&3 >/dev/null 2>&1 & sleep 0.7; exit 0",
            ],
            Some(&input),
            &[],
            std::time::Duration::from_millis(1000),
            crate::digest::OUTPUT_CAP,
        );
        match said {
            Err(why) => assert!(
                why.to_string().contains("input writer did not finish"),
                "{why}"
            ),
            Ok(_) => panic!("the blocked writer was waited out whole"),
        }
        assert!(
            started.elapsed() < std::time::Duration::from_millis(1350),
            "took {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn each_limitation_vessa_writes_has_its_kind() {
        let cases = [
            ("line 2: malformed JSON: expected value at line 1 column 1", "malformed_record"),
            ("message 7: its data is not JSON", "malformed_record"),
            (
                "line 3: subagent s1/ghost was launched, but its transcript was not read",
                "subagent_not_read",
            ),
            (
                "line 3: subagent s1/ghost was launched, but its transcript was not read; s2 holds the same launch record, and no transcript read shows which session ran it",
                "subagent_not_read",
            ),
            (
                "Codex subagent lineage loops (a -> b -> a); its root session is unknown, so it counts as a session of its own",
                "lineage_loop",
            ),
            (
                "opencode subagent lineage loops (a -> b -> a); its root session is unknown, so it counts as a session of its own",
                "lineage_loop",
            ),
            (
                "its transcript and another session's hold copies of each other's launch records, so where the requests they share began is unknown; each is counted with the first session by id",
                "copied_launch_records",
            ),
            (
                "messages unreadable: sqlite3 failed on /Users/ada/opencode.db",
                "messages_unreadable",
            ),
            ("subagent s1/agent-a: line 4: malformed JSON: EOF", "malformed_record"),
            ("something vessa will say one day", "other"),
        ];
        for (said, expected) in cases {
            assert_eq!(kind(said), expected, "{said}");
        }
    }

    #[test]
    fn a_name_that_reads_as_a_path_is_withheld() {
        for path in [
            "/Users/ada/models/local.gguf",
            "~/models/x",
            "./model",
            "../model",
            r"C:\models\x",
            "C:/models/x",
            r"\\server\share",
            "file:///tmp/x",
            r"models\x",
            "models/private.gguf",
            "private.GGUF",
            "weights.safetensors",
            "feat/team",
            "anthropic/claude-opus",
            ".hidden",
        ] {
            assert!(path_like(path), "{path}");
        }
        for name in [
            "demo-model",
            "glm-4.6",
            "claude-3.5",
            "gpt-5.1-codex",
            "llama3:8b",
            "HEAD",
            "main",
        ] {
            assert!(!path_like(name), "{name}");
        }
        let mut found = Redactions::default();
        assert_eq!(name("/home/ada/x.gguf", &mut found), "[path]");
        assert_eq!(name("feat/team", &mut found), "[path]");
        let key = ["gh", "p_", "Ab3dE5gH7jK9mN1pQ3sT5vW7yZ9bC1dF3hJ5"].concat();
        assert_eq!(name(&key, &mut found), "[redacted]");
    }

    #[test]
    fn a_branch_name_is_kept_when_git_would_take_it() {
        // Each as `git check-ref-format --branch` judges it.
        for valid in [
            "main",
            "feat/team",
            "user/ada/x",
            "release-1.2",
            "fix_it",
            "@",
        ] {
            assert!(branch_name(valid), "{valid}");
        }
        for invalid in [
            "",
            "HEAD",
            "/abs/path",
            "~/x",
            ".hidden",
            "feat/.x",
            "a..b",
            "a b",
            "x.lock",
            "a//b",
            "-x",
            "a:b",
            r"C:\x",
            r"a\b",
            "x/",
            "x.",
            "a@{b",
            "a*b",
            "a[b",
            "a?b",
            "a^b",
        ] {
            assert!(!branch_name(invalid), "{invalid}");
        }
        let mut found = Redactions::default();
        assert_eq!(branch("feat/team", &mut found), "feat/team");
        assert_eq!(branch("~/secret", &mut found), "[path]");
    }

    #[test]
    fn a_missing_path_is_normalized_by_its_words() {
        assert_eq!(lexical(Path::new("/a/./b/../c")), PathBuf::from("/a/c"));
        assert_eq!(lexical(Path::new("/../a")), PathBuf::from("/a"));
        assert_eq!(lexical(Path::new("/a/b/../../..")), PathBuf::from("/"));
    }

    #[test]
    fn an_id_with_a_separator_is_written_only_as_a_claude_subagent_s() {
        let session = |agent: &str, id: &str, parent: Option<&str>| model::Session {
            agent: agent.into(),
            id: id.into(),
            parent: parent.map(str::to_owned),
            started_at: None,
            cwd: String::new(),
            source: String::new(),
            source_sha256: None,
            last_at: None,
            limitations: Vec::new(),
            ohjaa: Vec::new(),
            entrypoint: None,
            originator: None,
            branch: None,
            touched: Default::default(),
            launched: Vec::new(),
            root: None,
            subagent: false,
            partly_sidechain: false,
        };
        assert!(writable_id(&session("claude", "s-1", None)));
        assert!(writable_id(&session("claude", "s-1/agent-a", Some("s-1"))));
        // An ordinary parented id remains ordinary in both native and legacy
        // shared records; only the compound form needs the exact parent.
        assert!(writable_id(&session("claude", "child-1", Some("s-1"))));
        let shared = Shared {
            agent: "claude".into(),
            id: "s-1".into(),
            started_at: None,
            ended_at: None,
            branch: None,
            subagents: vec![Subagent {
                id: "child-1".into(),
                ended_at: None,
            }],
            repositories_touched: None,
            partial: false,
            limitations: Default::default(),
        };
        assert!(shared_family(&shared));
        assert!(!writable_id(&session(
            "claude",
            "s-1/agent-a/b",
            Some("s-1")
        )));
        assert!(!writable_id(&session("claude", "s-1/x.gguf", Some("s-1"))));
        assert!(!writable_id(&session("claude", "drafts/plan", None)));
        assert!(!writable_id(&session(
            "claude",
            "drafts/plan",
            Some("other")
        )));
        assert!(!writable_id(&session("codex", "s-1/agent-a", Some("s-1"))));
        assert!(!writable_id(&session("pi", r"notes\plan", None)));
        let key = ["gh", "p_", "Ab3dE5gH7jK9mN1pQ3sT5vW7yZ9bC1dF3hJ5"].concat();
        assert!(!writable_id(&session("claude", &key, None)));
        // A referenced parent identity must itself be ordinary: a Codex
        // fork's `forked_from_id` or a pi `parentSession` is exposed as
        // `parent`, and `subagent_of()` names only the root (third
        // independent review, blocking).
        assert!(!writable_id(&session("codex", "fork-1", Some(&key))));
        assert!(writable_id(&session("codex", "fork-1", Some("root-1"))));
        // Pi writes parentSession as the parent session's file path, a
        // provenance reference like cwd rather than an identity claim, so
        // it is not validated as an id (fourth independent review,
        // blocking).
        assert!(writable_id(&session("pi", "pi-1", Some(&key))));
        assert!(writable_id(&session(
            "pi",
            "pi-fork",
            Some("/home/ada/.pi/agent/sessions/2026-09-30T09-00-00Z_ab12cd.jsonl")
        )));
        // The unavailable marker is a said gap, not an identity claim.
        assert!(writable_id(&session(
            "codex",
            "codex-sub",
            Some(crate::model::Session::PARENT_UNAVAILABLE)
        )));
    }

    #[test]
    fn worktrees_are_read_from_porcelain_and_a_bare_entry_is_left_out() {
        let listing =
            b"worktree /srv/repo.git\0bare\0\0worktree /home/ada/wt\0HEAD 0123\0branch refs/heads/x\0\0worktree C:/Users/ada/w2\0HEAD 4567\0detached\0prunable gitdir file points to non-existent location\0\0";
        assert_eq!(
            listed(listing),
            vec![
                PathBuf::from("/home/ada/wt"),
                PathBuf::from("C:/Users/ada/w2")
            ]
        );
    }

    #[test]
    fn a_folder_is_inside_by_its_parts_after_canonicalizing() {
        let root = std::env::temp_dir().join(format!("vessa-inside-{}", std::process::id()));
        let clone = root.join("clone");
        std::fs::create_dir_all(clone.join("src")).unwrap();
        std::fs::create_dir_all(root.join("clone-other")).unwrap();
        let roots = vec![canonical(&clone).unwrap()];
        let at = |p: &Path| p.to_str().unwrap().to_owned();
        assert!(inside(&at(&clone), &roots));
        assert!(inside(&at(&clone.join("src")), &roots));
        // A folder since deleted is placed by the part that exists.
        assert!(inside(&at(&clone.join("gone").join("deeper")), &roots));
        // A name that starts with the clone's is another folder.
        assert!(!inside(&at(&root.join("clone-other")), &roots));
        // A missing folder that climbs out cannot be placed.
        assert!(!inside(
            &at(&clone.join("gone").join("..").join("..").join("clone-other")),
            &roots
        ));
        assert!(!inside("", &roots));
        assert!(!inside("src", &roots));
        // A Windows folder, on Windows a path like any other; elsewhere it
        // is relative, so it is nowhere.
        if cfg!(windows) {
            let windows = at(&clone.join("src")).replace('/', "\\");
            assert!(inside(&windows, &roots));
        } else {
            assert!(!inside(r"C:\Users\ada\clone\src", &roots));
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A record as JSON, with the person's name as given.
    fn record_json(name: &str) -> String {
        serde_json::json!({
            "schema": RECORD,
            "person": {"name": name, "email": "ada@example.org"},
            "shared_at": "2026-12-26 00:00 UTC",
            "source_warnings": 0,
            "sessions": [],
        })
        .to_string()
    }

    /// A `cat-file --batch` stream of the given record bodies.
    fn cat_file_stream(bodies: &[String]) -> Vec<u8> {
        let mut stream = Vec::new();
        for body in bodies {
            stream
                .extend_from_slice(format!("{} blob {}\n", "a".repeat(40), body.len()).as_bytes());
            stream.extend_from_slice(body.as_bytes());
            stream.push(b'\n');
        }
        stream
    }

    /// Follow-up #78 (wave-1 LOW-4): a record file over the read bound is a
    /// said gap, not an unbounded parse. The cap check removed, the stream
    /// below fails with a different error, so this test goes red.
    #[test]
    fn a_record_over_the_read_bound_is_a_said_gap() {
        let stream = format!("{} blob {}\n", "a".repeat(40), RECORD_READ_CAP + 1);
        let error = read_record(&mut std::io::Cursor::new(stream.into_bytes())).unwrap_err();
        assert!(error.contains("read bound"), "{error}");
    }

    /// Follow-up #78: a string field over the bound is a said gap; records
    /// within every bound parse whole, two in one stream included.
    #[test]
    fn record_fields_are_bounded_and_normal_records_parse() {
        let over = record_json(&"x".repeat(RECORD_FIELD_CAP + 1));
        let stream = cat_file_stream(&[over]);
        let error = read_record(&mut std::io::Cursor::new(stream)).unwrap_err();
        assert!(error.contains("character read bound"), "{error}");
        let stream = cat_file_stream(&[record_json("ada"), record_json("grace")]);
        let mut cursor = std::io::Cursor::new(stream);
        let first = read_record(&mut cursor).unwrap();
        let second = read_record(&mut cursor).unwrap();
        assert_eq!(first.person.name, "ada");
        assert_eq!(second.person.name, "grace");
    }

    /// Follow-up #78: a header line over its bound is a said gap.
    #[test]
    fn a_header_over_the_bound_is_a_said_gap() {
        let stream = vec![b'x'; RECORD_HEADER_CAP + 2];
        let error = read_record(&mut std::io::Cursor::new(stream)).unwrap_err();
        assert!(error.contains("header"), "{error}");
        assert!(error.contains("bound"), "{error}");
    }

    /// Follow-up #77 (wave-1 LOW-1): git's stderr reaches an error message
    /// scrubbed at the site — a secret-shaped token and a control character
    /// never appear raw. The site's scrub removed, this test goes red.
    #[cfg(unix)]
    #[test]
    fn a_git_failure_message_scrubbs_what_git_printed() {
        let status = std::process::Command::new("false").status().unwrap();
        let secret = format!("ghp_{}", "A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6Q7r8S9t0");
        let out = Output {
            status,
            stdout: Vec::new(),
            stderr: format!(
                "fatal: unable to access 'https://x:{secret}@example.com/r': \u{1b}[31m"
            )
            .into_bytes(),
        };
        let error = failed(&["push", "origin"], &out).to_string();
        assert!(!error.contains(&secret), "raw secret in: {error}");
        assert!(
            !error.contains('\u{1b}'),
            "raw control character in: {error:?}"
        );
        assert!(error.contains("git push origin"), "{error}");
    }

    /// Review round 1 (blocking): the write side obeys the read bounds, so a
    /// record share would publish over a bound is refused. The helper's
    /// checks removed, this test goes red.
    #[test]
    fn a_record_over_a_bound_is_refused_on_the_write_side() {
        let record = serde_json::from_str::<Record>(&record_json("ada")).unwrap();
        let ok = record_json("ada").into_bytes();
        assert!(record_within_bounds(&record, &ok).is_ok());
        let big = vec![b'x'; RECORD_READ_CAP + 1];
        let error = record_within_bounds(&record, &big).unwrap_err();
        assert!(error.contains("read bound"), "{error}");
        let over_field =
            serde_json::from_str::<Record>(&record_json(&"x".repeat(RECORD_FIELD_CAP + 1)))
                .unwrap();
        let error = record_within_bounds(&over_field, &ok).unwrap_err();
        assert!(error.contains("character read bound"), "{error}");
    }

    /// Review round 1 (look): an over-cap header is drained to its newline,
    /// so the record after it still parses — the stream stays aligned. The
    /// drain removed, the second read misaligns and this test goes red.
    #[test]
    fn an_over_cap_header_keeps_the_stream_aligned() {
        let mut stream = vec![b'x'; RECORD_HEADER_CAP + 2];
        stream.push(b'\n');
        stream.extend_from_slice(&cat_file_stream(&[record_json("ada")]));
        let mut cursor = std::io::Cursor::new(stream);
        let error = read_record(&mut cursor).unwrap_err();
        assert!(error.contains("header"), "{error}");
        let record = read_record(&mut cursor).unwrap();
        assert_eq!(record.person.name, "ada");
    }

    /// Review round 2 (look): an over-cap header that names a size has its
    /// body drained too, so the record after it still parses. The body
    /// drain removed, the second read misaligns and this test goes red.
    #[test]
    fn an_over_cap_sized_header_drains_its_body_too() {
        let body = record_json("ada");
        let mut stream = Vec::new();
        stream.extend_from_slice(
            format!("{} blob {}\n", "a".repeat(RECORD_HEADER_CAP), body.len()).as_bytes(),
        );
        stream.extend_from_slice(body.as_bytes());
        stream.push(b'\n');
        stream.extend_from_slice(&cat_file_stream(&[record_json("grace")]));
        let mut cursor = std::io::Cursor::new(stream);
        let error = read_record(&mut cursor).unwrap_err();
        assert!(error.contains("header"), "{error}");
        assert!(!error.starts_with(UNRESYNCABLE), "{error}");
        let record = read_record(&mut cursor).unwrap();
        assert_eq!(record.person.name, "grace");
    }

    /// Review round 2 (look): once a header leaves the stream
    /// unresynchronisable, no further record is read — a misaligned read
    /// could attribute one commit's bytes to another. The stop removed, the
    /// records after it parse and this test goes red.
    #[test]
    fn an_unresynchronisable_stream_reads_no_further() {
        let mut stream = vec![b'x'; RECORD_HEADER_CAP + 2];
        stream.push(b'\n');
        stream.extend_from_slice(&cat_file_stream(&[
            record_json("ada"),
            record_json("grace"),
        ]));
        let mut cursor = std::io::Cursor::new(stream);
        let read = read_all(&mut cursor, 3);
        assert_eq!(read.len(), 3);
        assert!(read[0].as_ref().unwrap_err().starts_with(UNRESYNCABLE));
        assert_eq!(read[1].as_ref().unwrap_err().as_str(), UNRESYNCABLE);
        assert_eq!(read[2].as_ref().unwrap_err().as_str(), UNRESYNCABLE);
    }

    /// Review round 3 (look): an over-cap header whose line runs past the
    /// drain bound fails the drain inside the header, which is just as
    /// unresynchronisable — no further record is read. The marker removed,
    /// the next read misaligns into the following record and this test goes
    /// red.
    #[test]
    fn a_header_past_the_drain_bound_reads_no_further() {
        let mut stream = vec![b'x'; RECORD_HEADER_CAP + 2 + RECORD_READ_CAP + 1];
        stream.extend_from_slice(&cat_file_stream(&[record_json("ada")]));
        let mut cursor = std::io::Cursor::new(stream);
        let read = read_all(&mut cursor, 2);
        assert!(read[0].as_ref().unwrap_err().starts_with(UNRESYNCABLE));
        assert_eq!(read[1].as_ref().unwrap_err().as_str(), UNRESYNCABLE);
    }

    /// Review round 2 (blocking): git's stderr is drained to EOF, not
    /// closed at the cap — a writer that out-writes the cap finishes
    /// without EPIPE. The drain past the cap removed, the writer takes
    /// EPIPE and this test goes red.
    #[cfg(unix)]
    #[test]
    fn a_verbose_stderr_is_drained_to_eof_past_the_cap() {
        use std::os::unix::net::UnixStream;
        let (reader, mut writer) = UnixStream::pair().unwrap();
        let total = STDERR_CAP * 16;
        let write = std::thread::spawn(move || {
            let chunk = [b'x'; 4096];
            let mut written = 0usize;
            while written < total {
                writer.write_all(&chunk).unwrap();
                written += chunk.len();
            }
            written
        });
        let mut reader = reader;
        let head = drain_keeping_head(&mut reader, STDERR_CAP).unwrap();
        drop(reader);
        assert_eq!(head.len(), STDERR_CAP + 1);
        assert_eq!(write.join().unwrap(), total);
    }

    /// Review round 1 (look): an over-long schema is a said field-bound gap,
    /// never a near-cap string quoted into a warning. The schema removed
    /// from the bounded field list, this test goes red.
    #[test]
    fn an_over_long_schema_is_a_said_gap_not_a_quoted_string() {
        let mut record = record_json("ada");
        record = record.replace(RECORD, &"s".repeat(RECORD_FIELD_CAP + 1));
        let stream = cat_file_stream(&[record]);
        let error = read_record(&mut std::io::Cursor::new(stream)).unwrap_err();
        assert!(error.contains("character read bound"), "{error}");
        assert!(
            !error.contains(&"s".repeat(100)),
            "raw schema quoted: {error}"
        );
    }
}
