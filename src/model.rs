use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub agent: String,
    pub id: String,
    pub parent: Option<String>,
    pub started_at: Option<String>,
    pub cwd: String,
    pub source: String,
    /// The content digest of the source transcript's bytes **as parsed**:
    /// computed by the reader that parsed the file, so a fact's
    /// `source_sha256` binds to the exact bytes its activity came from, never
    /// to a re-read that raced a growing transcript (CL-02-V review).
    /// `None` for sources read without hashing (a shared store, an export).
    #[serde(skip)]
    pub source_sha256: Option<String>,
    #[serde(skip)]
    pub last_at: Option<chrono::DateTime<chrono::Utc>>,
    pub limitations: Vec<String>,
    pub ohjaa: Vec<serde_json::Value>,
    /// How a Claude session was started, as its transcript says: `cli` for
    /// an interactive session, `sdk-cli` for `claude -p`. Null when unknown.
    #[serde(default)]
    pub entrypoint: Option<String>,
    /// Which Codex front end started a session (`session_meta.originator`):
    /// `codex-tui`, or `codex_exec` for `codex exec`. Null when unknown.
    #[serde(default)]
    pub originator: Option<String>,
    /// The git branch the transcript first records: Claude Code's
    /// `gitBranch`, Codex's `session_meta.payload.git.branch`. None when it
    /// records none. Only `share` uses it, so no export carries it.
    #[serde(skip)]
    pub branch: Option<String>,
    /// The files and folders its structured tool calls name, made absolute
    /// against the folder the session recorded at that point. Only `share`
    /// uses them, to decide which repository a session touched; no output
    /// carries them.
    #[serde(skip)]
    pub touched: std::collections::BTreeSet<std::path::PathBuf>,
    /// Subagents a Claude transcript says it launched. Checked against the
    /// transcripts read.
    #[serde(skip)]
    pub launched: Vec<Launch>,
    /// The session a Codex subagent counts to: the root its `session_meta`
    /// names. None for every other session.
    #[serde(skip)]
    pub root: Option<String>,
    /// Another agent started it: a Claude sidechain, or a Codex session
    /// whose `source` names a subagent. Its user turns are that agent's
    /// prompts, not a person's.
    #[serde(skip)]
    pub subagent: bool,
    /// A Claude transcript some of whose records say they are a sidechain
    /// and some that they are not: read as a subagent's, though it may be
    /// its session's own.
    #[serde(skip)]
    pub partly_sidechain: bool,
}

/// A Claude launch record: the tool result that says a subagent started.
#[derive(Debug, Clone)]
pub struct Launch {
    /// The subagent's native agent id.
    pub agent: String,
    /// The line that says so.
    pub line: usize,
    /// The record's own `uuid`, and the tool call it answers: what a copy of
    /// the record in another session's transcript carries too.
    pub record: Option<String>,
    pub tool_use: Option<String>,
}

impl Launch {
    /// Whether `other` is this very record, in another transcript: the same
    /// subagent, and the same record id or tool call. Two sessions that each
    /// launch a subagent of one id write two records.
    pub fn same_record(&self, other: &Launch) -> bool {
        self.agent == other.agent
            && ((self.record.is_some() && self.record == other.record)
                || (self.tool_use.is_some() && self.tool_use == other.tool_use))
    }
}

/// What a session's transcript says about itself: one
/// entry of `vessa-session-headers.v1`. Each field is the session's field of
/// the same name in `vessa-sessions.v1`.
#[derive(Debug, Serialize)]
pub struct Header<'a> {
    pub agent: &'a str,
    pub id: &'a str,
    pub parent: Option<&'a str>,
    pub started_at: Option<&'a str>,
    pub cwd: &'a str,
    pub source: &'a str,
    pub entrypoint: Option<&'a str>,
    pub originator: Option<&'a str>,
}

impl Session {
    pub fn header(&self) -> Header<'_> {
        Header {
            agent: &self.agent,
            id: &self.id,
            parent: self.parent.as_deref(),
            started_at: self.started_at.as_deref(),
            cwd: &self.cwd,
            source: &self.source,
            entrypoint: self.entrypoint.as_deref(),
            originator: self.originator.as_deref(),
        }
    }

    /// The marker a Codex subagent's `parent` carries when its source says
    /// it is one but no parent id was found: a said gap, deliberately not
    /// id-shaped, so it can never be mistaken for an identity.
    pub const PARENT_UNAVAILABLE: &str = "parent identity unavailable (subagent source)";

    /// The session a subagent belongs to. Claude Code writes each subagent
    /// to its own transcript under the parent's session id; Vessa names it
    /// `parent/agentId`. A Codex subagent, or another thread a session
    /// spawned, keeps its own thread id and names its root session.
    pub fn subagent_of(&self) -> Option<&str> {
        if self.agent == "codex" {
            return self.root.as_deref();
        }
        // opencode keeps a subagent as a session of its own, whose parent
        // is the session that started it; it counts to the session at the
        // top of that chain. Vibe's unified store is the same shape: a
        // `child-<hex>` session of its own, naming the root its listing
        // entry carries.
        if self.agent == "opencode" || self.agent == "vibe" {
            return self.root.as_deref();
        }
        let parent = self.parent.as_deref()?;
        (self.agent == "claude" && self.id.strip_prefix(parent)?.starts_with('/')).then_some(parent)
    }
}

/// One session with the subagent sessions read with it. A subagent whose
/// session was not read stands alone.
pub struct Family<'a> {
    pub main: &'a Session,
    pub subagents: Vec<&'a Session>,
}

impl Family<'_> {
    pub fn last_at(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        std::iter::once(self.main)
            .chain(self.subagents.iter().copied())
            .filter_map(|s| s.last_at)
            .max()
    }
    pub fn limitations(&self) -> Vec<String> {
        let mut all = self.main.limitations.clone();
        for s in &self.subagents {
            all.extend(
                s.limitations
                    .iter()
                    .map(|l| format!("subagent {}: {l}", s.id)),
            );
        }
        all
    }
}

/// Groups sessions with their subagents, in the order the sessions come.
pub fn families(sessions: &[Session]) -> Vec<Family<'_>> {
    let parents: std::collections::HashSet<_> = sessions
        .iter()
        .filter(|s| s.subagent_of().is_none())
        .map(|s| (s.agent.as_str(), s.id.as_str()))
        .collect();
    let mut families: Vec<Family> = sessions
        .iter()
        .filter(|s| {
            s.subagent_of()
                .is_none_or(|p| !parents.contains(&(s.agent.as_str(), p)))
        })
        .map(|main| Family {
            main,
            subagents: Vec::new(),
        })
        .collect();
    let index: BTreeMap<_, _> = families
        .iter()
        .enumerate()
        .map(|(i, f)| ((f.main.agent.as_str(), f.main.id.as_str()), i))
        .collect();
    for s in sessions {
        if let Some(&i) = s
            .subagent_of()
            .and_then(|p| index.get(&(s.agent.as_str(), p)))
        {
            families[i].subagents.push(s);
        }
    }
    families
}

/// How many sessions these transcripts are, and how many of them are
/// subagents, counted with their session: a subagent
/// read without its session's transcript still counts that session.
pub fn count(sessions: &[Session]) -> (usize, usize) {
    let roots: std::collections::BTreeSet<_> = sessions
        .iter()
        .map(|s| (s.agent.as_str(), s.subagent_of().unwrap_or(&s.id)))
        .collect();
    let subagents = sessions
        .iter()
        .filter(|s| s.subagent_of().is_some())
        .count();
    (roots.len(), subagents)
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Report {
    pub schema: String,
    pub sessions: Vec<Session>,
    pub warnings: Vec<String>,
}

/// One message a person typed into an agent session: a record of
/// `vessa-messages.v1`.
#[derive(Debug, Clone, Serialize)]
pub struct Message {
    pub agent: String,
    /// The native session id; a Claude subagent's is `<session>/<agentId>`.
    pub session: String,
    /// The session it descends from: a Claude subagent's session, a Codex
    /// fork's `forked_from_id`, a pi `parentSession`. Null for none.
    pub parent: Option<String>,
    /// What the words are: `message`, typed into the conversation; `queued`,
    /// typed while the agent worked and handed to it mid-turn; `answer`, a
    /// person's own answer to the agent's question tool; `rejection`, the
    /// reason given for rejecting a tool call; `task`, the task typed into a
    /// launch prompt.
    pub kind: &'static str,
    /// The native id of the record it was read from, where the agent writes
    /// one (Claude `uuid`, pi `id`, Codex `payload.id` in newer versions).
    pub id: Option<String>,
    pub at: Option<String>,
    pub cwd: String,
    pub text: String,
    /// The question an `answer` answers.
    pub question: Option<String>,
    /// The agent turn this message follows in its transcript, bounded.
    pub reply: Option<Reply>,
    pub source: String,
    pub line: usize,
}

/// The agent turn a message follows: its last characters only.
#[derive(Debug, Clone, Serialize)]
pub struct Reply {
    pub text: String,
    /// The reply was longer than `text`.
    pub truncated: bool,
    /// The turn failed (a Claude API error, a Codex error event, a pi error
    /// stop): the message answers a failure, not a reply.
    pub failed: bool,
    pub line: usize,
    /// What was redacted in `text` before it was cut, to be counted where it
    /// is printed.
    #[serde(skip)]
    pub redacted: crate::scrub::Redactions,
}

/// A session whose transcript `vessa messages` read.
#[derive(Debug, Serialize)]
pub struct Conversation {
    pub agent: String,
    pub id: String,
    pub parent: Option<String>,
    /// A Claude subagent, read only for what a person sent it.
    pub subagent: bool,
    pub started_at: Option<String>,
    pub cwd: String,
    pub source: String,
    /// Every prompt in it came from a program (`claude -p`, an Agent SDK,
    /// `codex exec`), so no person is in it.
    pub headless: bool,
    /// Its messages listed.
    pub messages: usize,
    /// Its transcript has limitations, so more may have been said than
    /// `messages` counts.
    #[serde(skip)]
    pub limited: bool,
}

/// What `vessa messages` read, and why each user turn it did not list is
/// not a person's message.
#[derive(Debug, Default, Serialize)]
pub struct Coverage {
    /// Transcripts read for messages, Claude subagents' among them.
    pub transcripts: usize,
    /// Codex subagent transcripts, not read: their user turns are the parent
    /// agent's prompts.
    pub subagent_transcripts: usize,
    /// Transcripts last modified before `since`, not read.
    pub unmodified_transcripts: usize,
    /// User turns read: `human`, `excluded`, `earlier`, `undated` and (with
    /// `until`) `later` sum to it.
    pub user_turns: usize,
    /// Messages listed.
    pub human: usize,
    /// User turns that are no person's message, by rule.
    pub excluded: BTreeMap<&'static str, usize>,
    pub since: Option<String>,
    /// The window's end, inclusive: a commit's time, with `--commit`. Not
    /// written otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
    /// Messages from `since` or before.
    pub earlier: usize,
    /// Messages after `until`; written only with it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub later: Option<usize>,
    /// Messages with no time, which `since` or `until` cannot place.
    pub undated: usize,
    /// Sources Vessa knows of and does not read.
    pub gaps: Vec<String>,
    /// What a transcript leaves unknown, by session.
    pub limitations: Vec<String>,
}
