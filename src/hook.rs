//! Pointers from commits to the agent sessions that made them.
//!
//! `vessa hook install` writes a `prepare-commit-msg` hook that calls
//! `vessa hook prepare-commit-msg`, and a `post-commit` hook that calls
//! `vessa hook post-commit`. The first appends one `Agent-Session` trailer
//! for each agent session of this clone (placed by the rule `share` uses)
//! that was active after the commit's parent: the agent, the agent's own
//! session id, how many messages people typed in it since, and when it was
//! active. Only pointers go into a commit, never words, paths or names: the
//! words stay on this machine, where `vessa messages --commit` lists them.
//!
//! A commit made inside a toimija session (`TOIMIJA_SESSION`) is that
//! operation's work, not the active window's: when the operation's marker
//! names an agent vessa does not trace, no pointer is added for the active
//! sessions rather than a false one, and when the marker cannot be resolved
//! the window is not guessed at. An operation whose agent vessa does trace
//! keeps the window rule, and an environment that names no valid operation
//! changes nothing. The second emits one `session.traced` occurrence per trailer the commit
//! carries, once the commit exists.
//!
//! The hooks never stop or hold up a commit: on any error, or past
//! [`BUDGET`], they add nothing, say why in one line on stderr, and exit 0.

use crate::import::{self, Span};
use crate::model;
use crate::render::many;
use crate::team::{self, Here};
use anyhow::{bail, Context, Result};
use chrono::{DateTime, FixedOffset};
use std::collections::{BTreeSet, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The trailer's key.
pub const KEY: &str = "Agent-Session";

/// How far back a repository's first commit looks for sessions, having no
/// parent to start from: a day.
const RECENT: i64 = 24 * 3600;

/// How long each hook may wait for its reads before it gives up.
const BUDGET: Duration = Duration::from_secs(3);

/// The line by which a later install recognises the hooks it wrote.
const MARKER: &str =
    "# Installed by `vessa hook install`: Agent-Session pointers; it never stops a commit.";

/// The `prepare-commit-msg` hook `install` writes: the work is vessa's;
/// whatever happens, the commit goes on. `vessa` is the installing binary's
/// own absolute path, embedded so the hook never resolves it through PATH at
/// commit time.
fn prepare_script(vessa: &str) -> String {
    format!("#!/bin/sh\n{MARKER}\n{vessa} hook prepare-commit-msg \"$@\" || true\n")
}

/// The `post-commit` hook `install` writes: emits the trace once the commit
/// is made; whatever happens, the commit has already gone through. `vessa`
/// is the installing binary's own absolute path, embedded so the hook never
/// resolves it through PATH at commit time.
fn post_script(vessa: &str) -> String {
    format!("#!/bin/sh\n{MARKER}\n{vessa} hook post-commit || true\n")
}

/// The path as one shell word for `#!/bin/sh`, single-quoted.
fn shell_word(path: &Path) -> String {
    let text = path.to_string_lossy();
    if text.contains('\'') {
        format!("'{}'", text.replace('\'', "'\\''"))
    } else {
        format!("'{text}'")
    }
}

/// `vessa hook install`: the two hooks in the clone's common git folder, so
/// every worktree of the clone has them. Another hook already there is left
/// alone.
pub fn install() -> Result<i32> {
    let out = team::run(&[
        "rev-parse",
        "--path-format=absolute",
        "--git-common-dir",
        "--git-path",
        "hooks",
    ])
    .context("not inside a git repository")?;
    let mut lines = out.lines();
    let (Some(common), Some(active)) = (lines.next(), lines.next()) else {
        bail!("git did not say where this clone keeps its hooks");
    };
    let folder = Path::new(common).join("hooks");
    if Path::new(active) != folder {
        crate::diagnostic(3, &crate::scrub::Redactions::default().text(&format!("vessa hook install: refusing: core.hooksPath sends git to {active}, so hooks in {} would never run; unset it, or call `vessa hook prepare-commit-msg \"$@\"` and `vessa hook post-commit` from the corresponding hooks there",
            folder.display())), None);
        return Ok(3);
    }
    // The hook embeds this binary's own path, so it never resolves `vessa`
    // through PATH at commit time (where a stale binary would answer, and the
    // `|| true` would swallow even its "unrecognized subcommand").
    let vessa =
        shell_word(&std::env::current_exe().context("cannot find the running vessa binary")?);
    // Each hook: its destination, the script to write now, and the legacy
    // script (the bare-`vessa` form) a safe upgrade rewrites.
    let hooks = [
        (
            folder.join("prepare-commit-msg"),
            prepare_script(&vessa),
            prepare_script("vessa"),
        ),
        (
            folder.join("post-commit"),
            post_script(&vessa),
            post_script("vessa"),
        ),
    ];
    // Check both destinations before enabling either hook. A hook holding the
    // legacy script is ours too and is upgraded; anything else that exists is
    // left alone.
    let mut missing = Vec::new();
    let mut upgrade = Vec::new();
    for (path, wanted, legacy) in &hooks {
        match std::fs::read(path) {
            Ok(existing) if existing == wanted.as_bytes() => {}
            Ok(existing) if existing == legacy.as_bytes() => upgrade.push((path, wanted)),
            Ok(existing) => {
                let why = if String::from_utf8_lossy(&existing).contains(MARKER) {
                    "is a vessa hook someone has edited"
                } else {
                    "exists, and vessa did not write it"
                };
                crate::diagnostic(
                    3,
                    &crate::scrub::Redactions::default().text(&format!(
                        "vessa hook install: refusing: {} {why}; neither hook changed",
                        path.display()
                    )),
                    None,
                );
                return Ok(3);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                missing.push((path, wanted));
            }
            Err(error) => bail!("cannot read {}: {error}", path.display()),
        }
    }

    std::fs::create_dir_all(&folder)
        .with_context(|| format!("cannot create {}", folder.display()))?;
    let mut created: Vec<PathBuf> = Vec::new();
    for (path, script) in missing {
        // A hook may have appeared since the check. Only undo our own creates,
        // including a partial write or a failure to make the file executable.
        let written = std::fs::File::create_new(path).and_then(|mut file| {
            created.push(path.clone());
            file.write_all(script.as_bytes())?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                file.set_permissions(std::fs::Permissions::from_mode(0o755))?;
            }
            Ok(())
        });
        if let Err(error) = written {
            for new in created.iter().rev() {
                if let Err(undo) = std::fs::remove_file(new) {
                    eprintln!(
                        "vessa hook install: cannot remove {}: {undo}",
                        new.display()
                    );
                }
            }
            bail!("cannot write {}: {error}", path.display());
        }
    }
    // Rewrite a legacy hook in place (atomically), and undo our own creates if
    // that fails, so the clone is never left half-upgraded.
    let mut upgraded: Vec<PathBuf> = Vec::new();
    for (path, script) in upgrade {
        if let Err(error) = replace(path, script) {
            for new in created.iter().rev() {
                if let Err(undo) = std::fs::remove_file(new) {
                    eprintln!(
                        "vessa hook install: cannot remove {}: {undo}",
                        new.display()
                    );
                }
            }
            bail!("cannot update {}: {error}", path.display());
        }
        upgraded.push(path.clone());
    }
    for (path, _, _) in &hooks {
        let status = if created.contains(path) {
            "installed"
        } else if upgraded.contains(path) {
            "updated"
        } else {
            "unchanged"
        };
        println!("{status}: {}", path.display());
    }
    Ok(0)
}

/// `vessa hook prepare-commit-msg FILE [SOURCE [SHA]]`, as git calls it:
/// adds a trailer for each agent session of this clone active since the
/// commit's parent, reading the sessions under `paths`. Always 0.
pub fn prepare_commit_msg(file: &Path, source: Option<&str>, paths: Vec<PathBuf>) -> i32 {
    // A message the person has yet to write gets none: git aborts a commit
    // left empty, or left as its template, only while it is, and a pointer
    // would make it neither.
    if !matches!(source, Some("message" | "commit" | "merge" | "squash")) {
        eprintln!(
            "vessa: no Agent-Session pointers: the message is yet to be written, and a pointer in it would keep git from aborting a commit left unwritten; commit with -m or -F to have them"
        );
        return 0;
    }
    let started = Instant::now();
    let (sent, received) = std::sync::mpsc::channel();
    let path = file.to_path_buf();
    // Read apart, so a slow read can be left behind: the commit goes on.
    std::thread::spawn(move || {
        let _ = sent.send(pointers(&path, &paths));
    });
    let found = match received.recv_timeout(BUDGET) {
        Ok(Ok(found)) => found,
        Ok(Err(error)) => {
            eprintln!(
                "vessa: no Agent-Session pointers added: {}",
                shown(&format!("{error:#}"))
            );
            return 0;
        }
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            eprintln!(
                "vessa: no Agent-Session pointers added: reading this clone's agent sessions took over {} s",
                BUDGET.as_secs()
            );
            return 0;
        }
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            eprintln!("vessa: no Agent-Session pointers added: vessa failed while reading");
            return 0;
        }
    };
    for note in &found.notes {
        eprintln!("vessa: {}", shown(note));
    }
    let Some(message) = found.message else {
        return 0;
    };
    // Written here, by vessa alone: no command git is configured with runs. A
    // failed write adds no pointers and no trace — the occurrence is emitted
    // by `post-commit`, once the commit exists, so a trace is never recorded
    // for a commit that did not happen.
    if let Err(error) = replace(file, &message) {
        eprintln!(
            "vessa: no Agent-Session pointers added: cannot write {}: {error}",
            shown(&file.display().to_string())
        );
        return 0;
    }
    eprintln!(
        "vessa: this commit points to {} ({KEY} trailers, {} ms)",
        many(found.added, "agent session"),
        started.elapsed().as_millis()
    );
    0
}

/// `vessa hook post-commit`, as git calls it after the commit is made: emits
/// one `session.traced` occurrence per `Agent-Session` trailer the new commit
/// carries, keyed by the commit's own id. Best-effort: a failed read or write
/// only says so, and the commit has already happened.
pub fn post_commit() -> Result<i32> {
    let deadline = Instant::now() + BUDGET;
    let git = |args: &[&str]| -> Result<String> {
        let mut command = std::process::Command::new("git");
        command.args(args).env("LC_ALL", "C");
        let left = deadline.saturating_duration_since(Instant::now());
        let out = crate::digest::output_within(command, left).map_err(anyhow::Error::msg)?;
        if !out.status.success() {
            bail!(
                "git {}: {}",
                args[0],
                shown(String::from_utf8_lossy(&out.stderr).trim())
            );
        }
        Ok(String::from_utf8(out.stdout)?)
    };
    // Read the ID and the raw message from the same commit, in one Git
    // invocation, and parse the trailers from the message itself. Git's
    // %(trailers) formatter flattens an empty value's continuation into
    // the value even without `unfold`, and matching its reported values
    // back against message lines let one trailer's opening line validate
    // another's flattened value (third, fourth and fifth independent
    // reviews, blocking). One representation, read positionally, has no
    // such seam; a multi-line or malformed value is skipped and said.
    let message = git(&["show", "-s", "--format=%H%n%B", "HEAD", "--"])?;
    let (head, written) = message
        .split_once('\n')
        .context("git named no commit and message")?;
    let values = agent_session_trailers(written);
    let mut sessions = values
        .iter()
        .filter_map(|(value, whole)| {
            let session = if *whole { session_of(value) } else { None };
            if session.is_none() {
                eprintln!("vessa: skipping invalid or malformed {KEY} trailer");
            }
            session
        })
        .peekable();
    if sessions.peek().is_none() {
        return Ok(0);
    }
    let git_dir = git(&["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
    let common = PathBuf::from(git_dir.trim_end_matches(['\n', '\r']));
    // The launch handshake (toimija's session, work and repo) links the trace
    // to the unique check for that work automatically; `VESSA_CHECK_RUN` pins
    // the run when a person wants one in particular. An explicit pin is
    // honoured even without a handshake: a failure to link is then said, not
    // silent.
    let requested = std::env::var_os("VESSA_CHECK_RUN").is_some();
    let handshake = crate::occurrence::handshake().is_some();
    let link = if handshake {
        let root = git(&["rev-parse", "--show-toplevel"]).ok();
        root.as_ref().and_then(|path| {
            crate::occurrence::Link::selected(
                &common,
                Path::new(path.trim_end_matches(['\n', '\r'])),
            )
        })
    } else {
        None
    };
    let expected = handshake || requested;
    if expected && link.is_none() {
        eprintln!(
            "vessa: {}; leaving trace unlinked",
            if !handshake {
                "VESSA_CHECK_RUN is set, but there is no launch handshake"
            } else if requested {
                "no check for this work's pinned run"
            } else {
                "no unique check for this work"
            }
        );
    }
    let work = crate::occurrence::work_id();
    for (agent, session) in sessions {
        if Instant::now() >= deadline {
            eprintln!("vessa: post-commit timed out; some occurrences were not written");
            break;
        }
        let occurrence = crate::occurrence::session_traced(&agent, &session, head);
        if let Err(error) = occurrence.and_then(|mut event| {
            if let Some(link) = &link {
                link.attach(&mut event);
            } else if expected {
                event.data["link_missing"] = true.into();
            }
            // Shared work is context for this commit, never a check selection.
            if let Some(id) = &work {
                event.correlation_keys.push(id.clone());
            }
            crate::occurrence::store::save(&common, &event)
        }) {
            eprintln!(
                "vessa: occurrence write failed: {}",
                shown(&format!("{error:#}"))
            );
        }
    }
    // CL-02-V V-4 (vessa#88), stage A shadow: under the default-off gate
    // (X-2), each valid trailer's pointer envelope is emitted beside the
    // occurrence — resolved to its session-fact head, or said unresolved
    // with its structured gap, never guessed. Without the gate nothing here
    // runs and the hook's artifacts are byte-identical (V-8). The emission
    // reads apart under the same budget, so a slow store is left behind
    // rather than holding up a commit that has already happened, and any
    // failure is said on stderr, never a non-zero exit (V-9).
    if crate::envelope::shadow_gate() {
        emit_pointers(&common, head, &values, deadline);
    }
    Ok(0)
}

/// One message from the emission worker to the hook, sent as it happens so
/// a timeout can say exactly what was answered (review round 1, vessa#88:
/// a single end-of-run message let a timeout falsely report that no
/// pointers were written and discard earlier diagnostics).
#[derive(Debug, PartialEq)]
enum PointerProgress {
    /// How many valid trailers the worker will answer.
    Started(usize),
    /// One trailer's failure, said as it happens.
    Note(String),
    /// One trailer answered: written, or already recorded.
    Answered,
    /// Every trailer was answered.
    Done,
}

/// The gated pointer emission of `post-commit` (V-4, vessa#88): one pointer
/// envelope per valid trailer, read apart under the hook's remaining budget
/// so a slow store is left behind rather than holding up a commit that has
/// already happened — exactly as `prepare-commit-msg` reads apart. Every
/// failure is said on stderr as it happens; the hook exits 0 on every path
/// (V-9).
fn emit_pointers(common: &Path, head: &str, values: &[(String, bool)], deadline: Instant) {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        // Nothing was attempted yet, so this is true.
        eprintln!("vessa: post-commit timed out; no pointers written");
        return;
    }
    let (sent, received) = std::sync::mpsc::channel();
    let common = common.to_path_buf();
    let head = head.to_owned();
    let values = values.to_vec();
    std::thread::spawn(move || {
        pointer_run(&common, &head, &values, &sent);
    });
    collect_pointer_progress(&received, deadline, &mut |message| {
        eprintln!("vessa: {}", shown(message));
    });
}

/// The production worker entry: Started first, before any slow read, so a
/// timeout always knows how many trailers there are (review round 2,
/// vessa#88); then the worker's own reads — the commit's time
/// (`observed_at`, never the hook's clock) and the recording clock, a
/// failure of either failing every trailer, each said — then the
/// per-trailer loop.
fn pointer_run(
    common: &Path,
    head: &str,
    values: &[(String, bool)],
    sent: &std::sync::mpsc::Sender<PointerProgress>,
) {
    let _ = sent.send(PointerProgress::Started(count_valid_trailers(values)));
    let observed_at = match commit_time(common, head) {
        Ok(at) => at,
        Err(why) => {
            note_all(
                values,
                sent,
                &format!("the commit's time cannot be read: {why}"),
            );
            let _ = sent.send(PointerProgress::Done);
            return;
        }
    };
    let Some(recorded_at) = crate::envelope::now_rfc3339() else {
        note_all(values, sent, "the clock is unavailable");
        let _ = sent.send(PointerProgress::Done);
        return;
    };
    pointer_worker_body(common, head, values, &observed_at, &recorded_at, sent);
}

/// How many of the trailers are valid identities the worker will answer.
fn count_valid_trailers(values: &[(String, bool)]) -> usize {
    values
        .iter()
        .filter(|(value, whole)| *whole && session_of(value).is_some())
        .count()
}

/// Fan one batch failure out to every valid trailer, so each is said.
fn note_all(values: &[(String, bool)], sent: &std::sync::mpsc::Sender<PointerProgress>, why: &str) {
    for_each_valid_trailer(values, |_, agent, session_id| {
        let _ = sent.send(PointerProgress::Note(format!(
            "no pointer written for {agent} {session_id}: {why}"
        )));
    });
}

/// The per-trailer loop: one Answered or Note per valid trailer, then Done.
fn pointer_worker_body(
    common: &Path,
    head: &str,
    values: &[(String, bool)],
    observed_at: &str,
    recorded_at: &str,
    sent: &std::sync::mpsc::Sender<PointerProgress>,
) {
    for_each_valid_trailer(values, |value, agent, session_id| {
        match emit_pointer(
            common,
            head,
            value,
            agent,
            session_id,
            observed_at,
            recorded_at,
        ) {
            Ok(()) => {
                let _ = sent.send(PointerProgress::Answered);
            }
            // The error is the whole note: each failure words its own
            // honesty (review round 3, vessa#88 — an index failure must not
            // read as "no pointer written" over a pointer that was written).
            Err(note) => {
                let _ = sent.send(PointerProgress::Note(note));
            }
        }
    });
    let _ = sent.send(PointerProgress::Done);
}

/// Each valid trailer with its parsed identity: a multi-line value is never
/// an identity, and an invalid one was already said by the occurrence pass,
/// so neither is re-said here.
fn for_each_valid_trailer(values: &[(String, bool)], mut f: impl FnMut(&str, &str, &str)) {
    for (value, whole) in values {
        if !whole {
            continue;
        }
        let Some((agent, session_id)) = session_of(value) else {
            continue;
        };
        f(value, &agent, &session_id);
    }
}

/// The hook's side of the emission: say each note as it arrives, and on a
/// timeout or a dead worker say exactly how many trailers answered — never
/// a false claim over pointers already written, never discarded
/// diagnostics. Everything already queued is consumed before the clock is
/// judged (review round 2, vessa#88: a deadline check that returns first
/// discards queued diagnostics and undercounts answered trailers).
fn collect_pointer_progress(
    received: &std::sync::mpsc::Receiver<PointerProgress>,
    deadline: Instant,
    say: &mut dyn FnMut(&str),
) {
    fn rest(answered: usize, total: usize) -> &'static str {
        if answered < total {
            ", the rest not answered"
        } else {
            ""
        }
    }
    struct Tally {
        total: usize,
        answered: usize,
        started: bool,
    }
    impl Tally {
        /// Account one message; false when Done arrived.
        fn account(&mut self, message: PointerProgress, say: &mut dyn FnMut(&str)) -> bool {
            match message {
                PointerProgress::Started(n) => {
                    self.total = n;
                    self.started = true;
                }
                PointerProgress::Note(note) => {
                    self.answered += 1;
                    say(&note);
                }
                PointerProgress::Answered => self.answered += 1,
                PointerProgress::Done => return false,
            }
            true
        }
        fn timeout(&self) -> String {
            if !self.started {
                // No Started yet: a zero of zero would mislead (review
                // round 3, vessa#88).
                return "post-commit timed out before the worker started; no trailer was answered"
                    .to_owned();
            }
            format!(
                "post-commit timed out; {} of {} trailers answered{}",
                self.answered,
                self.total,
                rest(self.answered, self.total)
            )
        }
        fn disconnected(&self) -> String {
            if !self.started {
                return "vessa failed while reading before the worker started; no trailer was answered"
                    .to_owned();
            }
            format!(
                "{} of {} trailers answered before vessa failed while reading{}",
                self.answered,
                self.total,
                rest(self.answered, self.total)
            )
        }
    }
    let mut tally = Tally {
        total: 0,
        answered: 0,
        started: false,
    };
    loop {
        // Consume everything already queued before judging the clock.
        loop {
            match received.try_recv() {
                Ok(message) => {
                    if !tally.account(message, say) {
                        return;
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    say(&tally.disconnected());
                    return;
                }
            }
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            say(&tally.timeout());
            return;
        }
        match received.recv_timeout(remaining) {
            Ok(message) => {
                if !tally.account(message, say) {
                    return;
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                // One last drain: a message may have arrived as the wait ended.
                while let Ok(message) = received.try_recv() {
                    if !tally.account(message, say) {
                        return;
                    }
                }
                say(&tally.timeout());
                return;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                // Drain whatever was queued before the worker died.
                while let Ok(message) = received.try_recv() {
                    if !tally.account(message, say) {
                        return;
                    }
                }
                say(&tally.disconnected());
                return;
            }
        }
    }
}

/// The commit's own committer time as RFC 3339 UTC: when the commit and its
/// trailers came to exist. One bounded git call in the clone's common folder.
fn commit_time(common: &Path, head: &str) -> Result<String, String> {
    let said = crate::facts::git_common(
        common,
        &["show", "-s", "--format=%ct", "--end-of-options", head],
        None,
    )?;
    let seconds: i64 = said
        .parse()
        .map_err(|_| format!("git gave {said:?} for a commit time"))?;
    let at = chrono::DateTime::from_timestamp(seconds, 0)
        .ok_or_else(|| "a commit time out of range".to_owned())?;
    Ok(at.format("%Y-%m-%dT%H:%M:%SZ").to_string())
}

/// One trailer's pointer: resolved to its session-fact head, written
/// content-addressed at the ratified path and indexed under its
/// single-segment ref (V-3/V-4).
/// One trailer's pointer: resolved to its session-fact head, written
/// content-addressed at the ratified path and indexed under its
/// single-segment ref (V-3/V-4). The error is the whole note said for the
/// trailer, worded to what actually happened: failures before the write say
/// no pointer was written; an index failure says the pointer is written but
/// unindexed (review round 3, vessa#88).
fn emit_pointer(
    common: &Path,
    head: &str,
    value: &str,
    agent: &str,
    session_id: &str,
    observed_at: &str,
    recorded_at: &str,
) -> Result<(), String> {
    let no_pointer = |why: String| format!("no pointer written for {agent} {session_id}: {why}");
    let prepared = (|| -> Result<Option<(String, Vec<u8>)>, String> {
        let trailer_sha256 = crate::envelope::content_digest(value.as_bytes());
        // The resolution is explicit (V-4): the head fact through the
        // session's index ref. A lookup failure is an error, never absence
        // — no `unresolved` pointer is minted from a store that could not
        // be read.
        let head_fact = crate::facts::read_head_fact(common, agent, session_id)?;
        let (resolution, fact_id, gaps) = match head_fact {
            Some((id, _)) => (crate::pointer::Resolution::Resolved, Some(id), Vec::new()),
            None => {
                let gap = crate::envelope::Gap::new(
                    crate::envelope::gap_code::UNRESOLVED_POINTER,
                    "commit",
                    Some(head),
                )
                .ok_or_else(|| "the unresolved_pointer gap refuses the commit id".to_owned())?;
                (crate::pointer::Resolution::Unresolved, None, vec![gap])
            }
        };
        let input = crate::pointer::PointerInput {
            commit: head,
            trailer_sha256: &trailer_sha256,
            fact_id: fact_id.as_deref(),
            agent,
            session_id,
            resolution,
            gaps,
            observed_at,
            recorded_at,
        };
        let (pointer, bytes) = crate::pointer::pointer_envelope(&input)?;
        let id = pointer["id"]
            .as_str()
            .ok_or_else(|| "the pointer carries no id".to_owned())?
            .to_owned();
        // An unchanged pointer keeps its head's id: recorded_at is adapter
        // metadata, set aside by same_pointer (ARC-003), as same_fact sets
        // it aside for facts.
        if let Some((_, head_value)) =
            crate::pointer::read_head_pointer(common, head, agent, session_id)?
        {
            if crate::pointer::same_pointer(&head_value, &pointer) {
                return Ok(None);
            }
        }
        crate::pointer::write_pointer(common, &id, &bytes)?;
        Ok(Some((id, bytes)))
    })();
    let Some((_, bytes)) = prepared.map_err(no_pointer)? else {
        return Ok(());
    };
    crate::pointer::index_pointer(common, head, agent, session_id, &bytes).map_err(|why| {
        format!(
            "the pointer for {agent} {session_id} is written but its index ref could not be updated: {why}"
        )
    })?;
    Ok(())
}

/// `file` holds `text` in place of what it held, or, should anything fail,
/// still what it held: written beside it, then renamed over it.
fn replace(file: &Path, text: &str) -> std::io::Result<()> {
    let mut beside = file.as_os_str().to_owned();
    beside.push(format!(".vessa-{}", std::process::id()));
    let beside = PathBuf::from(beside);
    let written = std::fs::metadata(file).and_then(|old| {
        std::fs::write(&beside, text)?;
        std::fs::set_permissions(&beside, old.permissions())?;
        std::fs::rename(&beside, file)
    });
    if written.is_err() {
        let _ = std::fs::remove_file(&beside);
    }
    written
}

/// What the hook says on stderr of what it read, as every command says it:
/// scrubbed of secret-looking tokens, and safe for a terminal.
fn shown(text: &str) -> String {
    crate::scrub::for_terminal(text)
}

/// A session the hook points to: the one a trailer names.
struct Pointed<'a> {
    agent: String,
    id: String,
    /// It and its subagents, those active since the parent.
    members: Vec<&'a crate::model::Session>,
    span: Option<Span>,
    /// Placed in this clone, by any of them.
    placed: bool,
    /// Every native id in the family passed the raw versioned grammar.
    safe: bool,
    /// Read only through subagents: its own transcript was not found.
    alone: bool,
}

/// What the hook found to add, and what it has to say.
#[derive(Default)]
struct Found {
    /// The message with its pointers, when it gains any.
    message: Option<String>,
    /// How many trailers it gains.
    added: usize,
    notes: Vec<String>,
}

/// `message` with an `Agent-Session` trailer for each of `values` it does
/// not already hold, where git keeps trailers: after the last paragraph,
/// which they join when it is one of trailers already (not the subject), and
/// before the comments that close the message and the diff `git commit -v`
/// shows below its cut line. None when it gains none.
fn with_trailers(message: &str, values: &[String]) -> Option<(String, usize)> {
    let lines: Vec<&str> = message.split_inclusive('\n').collect();
    let cut = lines
        .iter()
        .position(|line| scissors(line))
        .unwrap_or(lines.len());
    let blank = |line: &str| line.trim().is_empty();
    let mut end = cut;
    while end > 0 && (blank(lines[end - 1]) || lines[end - 1].starts_with('#')) {
        end -= 1;
    }
    let body = &lines[..end];
    let start = body
        .iter()
        .rposition(|line| blank(line))
        .map_or(0, |i| i + 1);
    let paragraph = &body[start..];
    // A trailer line is `Key: value`; a line that opens with a space or a
    // tab goes on the one before.
    let trailer = |line: &&str| {
        line.split_once(':').is_some_and(|(key, _)| {
            !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
    };
    let joined = start > 0
        && paragraph.first().is_some_and(trailer)
        && paragraph
            .iter()
            .all(|line| trailer(line) || line.starts_with([' ', '\t']));
    let mut new: Vec<String> = Vec::new();
    for value in values {
        let line = format!("{KEY}: {value}");
        let held = joined && paragraph.iter().any(|old| old.trim_end() == line);
        if !held && !new.contains(&line) {
            new.push(line);
        }
    }
    if new.is_empty() {
        return None;
    }
    let mut out: String = body.concat();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    if !joined && !out.is_empty() {
        out.push('\n');
    }
    for line in &new {
        out.push_str(line);
        out.push('\n');
    }
    out.push_str(&lines[end..].concat());
    Some((out, new.len()))
}

/// Whether `line` is the line `git commit -v` puts above the diff.
fn scissors(line: &str) -> bool {
    line.starts_with('#') && line.trim_start_matches('#').trim() == SCISSORS
}

/// The agent a named toimija operation's marker records as committing.
/// `TOIMIJA_SESSION` holds the operation id (`<unix-secs>-<pid>`, the shape
/// that can never name a path, so it is safe to put in one), and the marker
/// is toimija's record of the session: `.toimija/sessions/<id>/session.json`
/// under the launch repository (`TOIMIJA_REPO_ROOT`) or, for a session
/// launched outside any repository, the state dir (`TOIMIJA_STATE_DIR`).
/// None when no root is named, the marker cannot be read or parsed, it names
/// a different id, or it records no agent.
fn committing_operation(id: &str) -> Option<String> {
    let root = ["TOIMIJA_REPO_ROOT", "TOIMIJA_STATE_DIR"]
        .iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .find(|path| !path.as_os_str().is_empty())?;
    let path = root
        .join(".toimija")
        .join("sessions")
        .join(id)
        .join("session.json");
    let raw = std::fs::read_to_string(path).ok()?;
    let marker: SessionMarker = serde_json::from_str(&raw).ok()?;
    if marker.id != id {
        return None;
    }
    let program = crate::harness::basename(marker.agent.first()?);
    if program.is_empty() {
        return None;
    }
    Some(program.to_owned())
}

/// The parts of toimija's session marker this hook reads. Unknown fields are
/// ignored, so a marker from any toimija version parses.
#[derive(serde::Deserialize)]
struct SessionMarker {
    id: String,
    #[serde(default)]
    agent: Vec<String>,
}

/// Whether vessa traces the program here: its profile — built-in, global or
/// repository-local — declares a trace facet naming a format vessa ships an
/// importer for. The repository root is resolved exactly as the other
/// commands resolve it, so a repository profile in `.toimija/harnesses`
/// that adds tracing for an agent, or overrides a built-in by name to
/// remove it, is honored. Any failure to resolve the root or load the
/// profiles reads as untraced, the direction that adds no false pointer.
fn traced(program: &str) -> bool {
    let root = match crate::repo_root() {
        Ok(root) => root,
        Err(_) => return false,
    };
    crate::harness::Harnesses::load(root.as_deref())
        .is_ok_and(|harnesses| harnesses.traced(program))
}

/// Why the active-session window must not attribute this commit, when it
/// must not. A commit made inside a named toimija operation is that
/// operation's work: when the operation's agent is one vessa does not
/// trace, no traced session made the commit and the window would name
/// sessions that did not (a vibe commit was pointed at a concurrently
/// active claude session); when the operation cannot be resolved, the
/// window would be a guess. An operation whose agent vessa traces keeps the
/// window rule, and an environment that names no valid operation — or none
/// at all — changes nothing.
fn withheld_window_note() -> Option<String> {
    let id = std::env::var("TOIMIJA_SESSION").ok()?;
    if !crate::occurrence::operation_id(&id) {
        return None;
    }
    match committing_operation(&id) {
        Some(agent) if traced(&agent) => None,
        Some(agent) => Some(format!(
            "no Agent-Session pointers added for the active sessions: the commit was made inside toimija session {id} by {agent}, which vessa does not trace; the active sessions did not necessarily make it"
        )),
        None => Some(format!(
            "no Agent-Session pointers added for the active sessions: the environment names toimija session {id} but its marker cannot be resolved; window attribution would be a guess"
        )),
    }
}

/// The pointers a commit's message `file` lacks.
fn pointers(file: &Path, paths: &[PathBuf]) -> Result<Found> {
    let message = std::fs::read(file)
        .with_context(|| format!("cannot read the message {}", file.display()))?;
    let message = String::from_utf8(message).context("the message is not UTF-8")?;
    // `rev-parse` names the git folder even before a first commit, which it
    // says by failing to verify HEAD.
    let out = team::output(
        &["rev-parse", "--absolute-git-dir", "-q", "--verify", "HEAD"],
        None,
        &[],
    )?;
    let said = String::from_utf8_lossy(&out.stdout);
    let mut lines = said.lines();
    let git_dir = PathBuf::from(lines.next().context("not inside a git repository")?);
    let head = lines.next().filter(|_| out.status.success());
    let mut found = Found::default();
    // `git commit -m ""`, or an empty file to -F: git aborts a commit whose
    // message holds no words, and a pointer would keep it from doing so.
    let words = message
        .lines()
        .take_while(|line| !scissors(line))
        .any(|line| !line.trim().is_empty() && !line.starts_with('#'));
    if !words {
        found.notes.push(
            "no Agent-Session pointers: the message holds no words, and a pointer would keep git from aborting the commit".into(),
        );
        return Ok(found);
    }
    // The trailers' values, in the order they are added.
    let mut values: Vec<String> = Vec::new();
    // A rebase, a cherry-pick or `git am` replays commits made before: each
    // keeps the pointers its message carries, and gets none of the
    // sessions active now.
    if ["rebase-merge", "rebase-apply", "CHERRY_PICK_HEAD"]
        .iter()
        .any(|state| git_dir.join(state).exists())
    {
        return Ok(found);
    }
    let mut parents: Vec<String> = head.into_iter().map(str::to_owned).collect();
    // A merge's own work is what came after every commit it joins. git
    // says `merge` only of the message it wrote: one concluded with `-m`
    // is a merge too, as its `MERGE_HEAD` says.
    match std::fs::read_to_string(git_dir.join("MERGE_HEAD")) {
        Ok(merged) => parents.extend(merged.split_whitespace().map(str::to_owned)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => bail!("cannot read MERGE_HEAD: {error}"),
    }
    let since = match newest(&parents)? {
        Some(at) => at,
        None => now()? - chrono::TimeDelta::seconds(RECENT),
    };
    let mut named = named_in(&message);
    // `git merge --squash` lists the commits it squashes in SQUASH_MSG,
    // each under a `commit <sha>` line, and their pointers become the
    // squash's own: whatever git says the message is, as a squash concluded
    // with `-m` is still one.
    let squash = match std::fs::read_to_string(git_dir.join("SQUASH_MSG")) {
        Ok(listed) => Some(listed),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => bail!("cannot read SQUASH_MSG: {error}"),
    };
    if let Some(listed) = &squash {
        let squashed: Vec<&str> = listed
            .lines()
            .filter_map(|line| line.strip_prefix("commit "))
            .filter(|sha| sha.len() >= 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()))
            .collect();
        let mut withheld = 0;
        for (value, whole) in trailers_of(&squashed)? {
            let session = if whole { session_of(&value) } else { None };
            if let Some(session) = session {
                named.insert(session);
                if !values.contains(&value) {
                    values.push(value);
                }
            } else {
                withheld += 1;
            }
        }
        if withheld > 0 {
            found.notes.push(format!(
                "{} of the squashed commits {} an unsafe or malformed {KEY} trailer, left out without changing history",
                many(withheld, "agent session"),
                if withheld == 1 { "has" } else { "have" },
            ));
        }
    }
    // The window must not attribute a commit made inside a named operation
    // whose agent vessa does not trace, or cannot be resolved. The squashed
    // commits' own pointers are history and stay; only the window's are
    // withheld, and reading the window's sources is skipped entirely.
    if let Some(note) = withheld_window_note() {
        if let Some((message, added)) = with_trailers(&message, &values) {
            found.message = Some(message);
            found.added = added;
        }
        found.notes.push(note);
        return Ok(found);
    }
    let mut here = Here::clone()?;
    let sources = import::written_since(paths, since);
    found.notes.extend(sources.warnings.iter().cloned());
    let active = import::active(&sources, since);
    found.notes.extend(active.warnings.iter().cloned());
    // The sessions of this clone active since, each with its subagents:
    // placed by the rule `share` uses. One trailer names one session, so
    // subagents read without their session, each standing alone, are one
    // with it, and placed when any of them is.
    let mut chosen: Vec<Pointed> = Vec::new();
    for family in model::families(&active.sessions) {
        let agent = family.main.agent.clone();
        let safe = std::iter::once(family.main)
            .chain(family.subagents.iter().copied())
            .all(team::writable_id);
        let id = family
            .main
            .subagent_of()
            .unwrap_or(&family.main.id)
            .to_owned();
        let i = match chosen.iter().position(|p| p.agent == agent && p.id == id) {
            Some(i) => i,
            None => {
                chosen.push(Pointed {
                    agent,
                    id,
                    members: Vec::new(),
                    span: None,
                    placed: false,
                    safe,
                    alone: false,
                });
                chosen.len() - 1
            }
        };
        let pointed = &mut chosen[i];
        pointed.safe &= safe;
        // Those of it active since: a session read only to place its
        // subagents was not, and says nothing of this window.
        for s in std::iter::once(family.main).chain(family.subagents.iter().copied()) {
            if let Some(&(first, last)) = active.spans.get(&(s.agent.clone(), s.id.clone())) {
                import::widen(&mut pointed.span, first);
                import::widen(&mut pointed.span, last);
                pointed.members.push(s);
            }
        }
        pointed.alone |= family.main.subagent_of().is_some();
        pointed.placed |= here.placed(&family).is_some();
    }
    chosen.retain(|p| p.span.is_some() && p.placed);
    // Their messages, read from their own transcripts, and from the
    // transcript a Codex fork was forked from, which tells the history it
    // copied from its own turns.
    let mut read_from: Vec<PathBuf> = chosen
        .iter()
        .flat_map(|p| &p.members)
        .flat_map(|s| {
            let fork = (s.agent == "codex" && !s.subagent)
                .then(|| s.parent.clone())
                .flatten();
            std::iter::once(s.id.clone())
                .chain(fork)
                .filter_map(|id| active.read_from.get(&(s.agent.clone(), id)))
        })
        .flatten()
        .cloned()
        .collect();
    read_from.sort();
    read_from.dedup();
    let mut said: HashMap<(String, String), (usize, Option<Span>)> = HashMap::new();
    let listing = if read_from.is_empty() {
        import::Listing::default()
    } else {
        import::messages(
            &read_from,
            &import::Selection {
                since: Some(since),
                ..Default::default()
            },
            false,
            &mut |m| {
                let seen = said
                    .entry((m.agent.clone(), m.session.clone()))
                    .or_default();
                seen.0 += 1;
                if let Some(at) =
                    m.at.as_deref()
                        .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
                {
                    import::widen(&mut seen.1, at);
                }
                Ok(())
            },
        )?
    };
    for warning in &listing.warnings {
        if !found.notes.contains(warning) {
            found.notes.push(warning.clone());
        }
    }
    let read: HashMap<(&str, &str), bool> = listing
        .sessions
        .iter()
        .map(|c| ((c.agent.as_str(), c.id.as_str()), c.limited))
        .collect();
    let mut withheld = 0;
    for Pointed {
        agent,
        id,
        members,
        mut span,
        safe,
        alone,
        ..
    } in chosen
    {
        // Quarantine the whole family before any of its ids or words can be
        // formatted.  In particular, never repair a hostile id into a
        // plausible pointer and never emit a pointer for a safe root when
        // one of its subagents has an unsafe id.
        if !safe || !team::plain_id(&id) {
            withheld += 1;
            continue;
        }
        // A session read only by its subagents: what was typed in it is
        // unknown.
        let (mut messages, mut partial) = (0, alone);
        for s in &members {
            let typed = said.get(&(s.agent.clone(), s.id.clone()));
            if let Some((first, last)) = typed.and_then(|t| t.1) {
                import::widen(&mut span, first);
                import::widen(&mut span, last);
            }
            messages += typed.map_or(0, |t| t.0);
            // A subagent whose turns `messages` never reads for messages —
            // a Codex subagent's, a Vibe child session's: they are its
            // parent agent's prompts — is not left unknown by that; any
            // other transcript not read leaves its count unknown. The rule
            // mirrors `messages`' own skip.
            let unread = !(s.subagent && !matches!(s.agent.as_str(), "claude" | "opencode"));
            partial |= read
                .get(&(s.agent.as_str(), s.id.as_str()))
                .map_or(unread, |limited| *limited);
        }
        let Some(span) = span else {
            continue;
        };
        if named.contains(&(agent.clone(), id.clone())) {
            continue;
        }
        values.push(format!(
            "{agent} {id} ({}{}, {})",
            if partial { "at least " } else { "" },
            many(messages, "message"),
            when(span)
        ));
        named.insert((agent, id));
    }
    if withheld > 0 {
        found.notes.push(format!(
            "{} of this clone {} an unsafe session id, so no pointer is added for {}",
            many(withheld, "agent session"),
            if withheld == 1 { "has" } else { "have" },
            if withheld == 1 { "it" } else { "them" },
        ));
    }
    if let Some((message, added)) = with_trailers(&message, &values) {
        found.message = Some(message);
        found.added = added;
    }
    Ok(found)
}

/// The sessions the `Agent-Session` lines of a message name, by agent and
/// id: every such line that is no comment, in its trailers or above them,
/// down to the line below which `git commit -v` shows the diff.
fn named_in(message: &str) -> BTreeSet<(String, String)> {
    message
        .lines()
        .take_while(|line| !scissors(line))
        .filter(|line| !line.starts_with('#'))
        // An indented line is a continuation, not a new identity to trim
        // into a pointer.
        .filter(|line| !line.starts_with([' ', '\t']))
        .filter_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.trim().eq_ignore_ascii_case(KEY).then_some(value)
        })
        .filter_map(session_of)
        .collect()
}

/// The line `git commit -v` puts above the diff, after its comment sign.
const SCISSORS: &str = "------------------------ >8 ------------------------";

/// The agent and session id an `Agent-Session` value names.  This is a
/// parser, not a whitespace flattener: the raw value must contain exactly
/// one safe agent/id pair, followed by nothing or by the pointer metadata
/// vessa writes.  Legacy values with unsafe ids or attacker-added words are
/// quarantined and reported by the caller instead of becoming occurrences.
pub fn session_of(value: &str) -> Option<(String, String)> {
    // git's value-only format may leave the one space after the colon.  Do
    // not trim arbitrary whitespace: tabs, newlines and repeated spaces are
    // part of the untrusted input, not formatting to repair.
    let value = value.strip_prefix(' ').unwrap_or(value);
    if value.is_empty()
        || value
            .chars()
            .any(|c| !crate::render::shown(c) || (c.is_whitespace() && c != ' '))
    {
        return None;
    }
    let (head, metadata) = value
        .split_once(" (")
        .map_or((value, None), |(head, metadata)| (head, Some(metadata)));
    let (agent, id) = head.split_once(' ')?;
    if agent.is_empty()
        || id.is_empty()
        || id.contains(' ')
        || !team::plain_id(agent)
        || !team::plain_id(id)
        || metadata.is_some_and(|metadata| !pointer_metadata(metadata))
    {
        return None;
    }
    Some((agent.to_owned(), id.to_owned()))
}

/// The metadata after the opening ` (` of a pointer.  Bare `agent id`
/// trailers remain readable for compatibility; when metadata is present it
/// must be the count and UTC span vessa actually writes (or the older count
/// alone), never arbitrary attacker words unfolded into the value.
fn pointer_metadata(metadata: &str) -> bool {
    let Some(metadata) = metadata.strip_suffix(')') else {
        return false;
    };
    let (count, span) = metadata
        .split_once(", ")
        .map_or((metadata, None), |(count, span)| (count, Some(span)));
    if !pointer_count(count) {
        return false;
    }
    span.is_none_or(pointer_span)
}

/// One UTC instant or the two forms of span `when` writes.  A range has one
/// date on the left and either a time or a second date on the right, so parse
/// its parts rather than asking one `NaiveDateTime` format to hold two times.
fn pointer_span(span: &str) -> bool {
    let Some((first, last)) = span.split_once('–') else {
        return chrono::NaiveDateTime::parse_from_str(span, "%Y-%m-%d %H:%M UTC").is_ok();
    };
    let Ok(first) = chrono::NaiveDateTime::parse_from_str(first, "%Y-%m-%d %H:%M") else {
        return false;
    };
    let last = chrono::NaiveDateTime::parse_from_str(last, "%Y-%m-%d %H:%M UTC")
        .ok()
        .or_else(|| {
            let time = chrono::NaiveTime::parse_from_str(last, "%H:%M UTC").ok()?;
            Some(first.date().and_time(time))
        });
    last.is_some_and(|last| first <= last)
}

fn pointer_count(count: &str) -> bool {
    let count = count.strip_prefix("at least ").unwrap_or(count);
    let Some((number, noun)) = count.split_once(' ') else {
        return false;
    };
    !number.is_empty()
        && number.bytes().all(|b| b.is_ascii_digit())
        && match (number, noun) {
            ("1", "message") => true,
            (_, "messages") => number != "1",
            _ => false,
        }
}

/// When a session was active, to the minute, in UTC: `2026-11-12
/// 11:02–11:40 UTC`, with the second date when it differs.
fn when((first, last): Span) -> String {
    let (first, last) = (first.to_utc(), last.to_utc());
    let minute = "%Y-%m-%d %H:%M";
    let (from, to) = (
        first.format(minute).to_string(),
        last.format(minute).to_string(),
    );
    if from == to {
        format!("{from} UTC")
    } else if first.date_naive() == last.date_naive() {
        format!("{from}–{} UTC", last.format("%H:%M"))
    } else {
        format!("{from}–{to} UTC")
    }
}

fn now() -> Result<DateTime<FixedOffset>> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
    Ok(DateTime::from_timestamp(i64::try_from(now.as_secs())?, 0)
        .context("the clock is out of range")?
        .fixed_offset())
}

/// The commit time of the newest of `commits`; none for none.
fn newest(commits: &[String]) -> Result<Option<DateTime<FixedOffset>>> {
    if commits.is_empty() {
        return Ok(None);
    }
    let mut args = vec!["show", "-s", "--format=%ct", "--end-of-options"];
    args.extend(commits.iter().map(String::as_str));
    let said = team::run(&args)?;
    let mut newest = None;
    for line in said.lines() {
        let at: i64 = line
            .trim()
            .parse()
            .with_context(|| format!("git gave {line:?} for a commit time"))?;
        let at = DateTime::from_timestamp(at, 0).context("a commit time out of range")?;
        newest = newest.max(Some(at.fixed_offset()));
    }
    Ok(newest)
}

/// Git output whose trailer values must remain raw.  `team::run` trims its
/// stdout for ordinary command answers; that is not safe for an untrusted
/// identity, where trimming could manufacture a valid-looking value.
fn raw_git(args: &[&str]) -> Result<String> {
    let out = team::output(args, None, &[])?;
    if !out.status.success() {
        bail!(
            "git {}: {}",
            args[0],
            shown(String::from_utf8_lossy(&out.stderr).trim())
        );
    }
    Ok(String::from_utf8(out.stdout)?)
}

/// The `Agent-Session` trailers of a raw commit message, parsed from the
/// message itself rather than from Git's %(trailers) formatter. Git
/// flattens an empty value's continuation into the value even without
/// `unfold`, and matching its reported values back against message lines
/// let one trailer's opening line validate another's flattened value
/// (third, fourth and fifth independent reviews, blocking). One
/// representation, read positionally, has no such seam.
///
/// The block read is a strict subset of the one Git recognizes (eighth
/// independent review, blocking): Git reads a trailer block only at the
/// end of the message, after a blank line, with a non-blank line above
/// that blank — a message that is nothing but trailers, a subject line
/// shaped like a trailer, or a prose paragraph holding a trailer-shaped
/// line names no trailer to Git, and this parser names none either.
/// Within the block Git tolerates some prose; this parser never does —
/// every column-0 line must be trailer-shaped, and an indented line
/// before any trailer line invalidates the block — so it never names a
/// trailer Git would not. The compatibility note: a hand-written block
/// mixing prose and trailers loses its pointers here, where Git would
/// still read them; vessa's own hook never writes such a block. An
/// indented line continuing a trailer marks it multi-line, and a
/// multi-line value is never an identity. The whitespace sets are Git's
/// own, pinned empirically against Git 2.54 (ninth independent review,
/// blocking): a blank line is empty or all space, tab or carriage
/// return — form feed and vertical tab are blank to neither Git nor this
/// parser; the gap between a key and its colon is space or tab only, and
/// nothing is trimmed from the key's front, so a line opening with any
/// other whitespace is not a trailer to Git; a value is trimmed of
/// leading space and tab and of trailing space, tab and carriage return,
/// exactly as Git's formatter trims it. Form feed, vertical tab and
/// Unicode whitespace survive to `session_of`, which rejects them, so an
/// invalid raw identity is never repaired into a valid one (eighth and
/// ninth independent reviews, blocking). Every set is a subset of Git's:
/// a byte Git would not trim is never trimmed. The bool says whether the
/// value was written as one line.
fn agent_session_trailers(message: &str) -> Vec<(String, bool)> {
    let lines: Vec<&str> = message.lines().collect();
    // Git's blank line: empty, or all space, tab or carriage return.
    let blank = |line: &str| line.bytes().all(|b| b == b' ' || b == b'\t' || b == b'\r');
    // Trailing blank lines are not part of the block Git reads.
    let mut end = lines.len();
    while end > 0 && blank(lines[end - 1]) {
        end -= 1;
    }
    // No blank line means no trailer block: Git reads none in a message
    // that is one paragraph, whatever its lines look like.
    let Some(separator) = lines[..end].iter().rposition(|line| blank(line)) else {
        return Vec::new();
    };
    // The blank must sit below a non-blank line — the subject. A message
    // that opens with blank lines names no trailer to Git.
    if !lines[..separator].iter().any(|line| !blank(line)) {
        return Vec::new();
    }
    let mut trailers: Vec<(String, bool)> = Vec::new();
    let mut opened = false;
    let mut open: Option<usize> = None;
    for line in &lines[separator + 1..end] {
        if line.starts_with([' ', '\t']) {
            // A continuation of the trailer line above it; before any
            // trailer line it continues nothing, and Git reads no block.
            if !opened {
                return Vec::new();
            }
            // A continuation of the open trailer, if it is ours: the value
            // is multi-line and never an identity.
            if let Some(i) = open {
                let (value, whole) = &mut trailers[i];
                if *whole {
                    *whole = false;
                    value.push('\n');
                    value.push_str(line);
                }
            }
            continue;
        }
        // Any other column-0 line closes the open trailer: an indented
        // line after it continues that line, not ours.
        open = None;
        // A column-0 line that is not trailer-shaped makes the block prose
        // to this parser: the strict subset, so a trailer Git would not
        // recognize is never named (eighth independent review, blocking).
        let Some(colon) = line.find(':') else {
            return Vec::new();
        };
        // The key is the line up to the colon less the space or tab Git
        // allows in the gap; nothing is trimmed from its front — a line
        // opening with any other whitespace is not a trailer to Git
        // (ninth independent review, blocking).
        let key = line[..colon].trim_end_matches([' ', '\t']);
        if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return Vec::new();
        }
        opened = true;
        // Git matches trailer keys case-insensitively, so the parser must
        // too: a lowercase `agent-session:` trailer is the same trailer
        // (first independent review, blocking).
        if key.eq_ignore_ascii_case(KEY) {
            // Git's formatter trims the value's leading space and tab
            // and its trailing space, tab and carriage return; the
            // parser normalizes the same way, so constructed messages
            // and parsed values agree. Nothing else is trimmed — form
            // feed, vertical tab and Unicode whitespace survive to
            // `session_of`, which rejects them: no repair into a valid
            // identity (ninth independent review, blocking).
            let value = line[colon + 1..]
                .trim_start_matches([' ', '\t'])
                .trim_end_matches([' ', '\t', '\r']);
            trailers.push((value.to_owned(), true));
            open = Some(trailers.len() - 1);
        }
    }
    trailers
}

/// The `Agent-Session` trailers of `commits`, each with whether its value
/// was written as one line — parsed from each raw message itself (see
/// [`agent_session_trailers`]).
fn trailers_of(commits: &[&str]) -> Result<Vec<(String, bool)>> {
    if commits.is_empty() {
        return Ok(Vec::new());
    }
    // One NUL-delimited pair per commit — id, raw message — with Git's
    // newline between commits riding on the next id. A commit message
    // cannot contain a NUL, so the pairs parse unambiguously, and each
    // message's trailers are parsed from the message itself (see
    // [`agent_session_trailers`]).
    let mut args = vec!["show", "-s", "--format=%H%x00%B%x00", "--end-of-options"];
    args.extend(commits);
    let said = raw_git(&args)?;
    let chunks: Vec<&str> = said.split('\0').collect();
    let mut values = Vec::new();
    for message in chunks.iter().skip(1).step_by(2) {
        values.extend(agent_session_trailers(message));
    }
    Ok(values)
}

/// A commit, as `vessa messages --commit` reads it.
pub struct Commit {
    /// Its full id.
    pub id: String,
    /// Its newest parent's time (a first commit's own, less a day), and its
    /// own: the window its sessions' messages are read in, as the hook read
    /// them when it was made.
    pub after: DateTime<FixedOffset>,
    pub until: DateTime<FixedOffset>,
    /// Its `Agent-Session` trailers, each with the session it names, if it
    /// names one. An invalid value is terminal-scrubbed for the visible gap;
    /// it is never repaired into an identity.
    pub trailers: Vec<(String, Option<(String, String)>)>,
}

/// The commit `rev` names, with its pointers.
pub fn commit(rev: &str) -> Result<Commit> {
    let commit = format!("{rev}^{{commit}}");
    let said = raw_git(&[
        "show",
        "-s",
        "--format=%H%n%ct%n%P%n%B",
        "--end-of-options",
        &commit,
    ])?;
    // The message is the fourth part, whole: it may contain any newlines,
    // and its trailers are parsed from it (see [`agent_session_trailers`]).
    let mut lines = said.splitn(4, '\n');
    let id = lines.next().context("git named no commit")?.to_owned();
    let until = lines
        .next()
        .and_then(|t| t.parse().ok())
        .and_then(|t| DateTime::from_timestamp(t, 0))
        .context("git gave no commit time")?
        .fixed_offset();
    let parents: Vec<String> = lines
        .next()
        .unwrap_or_default()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    let after = match newest(&parents)? {
        Some(at) => at,
        None => until - chrono::TimeDelta::seconds(RECENT),
    };
    let written = lines.next().unwrap_or_default();
    let trailers = agent_session_trailers(written)
        .into_iter()
        .map(|(value, whole)| {
            // A multi-line value names no session, whatever its shape.
            let session = if whole { session_of(&value) } else { None };
            let shown = if session.is_some() {
                value
            } else {
                // The gap may quote the value only as clean inline text;
                // controls, continuations and bidi never reach either stream.
                crate::scrub::for_terminal(&value)
            };
            (shown, session)
        })
        .collect();
    Ok(Commit {
        id,
        after,
        until,
        trailers,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// First independent review, blocking: trailer keys match
    /// case-insensitively, so the parser must too — a lowercase
    /// `agent-session:` trailer yields its value.
    #[test]
    fn trailer_keys_are_matched_case_insensitively() {
        let message = "Subject\n\nAgent-Session: claude upper\nagent-session: claude lower\nAGENT-SESSION: claude caps\n";
        let values = agent_session_trailers(message);
        assert_eq!(
            values,
            vec![
                ("claude upper".to_owned(), true),
                ("claude lower".to_owned(), true),
                ("claude caps".to_owned(), true)
            ],
            "{values:?}"
        );
        // A trailer line whose key is not the trailer key opens no trailer.
        assert!(agent_session_trailers("Subject\n\nSigned-off-by: someone\n").is_empty());
    }

    /// The parser reads one representation positionally, so the flattening
    /// attacks Git's formatter enables have no seam to exploit (third,
    /// fourth and fifth independent reviews, blocking).
    #[test]
    fn trailers_are_parsed_from_the_message_positionally() {
        // A continuation marks its trailer multi-line, never an identity.
        let values = agent_session_trailers("Subject\n\nAgent-Session: claude\n   forged\n");
        assert_eq!(values, vec![("claude\n   forged".to_owned(), false)]);
        // An empty value's continuation — the shape Git flattens — stays
        // visibly multi-line instead of becoming one clean value.
        let values = agent_session_trailers("Subject\n\nAgent-Session:\n   claude forged\n");
        assert_eq!(values, vec![("\n   claude forged".to_owned(), false)]);
        // One trailer's opening line never validates another's value.
        let values = agent_session_trailers(
            "Subject\n\nAgent-Session: claude forged\n   extra\nAgent-Session:\n   claude forged\n",
        );
        assert!(values.iter().all(|(_, whole)| !whole), "{values:?}");
        assert!(
            values.iter().all(|(value, _)| session_of(value).is_none()),
            "{values:?}"
        );
        // Trailing blank lines do not hide a legitimate trailer block.
        let values = agent_session_trailers("Subject\n\nAgent-Session: claude x\n\n\n");
        assert_eq!(values, vec![("claude x".to_owned(), true)]);
        // A quoted example above the block is not a trailer.
        let values = agent_session_trailers(
            "Subject\n\nSee:\n   Agent-Session: claude quoted\n\nAgent-Session: claude real\n",
        );
        assert_eq!(values, vec![("claude real".to_owned(), true)]);
    }

    /// Eighth independent review, blocking: the parser accepted trailer
    /// shapes Git does not recognize — a subject line shaped like a
    /// trailer, a prose paragraph holding a trailer-shaped line — and so
    /// created occurrences for examples Git reads no trailer in. The
    /// parser now reads a strict subset of Git's block. Every shape below
    /// was checked against Git 2.54's own %(trailers) formatter.
    #[test]
    fn trailer_blocks_are_a_strict_subset_of_gits_own() {
        // A message that is nothing but trailers: Git reads no block
        // without a blank line above one.
        assert!(agent_session_trailers("Agent-Session: claude forged\n").is_empty());
        assert!(agent_session_trailers("Agent-Session: claude a\nSigned-off-by: b\n").is_empty());
        // A prose paragraph with a trailer-shaped line in it, no blank.
        assert!(agent_session_trailers(
            "This is prose\nAgent-Session: claude forged\nmore prose\n"
        )
        .is_empty());
        // A prose line inside the block, blank above it: Git reads no
        // trailer from a block of one trailer and one prose line, and
        // this parser reads none from any block holding prose.
        assert!(
            agent_session_trailers("Subject\n\nprose\nAgent-Session: claude forged\n").is_empty()
        );
        assert!(
            agent_session_trailers("Subject\n\nAgent-Session: claude forged\nprose\n").is_empty()
        );
        // A block Git does read (two trailers around one prose line)
        // loses its pointers here: the strict subset, said in the doc.
        assert!(agent_session_trailers(
            "Subject\n\nAgent-Session: claude real\nprose\nSigned-off-by: b\n"
        )
        .is_empty());
        // Blank lines above the block with no subject above them.
        assert!(agent_session_trailers("\nAgent-Session: claude x\n").is_empty());
        assert!(agent_session_trailers(" \n\nAgent-Session: claude x\n").is_empty());
        // An indented line before any trailer line continues nothing.
        assert!(
            agent_session_trailers("Subject\n\n  indented\nAgent-Session: claude x\n").is_empty()
        );
        // Whitespace-only separator lines are blank to Git and to this
        // parser, and a CRLF message reads as Git reads it.
        assert_eq!(
            agent_session_trailers("Subject\n \nAgent-Session: claude x\n"),
            vec![("claude x".to_owned(), true)]
        );
        assert_eq!(
            agent_session_trailers("Subject\r\n\r\nAgent-Session: claude x\r\n"),
            vec![("claude x".to_owned(), true)]
        );
    }

    /// Eighth independent review, blocking: trimming Unicode whitespace
    /// repaired invalid raw identities into valid ones. Only ASCII
    /// whitespace is trimmed, as Git's formatter trims it; the rest
    /// survives to `session_of`, which rejects it.
    #[test]
    fn unicode_whitespace_is_never_trimmed_into_an_identity() {
        // A trailing NO-BREAK SPACE survives the parse, as it survives
        // Git's own formatter, and names no session.
        let values = agent_session_trailers("Subject\n\nAgent-Session: claude abc\u{a0}\n");
        assert_eq!(values, vec![("claude abc\u{a0}".to_owned(), true)]);
        assert!(session_of(&values[0].0).is_none());
        // A leading one likewise.
        let values = agent_session_trailers("Subject\n\nAgent-Session:\u{a0}claude abc\n");
        assert_eq!(values, vec![("\u{a0}claude abc".to_owned(), true)]);
        assert!(session_of(&values[0].0).is_none());
    }

    /// Ninth independent review, blocking: the whitespace sets must be
    /// Git's own, not `trim_ascii`'s — Git preserves form feed and
    /// vertical tab in values, rejects them in the key gap and at a
    /// line's front, and does not call a line of them blank. Every shape
    /// below was checked against Git 2.54's own %(trailers) formatter
    /// with `--cleanup=verbatim`.
    #[test]
    fn trailer_whitespace_sets_are_gits_own() {
        // A line opening with a carriage return or form feed is not a
        // trailer to Git, and to this parser.
        assert!(agent_session_trailers("Subject\n\n\rAgent-Session: claude forged\n").is_empty());
        assert!(
            agent_session_trailers("Subject\n\n\u{c}Agent-Session: claude forged\n").is_empty()
        );
        // Form feed or carriage return in the gap before the colon.
        assert!(
            agent_session_trailers("Subject\n\nAgent-Session\u{c}: claude forged\n").is_empty()
        );
        assert!(agent_session_trailers("Subject\n\nAgent-Session\r: claude forged\n").is_empty());
        // A line of form feed or vertical tab is not a blank separator.
        assert!(agent_session_trailers("Subject\n\u{c}\nAgent-Session: claude x\n").is_empty());
        assert!(agent_session_trailers("Subject\n\u{b}\nAgent-Session: claude x\n").is_empty());
        // Form feed and vertical tab survive in the value, as Git keeps
        // them, and name no session.
        for (message, kept) in [
            (
                "Subject\n\nAgent-Session:\u{c}claude forged\n",
                "\u{c}claude forged",
            ),
            (
                "Subject\n\nAgent-Session: claude forged\u{c}\n",
                "claude forged\u{c}",
            ),
            (
                "Subject\n\nAgent-Session: claude forged\u{b}\n",
                "claude forged\u{b}",
            ),
        ] {
            let values = agent_session_trailers(message);
            assert_eq!(values, vec![(kept.to_owned(), true)], "{message:?}");
            assert!(session_of(&values[0].0).is_none(), "{message:?}");
        }
        // What Git does trim is trimmed here too: leading space and tab,
        // trailing space, tab and carriage return, and a space or tab in
        // the key gap.
        for message in [
            "Subject\n\nAgent-Session:  claude x\n",
            "Subject\n\nAgent-Session:\tclaude x\n",
            "Subject\n\nAgent-Session: claude x \n",
            "Subject\n\nAgent-Session: claude x\t\n",
            "Subject\n\nAgent-Session: claude x\r",
            "Subject\n\nAgent-Session : claude x\n",
            "Subject\n\nAgent-Session\t: claude x\n",
        ] {
            assert_eq!(
                agent_session_trailers(message),
                vec![("claude x".to_owned(), true)],
                "{message:?}"
            );
        }
    }

    // ---- the gated pointer emission (CL-02-V V-4, vessa#88) ----------------

    const HEAD: &str = "cafe02da4b1e55d35c574205c3d4f6a7b8c9d0e1";

    fn temp_repo(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "vessa-hook-pointer-{}-{}-{name}",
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
        assert!(
            out.status.success(),
            "git init: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        root
    }

    /// A session fact for `session`, written and indexed as a gated collect
    /// writes it (V-3), so a trailer naming the session resolves to it.
    fn write_fact_for(common: &Path, session: &str) -> String {
        let input = crate::facts::FactInput {
            agent: "claude",
            session_id: session,
            source_sha256:
                "sha256:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
            first_at: Some("2026-12-28T09:00:00Z"),
            last_at: Some("2026-12-28T12:00:00Z"),
            placement_class: crate::facts::PlacementClass::Folder,
            repo_sha256: "sha256:2c26b46b68ffc68ff99b453c1d30413413422d706483bfa0f98a5e886266e7ae",
            gaps: Vec::new(),
            previous: Vec::new(),
            observed_at: "2026-12-28T12:00:00Z",
            recorded_at: "2026-12-28T12:00:01Z",
        };
        let (value, bytes) = crate::facts::fact_envelope(&input).unwrap();
        let id = value["id"].as_str().unwrap().to_owned();
        crate::facts::write_fact(common, &id, &bytes).unwrap();
        crate::facts::index_fact(common, "claude", session, &bytes).unwrap();
        id
    }

    fn count_pointer_files(common: &Path) -> usize {
        let store = common.join("vessa/pointers");
        let mut count = 0;
        for aa in std::fs::read_dir(&store).unwrap() {
            for file in std::fs::read_dir(aa.unwrap().path()).unwrap() {
                let _ = file.unwrap();
                count += 1;
            }
        }
        count
    }

    #[test]
    fn emission_resolves_each_trailer_to_its_head_fact_or_says_unresolved() {
        let root = temp_repo("resolve");
        let common = root.join(".git");
        let fact_id = write_fact_for(&common, "s-1");
        // The trailers as post-commit reads them: one naming a session with
        // a head fact, one naming a session with none, one malformed (already
        // said by the occurrence pass, not re-said here).
        let values = vec![
            (
                "claude s-1 (1 message, 2026-12-28 12:00 UTC)".to_owned(),
                true,
            ),
            (
                "claude s-2 (2 messages, 2026-12-28 12:00 UTC)".to_owned(),
                true,
            ),
            ("claude".to_owned(), true),
        ];
        let notes = pointer_notes(
            &common,
            HEAD,
            &values,
            "2026-12-28T12:00:00Z",
            "2026-12-28T12:00:01Z",
        );
        assert!(notes.is_empty(), "{notes:?}");
        // The resolved pointer is exactly the envelope the builder pins.
        let trailer = "claude s-1 (1 message, 2026-12-28 12:00 UTC)";
        let (expected, _) = crate::pointer::pointer_envelope(&crate::pointer::PointerInput {
            commit: HEAD,
            trailer_sha256: &crate::envelope::content_digest(trailer.as_bytes()),
            fact_id: Some(&fact_id),
            agent: "claude",
            session_id: "s-1",
            resolution: crate::pointer::Resolution::Resolved,
            gaps: Vec::new(),
            observed_at: "2026-12-28T12:00:00Z",
            recorded_at: "2026-12-28T12:00:01Z",
        })
        .unwrap();
        let expected_id = expected["id"].as_str().unwrap().to_owned();
        let (found_id, found) = crate::pointer::read_head_pointer(&common, HEAD, "claude", "s-1")
            .unwrap()
            .unwrap();
        assert_eq!(found_id, expected_id);
        assert_eq!(found, expected);
        assert_eq!(
            crate::pointer::read_resolution(&found).unwrap(),
            crate::pointer::Resolution::Resolved
        );
        assert_eq!(
            found["payload"]["fact_id"],
            serde_json::Value::String(fact_id)
        );
        assert_eq!(
            found["coverage"]["state"],
            serde_json::Value::String("complete".to_owned())
        );
        // The stored bytes sit at the ratified path and verify.
        assert_eq!(
            crate::pointer::read_pointer(&common, &expected_id).unwrap(),
            expected
        );
        // The unresolved pointer: said with its gap, never a guess.
        let (_, found) = crate::pointer::read_head_pointer(&common, HEAD, "claude", "s-2")
            .unwrap()
            .unwrap();
        assert_eq!(
            crate::pointer::read_resolution(&found).unwrap(),
            crate::pointer::Resolution::Unresolved
        );
        assert!(found["payload"].get("fact_id").is_none());
        assert_eq!(
            found["coverage"]["state"],
            serde_json::Value::String("partial".to_owned())
        );
        assert_eq!(
            found["coverage"]["gaps"][0]["code"],
            serde_json::Value::String("unresolved_pointer".to_owned())
        );
        assert_eq!(
            found["coverage"]["gaps"][0]["scope"],
            serde_json::Value::String("commit".to_owned())
        );
        assert_eq!(
            found["subject"]["id"],
            serde_json::Value::String(HEAD.to_owned())
        );
        // The malformed trailer produced no pointer: exactly two files.
        assert_eq!(count_pointer_files(&common), 2);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_failed_resolution_lookup_is_said_not_guessed() {
        // The facts store cannot be read (no repository here): a lookup
        // failure is not absence, so no `unresolved` pointer is minted from
        // it — the failure is said, and nothing is written (V-9, X-5).
        let root = std::env::temp_dir().join(format!(
            "vessa-hook-pointer-{}-{}-nolook",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let values = vec![(
            "claude s-1 (1 message, 2026-12-28 12:00 UTC)".to_owned(),
            true,
        )];
        let notes = pointer_notes(
            &root,
            HEAD,
            &values,
            "2026-12-28T12:00:00Z",
            "2026-12-28T12:00:01Z",
        );
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].contains("s-1"), "{notes:?}");
        assert!(
            !root.join("vessa").exists(),
            "no pointer is written from a failed lookup"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn an_unchanged_pointer_keeps_its_heads_id_on_reemission() {
        let root = temp_repo("dedup");
        let common = root.join(".git");
        write_fact_for(&common, "s-1");
        let values = vec![(
            "claude s-1 (1 message, 2026-12-28 12:00 UTC)".to_owned(),
            true,
        )];
        let first = pointer_notes(
            &common,
            HEAD,
            &values,
            "2026-12-28T12:00:00Z",
            "2026-12-28T12:00:01Z",
        );
        assert!(first.is_empty(), "{first:?}");
        let (id_first, _) = crate::pointer::read_head_pointer(&common, HEAD, "claude", "s-1")
            .unwrap()
            .unwrap();
        // A later recording of the same observation keeps the id: recorded_at
        // is adapter metadata, set aside by same_pointer (ARC-003).
        let second = pointer_notes(
            &common,
            HEAD,
            &values,
            "2026-12-28T12:00:00Z",
            "2026-12-28T13:00:01Z",
        );
        assert!(second.is_empty(), "{second:?}");
        let (id_second, _) = crate::pointer::read_head_pointer(&common, HEAD, "claude", "s-1")
            .unwrap()
            .unwrap();
        assert_eq!(
            id_first, id_second,
            "an unchanged pointer keeps its head's id, whatever the clock"
        );
        assert_eq!(count_pointer_files(&common), 1, "nothing new was minted");
        // A changed trailer is a new pointer; the index ref moves and the old
        // file stays (immutable history, ARC-004).
        let changed = vec![(
            "claude s-1 (2 messages, 2026-12-28 12:00 UTC)".to_owned(),
            true,
        )];
        let third = pointer_notes(
            &common,
            HEAD,
            &changed,
            "2026-12-28T12:00:00Z",
            "2026-12-28T14:00:01Z",
        );
        assert!(third.is_empty(), "{third:?}");
        let (id_third, _) = crate::pointer::read_head_pointer(&common, HEAD, "claude", "s-1")
            .unwrap()
            .unwrap();
        assert_ne!(id_first, id_third);
        assert_eq!(count_pointer_files(&common), 2);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_broken_pointer_store_is_said_and_never_fatal() {
        // V-9 mutation at the unit seam: the store cannot be created (a file
        // blocks <git-common>/vessa), so every emission fails — each failure
        // is said in the notes, never raised, never a panic.
        let root = temp_repo("broken");
        let common = root.join(".git");
        std::fs::write(common.join("vessa"), "blocker").unwrap();
        let values = vec![
            (
                "claude s-1 (1 message, 2026-12-28 12:00 UTC)".to_owned(),
                true,
            ),
            (
                "claude s-2 (1 message, 2026-12-28 12:00 UTC)".to_owned(),
                true,
            ),
        ];
        let notes = pointer_notes(
            &common,
            HEAD,
            &values,
            "2026-12-28T12:00:00Z",
            "2026-12-28T12:00:01Z",
        );
        assert_eq!(notes.len(), 2, "each failure is said: {notes:?}");
        assert!(
            notes.iter().all(|note| note.contains("no pointer written")),
            "{notes:?}"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    /// The test seam over the per-trailer loop: run it on a channel with
    /// pinned timestamps and collect the notes, as the hook's main thread
    /// would say them.
    fn pointer_notes(
        common: &Path,
        head: &str,
        values: &[(String, bool)],
        observed_at: &str,
        recorded_at: &str,
    ) -> Vec<String> {
        let (sent, received) = std::sync::mpsc::channel();
        pointer_worker_body(common, head, values, observed_at, recorded_at, &sent);
        drop(sent);
        received
            .iter()
            .filter_map(|message| match message {
                PointerProgress::Note(note) => Some(note),
                _ => None,
            })
            .collect()
    }

    /// Review round 1 (vessa#88), blocking: the worker reports each
    /// trailer's outcome as it happens — Started, one message per valid
    /// trailer, then Done — so a timeout can say what was answered. Drives
    /// the production entry (pointer_run), so the production ordering is
    /// what this pins (review round 3, look).
    #[test]
    fn the_worker_reports_each_trailers_outcome_as_it_happens() {
        let (root, head) = temp_repo_with_commit("progress");
        let common = root.join(".git");
        write_fact_for(&common, "s-1");
        let values = vec![
            (
                "claude s-1 (1 message, 2026-12-28 12:00 UTC)".to_owned(),
                true,
            ),
            (
                "claude s-2 (2 messages, 2026-12-28 12:00 UTC)".to_owned(),
                true,
            ),
            ("claude".to_owned(), true),
        ];
        let (sent, received) = std::sync::mpsc::channel();
        pointer_run(&common, &head, &values, &sent);
        drop(sent);
        let messages: Vec<PointerProgress> = received.iter().collect();
        // The malformed trailer is not counted; both valid ones answered
        // (s-1 resolved, s-2 written unresolved), then Done.
        assert_eq!(
            messages,
            vec![
                PointerProgress::Started(2),
                PointerProgress::Answered,
                PointerProgress::Answered,
                PointerProgress::Done,
            ]
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn the_worker_says_each_failure_as_it_happens() {
        let (root, head) = temp_repo_with_commit("progress-broken");
        let common = root.join(".git");
        std::fs::write(common.join("vessa"), "blocker").unwrap();
        let values = vec![
            (
                "claude s-1 (1 message, 2026-12-28 12:00 UTC)".to_owned(),
                true,
            ),
            (
                "claude s-2 (1 message, 2026-12-28 12:00 UTC)".to_owned(),
                true,
            ),
        ];
        let (sent, received) = std::sync::mpsc::channel();
        pointer_run(&common, &head, &values, &sent);
        drop(sent);
        let messages: Vec<PointerProgress> = received.iter().collect();
        assert_eq!(messages.len(), 4, "{messages:?}");
        assert_eq!(messages[0], PointerProgress::Started(2));
        assert!(
            matches!(&messages[1], PointerProgress::Note(note) if note.contains("no pointer written for claude s-1"))
        );
        assert!(
            matches!(&messages[2], PointerProgress::Note(note) if note.contains("no pointer written for claude s-2"))
        );
        assert_eq!(messages[3], PointerProgress::Done);
        std::fs::remove_dir_all(&root).ok();
    }

    /// Review round 1 (vessa#88), blocking: a timeout must not claim no
    /// pointers were written when earlier trailers already answered, and
    /// must not discard their diagnostics — the notes are said as they
    /// arrive, and the timeout says the count.
    #[test]
    fn a_timeout_says_what_was_answered_and_keeps_the_earlier_diagnostics() {
        let (sent, received) = std::sync::mpsc::channel();
        sent.send(PointerProgress::Started(3)).unwrap();
        sent.send(PointerProgress::Answered).unwrap();
        sent.send(PointerProgress::Note(
            "no pointer written for claude s-2: why".to_owned(),
        ))
        .unwrap();
        // The worker stalls here: no Done, the sender kept alive.
        let mut said: Vec<String> = Vec::new();
        collect_pointer_progress(
            &received,
            Instant::now() + Duration::from_millis(50),
            &mut |message| said.push(message.to_owned()),
        );
        assert_eq!(
            said,
            vec![
                "no pointer written for claude s-2: why".to_owned(),
                "post-commit timed out; 2 of 3 trailers answered, the rest not answered".to_owned(),
            ]
        );
    }

    #[test]
    fn a_worker_that_dies_mid_stream_is_said_with_the_count() {
        let (sent, received) = std::sync::mpsc::channel();
        sent.send(PointerProgress::Started(2)).unwrap();
        sent.send(PointerProgress::Answered).unwrap();
        drop(sent);
        // The worker died without Done.
        let mut said: Vec<String> = Vec::new();
        collect_pointer_progress(
            &received,
            Instant::now() + Duration::from_secs(5),
            &mut |message| said.push(message.to_owned()),
        );
        assert_eq!(
            said,
            vec![
                "1 of 2 trailers answered before vessa failed while reading, the rest not answered"
                    .to_owned()
            ]
        );
    }

    /// Review round 2 (vessa#88), blocking: the deadline check must not
    /// return before consuming already queued outcomes — a queued note is a
    /// diagnostic that must be said, and a queued answer must be counted.
    /// Review round 2 (vessa#88), blocking: the deadline check must not
    /// return before consuming already queued outcomes — a queued note is a
    /// diagnostic that must be said, and a queued answer must be counted.
    #[test]
    fn a_timeout_drains_queued_outcomes_before_saying() {
        let (sent, received) = std::sync::mpsc::channel();
        sent.send(PointerProgress::Started(2)).unwrap();
        sent.send(PointerProgress::Note(
            "no pointer written for claude s-1: why".to_owned(),
        ))
        .unwrap();
        sent.send(PointerProgress::Answered).unwrap();
        // The deadline has already passed, with outcomes still queued.
        let mut said: Vec<String> = Vec::new();
        collect_pointer_progress(&received, Instant::now(), &mut |message| {
            said.push(message.to_owned())
        });
        assert_eq!(
            said,
            vec![
                "no pointer written for claude s-1: why".to_owned(),
                "post-commit timed out; 2 of 2 trailers answered".to_owned(),
            ]
        );
    }

    /// Review round 3 (vessa#88), look: a timeout before the worker's first
    /// message must not report a misleading zero of zero.
    #[test]
    fn a_timeout_before_the_worker_started_says_so() {
        let (sent, received) = std::sync::mpsc::channel();
        // Nothing sent; the sender kept alive; the deadline passes.
        let mut said: Vec<String> = Vec::new();
        collect_pointer_progress(
            &received,
            Instant::now() + Duration::from_millis(50),
            &mut |message| said.push(message.to_owned()),
        );
        assert_eq!(
            said,
            vec![
                "post-commit timed out before the worker started; no trailer was answered"
                    .to_owned()
            ]
        );
        drop(sent);
    }

    /// Review round 3 (vessa#88), look: the sequence tests drive the
    /// production worker entry (pointer_run), so the production ordering —
    /// Started before the slow reads — is what they pin.
    fn git_at(root: &Path, args: &[&str]) -> String {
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

    /// A repository with one real commit, so the worker's commit-time read
    /// succeeds; returns the root and the commit's id.
    fn temp_repo_with_commit(name: &str) -> (PathBuf, String) {
        let root = temp_repo(name);
        std::fs::write(root.join("f"), "x").unwrap();
        git_at(&root, &["add", "f"]);
        git_at(
            &root,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-q",
                "-m",
                "init",
            ],
        );
        let head = git_at(&root, &["rev-parse", "HEAD"]);
        (root, head)
    }

    /// Review round 4 (vessa#88), look: with a head git cannot read, the
    /// commit-time read fails — Started must still come first, before the
    /// failure notes, so a timeout always knows the trailer count.
    #[test]
    fn started_precedes_the_slow_reads() {
        let (root, _head) = temp_repo_with_commit("started-first");
        let common = root.join(".git");
        // HEAD names no object in this repository, so the commit-time read
        // fails.
        let values = vec![(
            "claude s-1 (1 message, 2026-12-28 12:00 UTC)".to_owned(),
            true,
        )];
        let (sent, received) = std::sync::mpsc::channel();
        pointer_run(&common, HEAD, &values, &sent);
        drop(sent);
        let messages: Vec<PointerProgress> = received.iter().collect();
        assert_eq!(messages.len(), 3, "{messages:?}");
        assert_eq!(messages[0], PointerProgress::Started(1));
        assert!(
            matches!(&messages[1], PointerProgress::Note(note) if note.contains("the commit's time cannot be read")),
            "{messages:?}"
        );
        assert_eq!(messages[2], PointerProgress::Done);
        std::fs::remove_dir_all(&root).ok();
    }

    /// Review round 4 (vessa#88), look: an index failure after a successful
    /// publication says the pointer is written but unindexed — and the file
    /// really is at its content-addressed path. The refs tree is made
    /// read-only, so `update-ref` cannot lock the ref while the store stays
    /// writable.
    #[cfg(unix)]
    #[test]
    fn an_index_failure_says_the_pointer_is_written_but_unindexed() {
        use std::os::unix::fs::PermissionsExt;
        let (root, head) = temp_repo_with_commit("index-fails");
        let common = root.join(".git");
        let refs_vessa = common.join("refs/vessa");
        std::fs::create_dir_all(&refs_vessa).unwrap();
        std::fs::set_permissions(&refs_vessa, std::fs::Permissions::from_mode(0o555)).unwrap();
        // If the platform ignores the permission bits (a privileged
        // container), the precondition does not hold; say so and skip
        // (review round 5, vessa#88).
        if std::fs::write(refs_vessa.join("probe"), b"x").is_ok() {
            let _ = std::fs::remove_file(refs_vessa.join("probe"));
            std::fs::set_permissions(&refs_vessa, std::fs::Permissions::from_mode(0o755)).unwrap();
            eprintln!("an_index_failure_says_the_pointer_is_written_but_unindexed: skipping — the platform ignores permission bits (privileged user)");
            std::fs::remove_dir_all(&root).ok();
            return;
        }
        let values = vec![(
            "claude s-1 (1 message, 2026-12-28 12:00 UTC)".to_owned(),
            true,
        )];
        let notes = pointer_notes(
            &common,
            &head,
            &values,
            "2026-12-28T12:00:00Z",
            "2026-12-28T12:00:01Z",
        );
        std::fs::set_permissions(&refs_vessa, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(
            notes[0].contains("is written but its index ref could not be updated"),
            "the note acknowledges the written file: {notes:?}"
        );
        assert!(
            !notes[0].contains("no pointer written"),
            "the note must not contradict the written file: {notes:?}"
        );
        assert_eq!(
            count_pointer_files(&common),
            1,
            "the pointer file really is at its content-addressed path"
        );
        std::fs::remove_dir_all(&root).ok();
    }
}
