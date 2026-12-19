# vessa reference

vessa is one Rust binary. It reads the session files coding agents leave on
disk and reports the token usage they recorded. It has no database, no
daemon and no JavaScript. Three commands use the network: `collect` (and a
`digest` that starts one) asks GitHub once, through `gh`, for the open
pull requests of the work's GitHub owners (see [The digest](#the-digest)),
and `share` and `team` push and fetch their own refs through git (see
[Network](#network)). Every other command works offline. It never changes
the files it reads.

Contents:

- [Commands](#commands)
- [Inputs and selection](#inputs-and-selection)
- [Exit codes](#exit-codes)
- [What each agent records](#what-each-agent-records)
- [Subagents](#subagents)
- [opencode](#opencode)
- [Session headers](#session-headers)
- [Status](#status)
- [Commands and changes](#commands-and-changes)
- [Statistics](#statistics)
- [Claude Code status line](#claude-code-status-line)
- [The terminal line](#the-terminal-line)
- [Backup and restore](#backup-and-restore)
- [Imported usage receipts](#imported-usage-receipts)
- [The digest](#the-digest)
- [Usage export](#usage-export)
- [Receipts](#receipts)
- [Linked session records](#linked-session-records)
- [The HTML report](#the-html-report)
- [Messages](#messages)
- [Redaction](#redaction)
- [What counts as a person's message](#what-counts-as-a-persons-message)
- [Commit pointers](#commit-pointers)
- [With a team](#with-a-team)
- [Privacy](#privacy)
- [Limits](#limits)
- [Development](#development)

## Commands

| Command | What it does |
| --- | --- |
| `vessa sessions` | Lists sessions and what could not be read. `--headers` lists headers alone. |
| `vessa usage` | Token categories by session, provider and model. `--by-agent` sums across sessions for each agent and model. |
| `vessa status` | The latest recorded usage of exactly one session. |
| `vessa stats` | Usage by calendar period, in UTC. `--period day\|week\|month\|year`; the default is `month`. |
| `vessa report --output FILE` | Writes a standalone, private HTML report. Refuses to overwrite. |
| `vessa receipt` | Emits one session's usage as an `agent-usage.v1` receipt. |
| `vessa messages` | Lists the messages people typed, each with the agent reply it follows. `--since`, `--raw`, `--commit REV`. |
| `vessa hook install` | Installs `prepare-commit-msg` and `post-commit` for every worktree of this clone. Refuses to replace either hook. See [Commit pointers](#commit-pointers). |
| `vessa hook prepare-commit-msg FILE [SOURCE [SHA]]` | What that hook runs: adds an `Agent-Session` trailer per session. Never stops a commit. |
| `vessa hook post-commit` | Records a local `session.traced` event for each session named in the final commit's trailers. |
| `vessa claude-statusline` | Renders Claude Code's status-line JSON from stdin. |
| `vessa backup` | Copies every kept imported receipt into a directory of your choosing, with a manifest. Restore by importing again. |
| `vessa import` | Keeps a usage receipt from elsewhere (`agent-usage.v1`, exactly as `vessa receipt` writes it) in vessa's own state, one per session, so `usage` and `stats` count sessions that ran on another machine. Strict: only that schema, no money. |
| `vessa line` | What happened, for a person at a terminal's opening: the agent sessions started today (UTC) and their usage, one line. See [The terminal line](#the-terminal-line). |
| `vessa collect` | Gathers what `vessa digest` reads into one snapshot: the last seven days' sessions, their usage, and the sources' warnings; their repositories, judged by `git` and `sykli`; the proposals waiting in ohjaa; and the open pull requests of the repositories' GitHub owners, asked of GitHub through `gh`. |
| `vessa digest` | What happened since the last digest (`--since` asks instead), from that snapshot: a line per session, who is live, gaps said as gaps. See [The digest](#the-digest). |
| `vessa share` | Shares your usage in this repository with its team: one record (your git name and email; per session its id, its subagents' ids, times, branch, provider and model names, token counts and limitation kinds), committed under `refs/vessa/usage/` and pushed. `--dry-run`, `--no-push`, `--remote`. |
| `vessa team` | What the team shared: each person's latest share, and a team total. `--by agent\|model\|week\|branch`, `--no-fetch`, `--remote`. |

Every command accepts these options:

| Option | Meaning |
| --- | --- |
| `--input PATH` | A file or directory to read. Repeatable. |
| `--agent NAME` | Only this agent: `claude`, `codex`, `pi` or `opencode`. |
| `--session ID` | Only this session, by the id the agent gave it. |
| `--json` | Print JSON, where the command has a JSON form. |
| `--watch SECONDS` | Refresh in the foreground, for `status`, `usage` and `stats`. Ctrl-C stops it. |
| `--samples N` | Stop after N refreshes. Requires `--watch`. |

With `--watch` and `--json`, each refresh is a separate JSON document.

## Inputs and selection

Without `--input`, vessa reads the default folders of the agents:

- `~/.claude/projects` (Claude Code)
- `~/.codex/sessions` (Codex)
- `~/.pi/agent/sessions` (pi)
- `$XDG_DATA_HOME/opencode/opencode.db`, else
  `~/.local/share/opencode/opencode.db` (opencode)

A default folder that does not exist means that agent is not installed. That
is not a gap. With `--agent`, a missing folder for the agent asked for is a
warning (`codex: not installed here`), because what was asked for cannot be
read.

`--input` accepts:

- a `.jsonl` transcript of Claude Code, Codex or pi;
- a directory, which is searched for `.jsonl` transcripts and for files
  named `opencode.db`;
- an opencode store: a SQLite database, or a file ending in `.db`;
- an `ohjaa-sessions.v1` JSON export, given as a file (see
  [Linked session records](#linked-session-records)). A directory search
  does not pick up `.json` files, so an agent's own metadata is not mistaken
  for a usage source.

Pass explicit paths when an agent's folder is somewhere else, or to read a
bounded selection. A transcript given with `--input` brings its `subagents/`
directory along. Each file is read once per run, by its canonical path. A
symbolic link is not followed: give its real path.

`--agent` and `--session` filter the result. `--session` takes the agent's
own session id.

Missing paths, malformed records and unsupported formats are reported. They
are never counted as zero.

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | The command ran and its evidence is complete as far as vessa can tell. |
| 1 | The command failed. |
| 2 | `import` only: a receipt file was refused, said on stderr; the other files given were still kept. |
| 4 | The evidence is partial: a source warning or a session limitation. Each is printed to stderr, and the last line counts them. `collect` and `digest` also exit 4 for the gaps [The digest](#the-digest) lists (the work, proposals, GitHub), and `digest` when nothing was collected yet. |

Use the printed limitations to judge coverage.

## What each agent records

Agent, model and provider are separate fields. Input excludes cached input.
Output includes reasoning tokens where the agent includes them, so vessa
never adds reasoning a second time. A token category the agent did not
record stays `null`.

vessa has no spending features. It does not read, calculate or show prices,
rate cards, currency estimates, credits or billing fields. Cost fields in
transcripts and in linked session records are ignored.

**Claude Code.** Claude Code writes one line per content block, so a request
appears on several lines. vessa counts each request id once. In subagent
transcripts the output count grows across the lines of one request; when
everything else agrees, vessa keeps the largest snapshot and cites its line.
Snapshots that disagree in any other way (input or cache counts, model) are
flagged, the first is kept, and the result is partial.

Claude Code transcripts never name a provider. vessa reads it from the
response ids: `msg_01…` or a `req_…` request id is `anthropic`,
`msg_bdrk_…` is `bedrock`, `msg_vrtx_…` is `vertex`, and anything else is
`unknown`. A model name proves nothing about who served the request.

Claude Code also writes `<synthetic>` assistant messages with zero usage
where a request failed or was refused. They are not requests. Each session
counts them in `synthetic_records`, and they are neither usage nor a
conflict. A session whose only answers were synthetic recorded no usage, so
it is not unknown. A synthetic message that reports usage is read as usage.

**Codex.** Codex writes cumulative counters. vessa takes the difference
between them, ignores repeated totals, and assigns each difference to the
model in use at that point. A counter that resets is flagged and becomes a
new baseline; vessa never invents negative usage. The provider is the
session's `model_provider`, else `openai`. Cache writes come from
`cache_write_input_tokens`. vessa assumes they are part of the inclusive
input count, as cached reads are. A non-zero value is reported as a session
limitation (exit 4), because that assumption is not confirmed. A counter
without the field records zero cache writes.

**pi.** vessa reads assistant, compaction, branch-summary and standalone
usage entries. An entry id copied across forks is counted once, with parent
sessions processed first when they are available.

**opencode.** vessa reads assistant and compaction responses from opencode's
store (see [opencode](#opencode)). opencode's output count leaves reasoning
out, so vessa adds it once.

## Subagents

A subagent's usage belongs to its session. The rules are the same for every
agent that has subagents:

- `--session ID` selects the session and its subagents. A subagent's own id
  selects it alone.
- A session whose main transcript was not read is not found, even when its
  subagents were.
- `status` and `receipt` total the session with its subagents.
- `stats` counts sessions, not transcripts. A subagent's usage counts toward
  its session, and subagents are counted apart.
- A request is counted once, however many transcripts hold it.

### Claude Code

Claude Code writes each subagent to its own transcript, in
`<session>/subagents/agent-<id>.jsonl` beside the session's own. vessa names
a subagent `<session>/<agentId>`, with the session as its `parent`.

- A main transcript in which some records say they are a sidechain and
  others say they are not is read as a subagent's, and the error says so.
- A subagent whose requests its session already holds adds nothing, and is
  not unknown. `status` says how many requests it shares.
- A subagent with requests that an unrelated session also holds is partial.
  Those requests are counted once, with that other session, and the
  subagent's own session leaves them out.
- A transcript that says it launched a subagent whose transcript was not
  read is partial (exit 4). That usage is unknown, not zero.
- A launch record can be a copy of another session's. Only the record proves
  it: when another session's transcripts hold the same record (its `uuid`,
  or the tool call it answers) and the subagent it names was read as that
  session's, the subagent ran there and nothing is missing here. The
  transcript then holds that session's history, so the session it copies is
  counted first and the shared requests belong to the original.
- A subagent with the same id in another session proves nothing. Nor does
  the same record held by sessions none of which, or several of which, read
  the subagent. Those launches stay partial, and the limitation names the
  other sessions that hold the record.

### Codex

Codex writes each subagent, and each other thread a session spawns (such as
a review), to its own transcript under its own thread id. Its `session_meta`
says it is a subagent (`source.subagent`) and names the session at its root
(`session_id`). Where only the thread it came from is named
(`parent_thread_id` or `forked_from_id`), vessa follows the threads it read
up to the root. A lineage that loops has no root: each thread in it stands
alone, with a limitation. A thread whose `session_meta` names no other
session stands alone.

### opencode

A session with a `parent_id` is a subagent. It counts toward the session at
the top of its chain. A chain that loops has no top: each session in it
stands alone, with a limitation.

## opencode

opencode keeps every session in one SQLite database. vessa has no SQLite
dependency. It reads the store with the `sqlite3` command (3.33 or newer,
for `-json`), read-only and with `-init /dev/null`, so a personal
`~/.sqliterc` cannot change what it prints. vessa keeps nothing from it.

A store is one of:

- a file given with `--input` that is a SQLite database or ends in `.db`;
- a file named `opencode.db` in a folder given with `--input`;
- the default store, which is read unless `--agent` asks for another agent.

An `XDG_DATA_HOME` that is empty or relative is ignored, as the XDG
specification says.

vessa reads the `session_v2` and `session_message` tables. A store in any
other layout (a missing table or column, or a file that is not a SQLite
database) is a source warning, never an empty store. So is a store when
`sqlite3` is not on `PATH` or cannot print JSON. Sessions held only in a
`session` table are a warning and are not read.

- **Sessions.** A session is a row of `session_v2`: its `id`, its
  `directory` as `cwd`, and its creation time as `started_at`. `source` is
  the store. A message's `seq` stands for its line. Warnings about one
  session's messages name the session, since every session counts from 0.
- **Usage.** Each `assistant` message, and each `compaction` (the summary
  opencode asks a model for), that records tokens is one request, under its
  message id. opencode counts reasoning apart from output; vessa counts it
  as output. Input is uncached, as opencode keeps it. A response that
  records no tokens at all, such as an error before any, is not a request.
  It is counted in `synthetic_records`. opencode's `cost` is not read.
- **Forks.** A session with a `fork_session_id` is a fork, and that session
  is its `parent`. opencode copies the messages of the original into the
  fork, each under a new id but with its `seq`, creation time and data. A
  message of the fork whose original holds one at the same `seq`, created at
  the same time, is a copy. A copied response counts under the id of the one
  it copies, so it is counted once, with the original. A copied message of a
  person's is `inherited`. A fork whose original is not in the store says
  that the messages it copied are listed nowhere.
- **Messages.** Only `user` messages can be a person's. opencode keeps what
  its harness adds (instruction files, background shell results, restarts,
  instruction updates) as `synthetic` and `system` messages, which are not
  turns. An agent reply is the text blocks of an `assistant` message. One
  that ended in an error is `failed`, and its error message stands for its
  text when it has none.
- **Messages in subagent sessions.** A person can type into a subagent
  session, so it is read. There, a `user` message is the prompt an agent
  wrote (`subagent`) when it opens with "You are a subagent spawned by
  another session.", or when it has neither `files` nor `agents`: opencode's
  prompt box sends both with whatever a person types, and its subagent tool
  sends neither. A migrated message keeps those fields only when they are
  not empty, so in a migrated subagent session what a person typed may count
  as a prompt.
- **`--since`.** A session whose newest message is not after the given time
  is counted in `unmodified_transcripts` and not read.

## Session headers

`vessa sessions --headers` lists each session's header alone: what its
transcript says about itself, without its usage. It reads a transcript only
until its header is known, so it is fast and uses little memory on a large
archive. With `--json` it emits `vessa-session-headers.v1`:

```json
{
  "schema": "vessa-session-headers.v1",
  "sessions": [
    {
      "agent": "claude",
      "cwd": "/demo/widget",
      "entrypoint": "cli",
      "id": "claude-demo/subagent-demo",
      "originator": null,
      "parent": "claude-demo",
      "source": "/path/to/claude-demo/subagents/agent-subagent-demo.jsonl",
      "started_at": "2026-09-30T09:10:00Z"
    }
  ],
  "warnings": []
}
```

- `agent` is `claude`, `codex`, `pi` or `opencode`. `id` is the agent's own
  session id; a Claude Code subagent is `<session>/<agentId>`.
- `parent` is the session it descends from: a Claude Code subagent's
  session, a Codex fork's `forked_from_id`, a pi `parentSession`, an
  opencode fork's origin. Null for none.
- `started_at` (RFC 3339) and `cwd` come from the header, else from the
  first record that has them. Unknown is null and `""`.
- `source` is the transcript read. Of copies of one session, it is the first
  path.
- `entrypoint` (Claude Code: `cli`, or `sdk-cli` for `claude -p`) and
  `originator` (Codex: `codex-tui`, or `codex_exec` for `codex exec`) say
  how a session was started. They are null when unknown and for other
  agents.

Each field equals the session's field of the same name in `vessa-usage.v2`.
The list holds the same sessions in the same order, with the same warnings.
`--agent` and `--session` select as they do for `sessions`.

Each fact is taken from the first record that states it. A transcript that
never states one, such as a Claude Code session that never names its
`entrypoint`, is read to its end.

The header reader relies on how the agents write. Each opens its transcripts
with its header, none holds another agent's records, and Claude Code marks
every record of a transcript alike as a sidechain or not. Where a file
breaks those habits, or is damaged past its header, the two listings differ:

- A Claude Code transcript that says it is not a sidechain, then that it is
  one: the full listing makes it a subagent of itself (`<id>/<agentId>`,
  with `<id>` as `parent`). Headers list the session itself, with no parent.
- A file that holds records of two agents: the full listing takes the higher
  ranked header (Codex, then pi, then Claude Code). Headers take the first
  in the file that names its session.
- Malformed records after the header, including invalid UTF-8: the full
  listing keeps the valid records and reports the damaged lines as
  limitations. Headers list the session without limitations, since they
  never read that far.

Both listings keep the first copy's header when copies are merged. No usage
is read, so headers carry no limitations, and exit 4 means only a source
warning: a transcript that could not be read.

## Status

`vessa status` shows the latest recorded usage of exactly one session. It
requires `--input` or `--session` and never picks the most recently modified
file. It prints the time of the last usage record, so an old transcript is
not mistaken for a live one.

Status totals the session with its subagents, says how many it included,
and shows each one. `status --json` emits `vessa-status.v2`:

- `agent`, `session_id`, and `last_recorded_at`: the time of the latest
  usage record of the session or its subagents.
- `entries`: the session's deduplicated usage with its subagents', by
  provider and model.
- `main_entries`: the main transcript's own usage.
- `subagents`: each subagent's `id`, `source`, `last_recorded_at` and own
  `entries`. Empty for none, and then `entries` equals `main_entries`.
- `insights`: the main transcript's command windows (see below).
- `limitations`: the session's, then each subagent's, named.
- `warnings`.

## Commands and changes

Status, the HTML report and usage JSON show usage by command and by change.

A command is a recorded user message and the usage up to the next user
message. Message bodies, tool arguments and tool output are not kept.
Context that a harness injects can also appear as a user message. Each
command shows its token usage, tool counts and the time elapsed through its
latest usage record. Where that time is unknown, vessa says why: no usage
was recorded in the command, the command or its usage records have no
timestamp, or its last usage record is timestamped before it.

The first request's usage is shown separately and is still included in
totals. Logs do not separate the tokens used by starting context from that
request's generation.

A change is an explicitly successful `apply_patch`, `Edit`, `Write`,
`MultiEdit`, `edit` or `write` call. Its window starts after the previous
successful edit result, or at the start of the command, and ends at its own
result. These windows are part of the command totals. They are not extra
usage, and they do not say what caused the usage. Edits made inside shell
commands or orchestration tools are not measured. A change is a recorded
operation, not a verified diff or commit.

```sh
vessa status --input examples/work.jsonl
```

## Statistics

`vessa stats --period day|week|month|year` groups usage records by their own
timestamp, agent and model. Calendar periods are UTC, and weeks use ISO week
years. A session that crosses a period boundary appears in both periods,
with only that period's usage. Records with a missing or invalid timestamp
go in an `undated` group. Each group shows token totals and the number of
usage records. Unknown token categories stay null. With `--json` it emits
`vessa-statistics.v2`. The HTML report includes all four periods.

A default scan covers the transcript files on this machine, not every
account or device.

## Claude Code status line

Claude Code can call vessa for its status line. In
`~/.claude/settings.json`:

```json
{"statusLine":{"type":"command","command":"vessa claude-statusline"}}
```

vessa reads Claude Code's session identity and the last API call's input,
output, cache-read and cache-write token counts from stdin. These are not
cumulative session counts. A count that is absent, negative or of the wrong
type stays unknown. Invalid JSON shows every field as unknown. The status
line always prints and exits 0. It makes no model calls and shows no
spending, budgets, quotas or limits. Keep any existing status-line
customization when you add this. See the
[Claude Code status-line contract](https://code.claude.com/docs/en/statusline).

## Backup and restore

```sh
vessa backup --to ~/somewhere-safe
```

The one part of vessa's state that cannot be re-read from anywhere is
the imported receipts: everything else — cursors, the line log — the tools
rebuild. `vessa backup --to DIR` copies every kept receipt into a directory
of your choosing with a `vessa-backup.v1` manifest; run it whenever you
import. Restoring is importing again: `vessa import --file DIR/<name>.json`
per file, exactly as the first time. Point it at whatever backup you keep;
vessa starts no daemon and mounts nothing. `backup` exits 0 when it has
written the copy and its manifest, and 1 when the directory cannot be
made or written.

## Imported usage receipts

```sh
vessa receipt --session ID --json > receipt.json   # on the other machine
vessa import --file receipt.json                    # kept, one per session
```

A receipt is an `agent-usage.v1` document exactly as `vessa receipt` writes
it. The import is strict, as an import of an assertion must be: only that
schema, only the fields that schema has, and no field of money — prices,
credits, billing are out for good, so a receipt that carries one is refused
whole, never stripped and counted. An import never changes the file it
reads; the receipt is kept in vessa's own state, one file per session
(`$XDG_STATE_HOME/vessa/imported/`), so a session is never counted twice
however often its receipt is imported: the same bytes again are said to be
kept already, different bytes replace what was there, and are said to.
Remove one by deleting its file.

What is kept is counted by `vessa usage` and `vessa stats`, placed at the
receipt's observation time, alongside the native sessions. A receipt whose
session is also read from its transcript here is skipped by those commands
and said so, so nothing is counted twice. A receipt carries its own
limitations, so a count that includes one is usually partial (exit 4) with
the numbers still there. A kept file that no longer passes the import"s
check is a session with a limitation, never a silent gap.

## The terminal line

```sh
vessa line              # at a terminal's opening: once a day or when it changes
vessa line --always     # print it now, whatever the cursor says
vessa line --json       # the vessa-line.v1 record, and nothing is kept
```

"Today" is the UTC day, and a session counts on the day it started: one
started yesterday and still working today is not in today's line (`vessa
stats --period day` counts usage by the day it was recorded).

The human view ohjaa once kept (its `line`, `digest` and `collect`) moved
here with ohjaa's 0.9.0 cut; this is its first piece, built only from what
vessa owns: the sessions the agents left on this machine and the usage they
recorded. It reads the same folders every command reads (`--input` names
others), and of vessa's own state its cursor and the last snapshot `collect`
wrote (for what waits), and nothing else: no git, no network, no other
tool's state. It starts nothing. Of those folders it reads only the
transcripts and opencode stores written to since the UTC day began, by their
files' times (a store by its `-wal` log too), as `messages --since` places
transcripts: one last written before holds no session started today, so it
is neither read nor a gap. What cannot be listed or looked at still is one.
Given a file of linked session records, which names sessions of any day, it
reads everything. It also reads everything, as every other command does,
when one of two signs says older transcripts decide how a session of the day
counts: usage dated before the day (a copy of older history, which counts
with the session it came from), or a session id an older transcript holds
too (a session resumed into a new file, which counts on the day it started;
their headers alone tell it). A copy an agent stamps with the day's own time
shows neither sign, and counts as the day's. A terminal opens without
waiting for every session the machine ever kept to be read.

A line is for a person. It prints only when stdout is a terminal and no
agent session's marker is in the environment (an agent's shell reads
`~/.zshrc` too), once a day or when what it says changes. `--always` prints
now, whatever the cursor and stdout say, and counts as shown; an agent's
shell never sees it, either way: in an agent's shell `line` prints
nothing, `--json` included, and exits 0. A line always exits 0: a
terminal that cannot say what happened still opens.

What could not be read is part of the line (`; not all read: 1 source
warning`), said as that, never an all-clear over a gap. A day with no
sessions says so. Token totals follow the rule every total follows here:
an entry that lacks a category makes the category unknown, not zero.

What was shown is kept under `$XDG_STATE_HOME/vessa/` (or
`~/.local/state/vessa/`): the cursor in `line.json`
(`vessa-line-cursor.v1`) and one record per shown line in `line-log.jsonl`.
`--json` inspects and keeps nothing.

To show it as a terminal opens, add to `~/.zshrc`:

```sh
command -v vessa >/dev/null && vessa line
```

## The digest

The digest also names the work: the repositories the snapshot's sessions
ran in, each judged by this machine's sykli, and counts what waits for the
person (`waiting for you: 3 proposal files in ohjaa`). The repositories come
from where the last seven days' sessions ran: their working directories,
resolved to their clones at collect time. The worktrees of one clone are
one repository, one row, named by the folder that holds its `.git` (its main worktree's;
a clone with none is named by its common git folder, less `.git`), and
asked about in its main worktree whenever that is a checkout, wherever
the sessions ran, so receipts kept in it count (one `git rev-parse
--is-inside-work-tree` there when no session ran in it); else in the first
worktree a session ran in. git that cannot answer there (dubious
ownership, no answer in time) leaves the clone not judged, a gap: never a
quiet fall back to another worktree.

Each row of `the work` is the remote's default branch as the clone last
fetched it, as sykli names both (`vessa  origin/main 1a2b3c4 proven`), and
the proof of the commit it points to: `sykli status --json` names the
branch and its commit, and `sykli status --commit <commit> --contract
sykli.json --json` judges that commit (`proven`, `failed`, `none`,
`pending` or `conflict`) by the `sykli.json` the commit itself carries,
whatever the worktree sykli runs in holds. vessa judges only `sykli.json`
contracts. It is
not this clone's own branch of that name, which may be far behind. Nothing
is fetched: a clone not fetched lately shows an older commit. An answer
for another commit than the tip, or a verdict other than those five, is
one vessa cannot read. vessa also looks for a `sykli.rs` at the tip (one
`git ls-tree`): a tip with both contracts is gated by `sykli.rs`, so a
verdict by its `sykli.json` is a gap (`not judged (both contracts
present; sykli's gate uses sykli.rs)`). Where sykli says with exit 2 that
the tip has no `sykli.json`, in its own words of that commit (`commit
<hex> has no sykli.json`, the hex the tip's id or a prefix of at least 7
of it; any other wording is a gap), a tip with `sykli.rs` has a contract
vessa does not judge, a gap (`not judged (its contract is sykli.rs, which
vessa does not judge)`); a tip with neither has no contract, the proof is
`unknown` and sykli's reason is shown:
`… unknown (sykli: commit 1a2b3c4d5e6f has no sykli.json)`; a `conflict`
shows sykli's word for it; and where sykli names no default branch, the
row says `default branch unknown` with sykli's warning (sykli writes
`base` as null then; an answer with no `base` at all is one vessa cannot
read). Those are facts, not gaps. Every other exit 2 (sykli could not read the repository, its
receipts or its runs) is missing evidence, and so is a verdict beside runs
sykli lists as unreadable (`unreadable_runs`), and sykli that cannot
run, does not answer in time, fails otherwise, or answers what vessa
cannot read: a gap, `not judged (why)` with sykli's words, counted in
`not all read` and exit 4. With `--json`, each of `repos` has
`name`, `root` (the worktree sykli was asked in), `remote`, `branch`,
`commit`, `proof`, `reason` (sykli's), `ahead` and `behind` (this clone's
own branch of that name against it, null when it has none) and `warning`
(the gap). The line carries what waits too: a fresh snapshot appends
`· 3 waiting for you (vessa digest)` to the terminal line, so the terminal
opening is where the person learns there is something to decide. When not
every proposal file could be read, the count of what was read is a floor:
`· at least 3 waiting for you (vessa digest)`, or `· what waits for you is
not all read (vessa digest)` when none was. With `--json`, `waiting` is
always a number, the count of what was read, and `waiting_unread` says why
it is a floor (null when everything was read).

```sh
vessa collect               # gather the snapshot now, and say what it read
vessa digest                # what happened since the last digest
vessa digest --since 7d     # a question; the cursor does not move
vessa digest --json         # the vessa-digest.v1 record, nothing kept
```

`collect` writes one snapshot, `$XDG_STATE_HOME/vessa/collected.json`
(`vessa-collected.v2`): every session of the last seven days with its
subagents, its summed usage (an entry lacking a category makes the
category unknown, never zero) and the last time a record names, plus the
sources' warnings and how many sessions no record places in time. One
collect runs at a time, under `collect.lock`; a lock whose holder died is
taken over. Besides the folders every command reads, it runs `git
rev-parse --show-toplevel --git-common-dir` once per folder those sessions
ran in, `sykli status --json` and `sykli status --commit <commit>
--contract sykli.json --json` once per repository found (and, as said
above, one `git ls-tree` and at most one `git rev-parse` more per
repository), and counts the proposal files waiting in
ohjaa's state, the ones `ohjaa review --list` takes up: the `.md` files
directly in `$XDG_STATE_HOME/ohjaa/proposals/mine/` and `machine/`, and
in each repository's folder under `repo/` (`~/.local/state` when
`XDG_STATE_HOME` is not set, as ohjaa finds it). A folder that is not
there holds none, as ohjaa reads it. A folder or an entry that cannot be
read is said, and the rest are still counted: the count is then a floor
(`waiting for you: at least 3 proposal files in ohjaa …; not all read:
why`), a gap. vessa does not
read ohjaa's format, so each file counts: one ohjaa cannot read as a
proposal waits on a person too, to fix it, and `ohjaa review --list` says
which. Proposed nodes already inside a knowledge scope are ohjaa's to
list. A snapshot an older vessa wrote (`vessa-collected.v1`) followed
other rules and is not read: a digest collects anew, and `--no-collect`
says nothing was collected. Its one network use is one `gh api
search/issues` (open pull requests) for the GitHub owners of those repositories, read from
each clone's `origin` by `git remote get-url origin` (one per repository;
it applies `insteadOf` aliases, as a fetch does). Every program it asks gets 30 s; one that does not answer in
time is stopped and said. git that cannot run, or fails in a folder for
another reason than "not a git repository", leaves that work, and so its
owner, unknown (`the work: unknown (why)`), a gap. Exit codes: 0 all read;
4 partial, said on stderr with each reason: a session read only in part
(its limitations, as `vessa sessions` names them) or not placed in time, a
source warning, a repository sykli could not judge (sykli could not run,
did not answer in time, exited other than 0, exited 2 for any reason but a
commit with no `sykli.json`, judged a tip that carries `sykli.rs`,
listed runs it could not read, answered for another commit, gave a
verdict it does not document, or answered what vessa cannot read; a
commit with neither `sykli.json` nor `sykli.rs` is shown with sykli's
reason, not a gap), proposal files not all read, or GitHub not read; 1
the
snapshot could not be written.

`now on GitHub` is what the team is doing, on any machine: the open pull
requests of the work's owners as GitHub said at collect time, latest change
first — how long ago, `repository#number` (`owner/repository#number` when
more than one owner was asked), author, `draft` when it is one, title — 20
of them, the rest counted. A collect asks for one page of 100 and waits 30 s;
GitHub's `total_count` says how many more there are (`and N more`), and
its `incomplete_results`, or a page listing fewer than the count allows,
that the list was cut short, which is a gap; then the rest is `and at
least N more`. GitHub searches only what the `gh` login may see: "none
open" holds for that login's view, not for repositories it cannot read.
When gh is missing, fails, does not answer in time, or answers what vessa
cannot read (every field must be there, none is defaulted), or a clone's
origin cannot be read for its owner, the digest says so under `now on
GitHub` and counts it as a gap; it never says none are open unless GitHub
said so. With `--json`, `now` holds `owners`,
`pull_requests` (`repository` as `owner/name`, `number`, `author`, `draft`,
`title`, `updated_at`, `url`), `more`, `total` (GitHub's count) and
`warning`. `owners` is empty when
no repository of the work has its origin on GitHub (then nothing is asked
and the digest says nothing of it); `now` is null only in a snapshot
written by a vessa that did not ask, which is a gap.

Tokens are shown as recorded, in four categories: uncached input (`in`),
`cache read`, `cache write` and output (`out`), with the session's
subagents. A category that a record of the session lacks is `unknown`,
and so is any total that includes it; it is never zero. With `--json`,
each session and each `by_agent` entry carries `input_tokens`,
`cache_read_tokens`, `cache_write_tokens` and `output_tokens`, null when
unknown. Tokens only: no prices or costs.

`digest` shows what happened since the last digest (or the last 24 h the
first time): one line per session — when, the agent, the folder it worked
in, its tokens — a day at a time, then by-agent totals, who is live on
this machine (a record within the last 30 minutes), the team's open work
(`now on GitHub`, below), and the gaps said as gaps. A snapshot
older than five minutes is collected first: the digest starts a collect
and waits at most 10 s, then shows the snapshot it has while the collect
goes on in the background (a collect over many repositories takes longer
than that, so the digest then shows the older snapshot, and says how old
it is). A collect that ends without a new snapshot (another collect holds
its lock, or the sessions could not be read) is said as that, and the
digest stops waiting for it; one that could not be started is said with
why. With `--json`, `collected_at` is the snapshot's time,
`snapshot_age_seconds` its age when the digest shows it (below zero only
when the clock went back), `collect_pending` is true only while a collect
the digest started is still running when it stops waiting, and
`collect_unfinished` says what became of a collect it started that gave
no new snapshot (still running, ended without one, or could not start;
null otherwise). The last two are also in the `"collected": false`
record. A refresh that ended without a snapshot or could not start is a
gap (exit 4, `not all read: no fresh snapshot`); one still running is
not, and the snapshot's own gaps decide the exit. The cursor
(`vessa/digest.json`, `vessa-digest-cursor.v1`) moves only when a person
at a terminal catches up — `--since` answers a question, and an agent's
shell moves nothing. Exit codes: 0 all read; 4 partial — what collect
counts as partial, with the sessions read only in part taken from the
digest's window — a refresh that failed, or nothing collected yet. `not all read:` says each gap
and where to look: `vessa sessions` for the sessions, the work section for
the repositories.

## Usage export

```sh
vessa usage --input /path/to/session.jsonl --json > usage.private.json
```

`usage --json` and `sessions --json` emit `vessa-usage.v2`: `sessions` and
`warnings`. Consumers must check the schema.

Each session has:

- `agent` and the agent's own `id`, its source, lineage and limitations;
- `usage`: one record per request, with its source, line, time and token
  `entry`;
- `totals`: calculated by vessa from the deduplicated records, grouped by
  provider and model. Unknown categories stay null;
- `synthetic_records`: a Claude Code session's `<synthetic>` messages, and
  an opencode session's responses that recorded no tokens. It is 0 for
  other agents;
- `subagents`: the ids of its subagents;
- `totals_with_subagents`: the session summed with its subagents. This is
  the total to show for one session;
- `ohjaa`: linked session records, when an export was given (see
  [Linked session records](#linked-session-records)).

`totals` is each transcript's own, so summing it across sessions counts
every request once. Without subagents, `subagents` is empty and the two
totals are equal. Subagents are also sessions of their own in the export.

`usage --by-agent --json` is an aggregate view, not this format.

A consumer joins by agent and session id only, never by directory or time.
Whole-session usage does not show what a particular conversation pattern
used. Incomplete source coverage stays visible in the export and in the exit
code.

Usage exports, receipts and reports carry no message text. What they print
of other words is scrubbed of secrets by the rules under
[Redaction](#redaction): warnings, limitations, linked session records, and
the provider and model names in usage records. stderr says how many tokens
were redacted, when any were. An error printed on stderr is scrubbed too, by
every command except `messages --raw`.

## Receipts

```sh
vessa receipt --input /path/to/session.jsonl > receipt.json
```

`vessa receipt` requires exactly one session and emits an `agent-usage.v1`
document: `agent`, `session_id`, `source`, `observed_at_ms`, `complete`,
`limitations` and `entries` by provider and model. It carries token fields
only.

A receipt totals the session with its subagents. `agent-usage.v1` has no
field for subagents, so the receipt names them in `limitations`: how many,
and each by id up to ten. Past ten it names the first ten in id order and
counts the rest, which `vessa status --session ID` lists.

## Linked session records

`--input` also accepts an `ohjaa-sessions.v1` JSON export: a list of session
records, each of which can carry `agent-usage.v1` receipts. vessa attaches a
record to a session only when one of the record's receipts names that
session's agent and id. Directory and time never establish a link.

- A linked record appears in the session's `ohjaa` field in usage JSON, and
  beside the session in the HTML report.
- A record that names no session vessa read is reported as a warning.
- A session the export says it could not read is reported as a warning.
- Receipt totals and transcript totals are never added together.
- An export holds no conversation content, and `messages` does not read one.

```sh
vessa report --input /path/to/session.jsonl --input /path/to/export.json --output work.html
```

## The HTML report

`vessa report --output FILE` writes one standalone HTML file. It needs no
server and has no frontend dependencies. Links, disclosure controls and the
browser's Find provide navigation.

- The header, and the `report:` line the command prints, count sessions as
  `stats` does, with subagents apart.
- The report shows usage-record counts and groups sessions with their
  subagents. Expand a command to see its token categories, its tool, failure
  and edit counts, and its source location.
- It includes statistics for all four calendar periods.
- No prompt text is kept to label commands.
- It ends with general advice on reducing repeated work. It does not
  measure savings: a linked session record proves association, not that
  anything saved tokens.
- All source content shown is escaped, and a Content Security Policy blocks
  executable content.
- A new report is written with mode 0600 on Unix. An existing path is never
  overwritten.

A report holds private usage data. `reports/` and `*.private.json` are
ignored by Git in this repository.

## Messages

`vessa messages` lists what people wrote in their agent sessions, each
message with the agent reply it follows. It reads Claude Code, Codex, pi and
opencode sessions with the same discovery as the other commands. It keeps
nothing: no cache, no database. Text goes only to stdout.

```sh
vessa messages --since 7d
vessa messages --since 2026-10-01 --agent codex --json
vessa messages --session ID --json
vessa messages --commit HEAD
```

`--since` takes RFC 3339, a UTC date (`YYYY-MM-DD`) or an age (`7d`, `12h`).
The boundary is exclusive: only messages after that time are listed. A
reader can pass the time of the last message it handled and not get that
message again. `--agent` and `--session` select as elsewhere; a Claude Code
subagent's own id selects it alone. `--commit REV` selects the sessions a
commit's `Agent-Session` trailers name, in that commit's window (see
[Commit pointers](#commit-pointers)).

With `--json` it emits `vessa-messages.v1`: one JSON document with one
message per line. Each message is written as soon as its transcript is read,
so memory holds one transcript at a time.

```json
{"schema":"vessa-messages.v1","messages":[
{"agent":"claude","session":"claude-demo","parent":null,"kind":"message","id":"u2","at":"2026-09-30T09:02:00Z","cwd":"/demo/widget","text":"I already told you to run the local checks.","question":null,"reply":{"text":"The implementation is ready.","truncated":false,"failed":false,"line":3},"source":"/path/to/claude-demo.jsonl","line":4}
],
"sessions":[{"agent":"claude","id":"claude-demo","parent":null,"subagent":false,"started_at":"2026-09-30T09:00:00Z","cwd":"/demo/widget","source":"/path/to/claude-demo.jsonl","headless":false,"messages":3}],
"coverage":{"transcripts":1,"subagent_transcripts":0,"unmodified_transcripts":0,"user_turns":3,"human":3,"excluded":{},"since":null,"earlier":0,"undated":0,"gaps":[],"limitations":[]},
"warnings":[],
"redacted":0,
"redacted_by_rule":{}}
```

**A message** has:

- `agent` and `session` (a Claude Code subagent's is `<session>/<agentId>`);
- `parent`: the session it descends from;
- `id`: the id of its record. Claude Code's `uuid`, pi's `id`, Codex's
  `payload.id` where Codex writes one;
- `at`, and `cwd` (the record's, or the turn's for Codex, else the
  session's);
- `text`, without the `<system-reminder>` blocks a harness writes into it;
- `source` and `line`: where it was read from;
- `kind`: what the words are.

| `kind` | Meaning |
| --- | --- |
| `message` | Typed into the conversation. |
| `queued` | Typed while the agent worked, and handed to it mid-turn. |
| `answer` | A person's own answer to the agent's question tool, with the `question` it answers. |
| `rejection` | The reason a person gave for rejecting a tool call. |
| `task` | The task a person typed into a launch prompt. |

**`reply`** is the agent turn the message follows in its transcript: at most
the last 600 characters of its text, starting at a word, with `truncated`
and `line`. `failed` says the turn was a Claude Code API error, a Codex
error event or a pi error stop. A message after a failed turn answers a
failure, so "try again" there is a retry, not a correction. `reply` is null
when no agent turn came before.

**`sessions`** lists each transcript read, with copies of one session as one
entry, and how many messages it gave. `headless` marks a session whose every
prompt a program sent. `subagent` marks a Claude Code subagent.

**`coverage`** says what was read and why each other user turn is not
listed. `user_turns` equals `human` plus every count in `excluded` plus
`earlier` and `undated` (with `--since`: a message at or before it, or with
no time). Codex subagent transcripts are counted in `subagent_transcripts`
and not read. With `--since`, transcripts last written before it are counted
in `unmodified_transcripts` and not read; an opencode store holds every
session, so its sessions are placed by their newest message instead. `gaps`
names sources vessa knows of and does not read. It is empty, because vessa
reads every source it knows of.

**Order.** Transcripts are read in path order, a Codex fork after the
sessions it was forked from. Messages come in file order.

**Damaged records.** Malformed JSON records, including invalid UTF-8, are
skipped without losing valid records elsewhere in the transcript. The usage
and message readers report these gaps with their line numbers and exit 4.

**Exit codes.** Exit 4 means the list is partial: a source warning, a gap or
a session limitation, each printed to stderr. A run that fails writes no
partial document. One that fails before its first message leaves stdout
empty. One that fails later ends the document with `"error"` in place of
`sessions`, `coverage` and `warnings`, so its messages are only those read
before the failure. Either way it exits 1.

No length limit and no prefix skip list are applied. Deciding which messages
matter is left to the reader of the output.

## Redaction

What people paste to agents, and what tools print back, includes
credentials. Every secret-looking token in what `messages` prints becomes
`[redacted]`: in a message's `text`, the `question` it answers and its
`reply`, and in the warnings, gaps and limitations about its sources.

- A reply is scrubbed whole before it is cut to its last 600 characters, and
  the part kept starts at a word. A cut never leaves a piece of a key, or a
  secret without the word that named it.
- The rules judge a text as a terminal shows it, without the control and
  bidirectional formatting characters a terminal drops. A key split by one
  of those is redacted whole.
- The original is never printed, logged or kept.
- `redacted` counts the tokens redacted, and `redacted_by_rule` counts them
  by rule. The plain form says the same on stderr when any were
  (`vessa: 2 secret-looking tokens redacted (github 1, id_and_secret 1)`).
- A message is scrubbed as it is printed, after it is read, so the rules
  that tell a person's messages apart see the words as written.

`--raw` prints the words as written and says so on stderr. `redacted` and
`redacted_by_rule` are then null. Nothing else turns the scrub off.

| Rule | Redacts |
| --- | --- |
| `anthropic` | `sk-ant-` keys |
| `openai` | other `sk-` keys, `sk-proj-` among them |
| `github` | `ghp_`, `gho_`, `ghu_`, `ghs_`, `ghr_` and `github_pat_` tokens |
| `slack` | `xoxb-`, `xoxp-`, `xoxa-` and `xoxs-` tokens |
| `aws` | `AKIA` and `ASIA` key ids |
| `gitlab` | `glpat-` tokens |
| `google` | `AIza` API keys |
| `jwt` | Three base64url parts, the first opening `eyJ` |
| `private_key` | A PEM `PRIVATE KEY` block, to its end line, else to the end |
| `id_and_secret` | `<hex, 24 or more>.<letters and digits, 12 or more>`: an id and a secret joined by a dot, alone or as one name of a path or URL |
| `mixed_token` | 32 or more characters with two or more each of capitals, lower case letters and digits, and not hex; a path is judged by the pieces of its names |
| `named_secret` | 16 or more mixed letters and digits right after a word that names a secret: `key`, `token`, `secret`, `password`, `passwd` or `bearer`, alone or ending a name (`api_key`, `GITHUB_TOKEN`, `apiKey`) |

After a key's known prefix, the rest of its run, joined by `/` or `.`, is
judged as a token of its own. A path is a run that opens with `/`, `~` or
`.` and names a file with an extension, or has two or more names made of
words. `mixed_token` judges a path by its pieces, and `named_secret` leaves
a path alone.

Two things shaped like secrets are not redacted:

- AWS's documented example keys (`AKIAIOSFODNN7EXAMPLE` and its secret),
  each alone. One that opens a longer run is judged with that run.
- A signed evidence export: hex-encoded JSON, a dot, and a 64-byte signature
  in hex, where the JSON is an object that declares itself an export
  (`version` 1, `evidence`, `exported_at` and `operation_id`) and holds
  nothing the rules redact. Redacting one would destroy evidence. Anything
  else in that shape is redacted.

A hash, a UUID and a path made of words are left alone. `mixed_token` also
takes a long name that mixes capitals and digits, and a path with a name
that reads as no words. The scrub accepts that loss.

## What counts as a person's message

Each rule names the user turns it excludes in `coverage.excluded`. A turn is
counted under the first rule that applies. The rules are structural: what
the record says about itself, or a harness text in an exact form (a whole
text, or the fixed sentence a harness always opens it with). They never
match a mere prefix of a person's words, so a person who starts a message
with "Caveat:", a path or a tag name is still a person.

| Rule | Excludes | Why |
| --- | --- | --- |
| `request_record` | A Claude Code record of another type that carries a user message (`api-request-blob`) | It copies a request's content, without uuid or time |
| `other_session` | A Claude Code record naming another session; also a limitation | Not this session's |
| `tool_result` | A Claude Code user turn holding a tool result, even with text beside it, unless a person wrote inside it (below) | Claude Code returns tool output as user turns |
| `subagent` | In a Claude Code subagent's transcript, or as a sidechain record inside a main one, a turn whose origin is not a person | The prompts the parent agent wrote |
| `meta` | Claude Code `isMeta`, unless its origin is a person | Skill expansions, peer messages, safety and system notices |
| `compaction` | Claude Code `isCompactSummary`, or a text opening with the fixed first sentence of its continuation summary | A summary of earlier turns |
| `harness_origin` | Claude Code `origin.kind` other than `human`, or `promptSource: system`; a queued command whose origin is not a person | Claude Code says the harness wrote it: task notifications, peers, coordinators |
| `empty` | No text, as an image alone | Nothing to read |
| `envelope` | A message that is wholly known harness elements (startup context, notifications, slash-command records, interruptions, Codex's review, skill and plugin elements), Codex's `# AGENTS.md instructions` heading over them, the verbatim interruption notices and local-command caveat, pi's bare `/command` | The harness wrote it into a user turn |
| `harness_prompt` | A text opening with the fixed first sentence of Codex's `/init`, or of a launch prompt that carries no task (below) | A program wrote it in a person's place |
| `question_reply` | A Codex reply to its question tool whose every answer is one of the options the question offered | Picking an offered option says nothing in the person's own words; Claude Code's picks are in its `tool_result` |
| `fork_copy` | In a Codex fork, the longest run of turns after the copied parent header that matches the parent's transcript turn for turn; all of them, with a limitation, when the parent was not read | A fork copies its parent's transcript stamped with the fork time, so time cannot separate them |
| `inherited` | In a fork (Codex, pi, opencode), a turn from before the fork started; one with no time, with a limitation | Its parent's history |
| `headless` | Claude Code `sdk-*` entrypoints and `promptSource: sdk`, decided per turn; a `codex exec` file in which no turn was submitted interactively (a `user_message` event) | A program sent it: `claude -p`, an Agent SDK, `codex exec`. A session resumed by a script keeps its interactive turns |
| `duplicate` | A message another copy of the session already gave (the same id, else the same time and text), and a queued message that later arrives as an ordinary one of the same text | Read twice, said once |
| `retry` | The person's previous message sent again before the agent answered it, because the agent failed or never replied | Re-sent, not said anew |

What a person wrote is listed wherever the record keeps it apart from the
harness's words:

- **Writing to a subagent.** Claude Code lets a person write to a running
  subagent. It records the message in the subagent's transcript, marked
  meta, with a person's origin (`origin.kind: human`). That origin wins over
  `meta` and `subagent`. Claude Code subagent transcripts are read for these
  and listed under the subagent, with its session as `parent`. Nothing in a
  Codex subagent's transcript says a person wrote, so those are not read.
- **Typed while the agent works.** Claude Code records such a message as a
  `queued_command` attachment with a person's origin, and hands it to the
  agent mid-turn. It is listed as `queued`, once. When it also arrives later
  as an ordinary message, that one is listed instead.
- **Answers to the agent's question.** An answer that is one of the offered
  options is a pick, not the person's words. Claude Code's question tool
  returns its options with the answers (`toolUseResult.questions`, picks of
  several joined by ", "). Codex's reply names the `item_completed` that
  asked (`questionItemId`), whose `questions` carry the options. Any other
  answer is listed as `answer`, with its `question`, including an answer to
  a question vessa did not see asked.
- **Rejecting a tool call.** Claude Code writes the reason after a fixed
  sentence that ends "To tell you how to proceed, the user said:". The
  reason is listed as `rejection`. A rejection with no reason stays a
  `tool_result`.
- **A task in a launch prompt.** A toimija launch prompt opens with a fixed
  sentence, one for a session in a repository, one outside any, and one in
  a workspace (a folder that holds repositories), after the launcher's
  alerts when there are any
  (`## Before anything else (from the launcher)`). It holds the session
  packet, then `\nTask: <task>\n`, then a briefing. The task is the text
  between the last `Task:` line and the start of the briefing, and is listed
  as `task`. A launch prompt with no typed words left is a `harness_prompt`.
  The transcript does not say who wrote the task: a person who ran the
  launcher, or an agent that launched the session for one.

The briefing in a launch prompt starts in one of two ways:

- At the first line that, trimmed of whitespace, opens with
  `<!-- ohjaa-briefing ` and closes with `-->`. The version in the line does
  not matter. The same text inside a longer line does not count.
- Where there is no such line, at the first of these openings after a blank
  line: `FLAG: `, `Validation here (sykli's word, …`,
  `STILL RUNNING: session `, `ORPHANED: session `, `WARNING from `,
  `Knowledge (ohjaa, knowledge-node.v1):`, `Last session here (`,
  `How this session works (ohjaa):`,
  `Sessions in the other worktrees of this clone at launch` or `… when
  asked`, `System perimeter (derived by ohjaa at launch; …` or `… when
  asked; …` (ohjaa said "at launch" until 2026-12-02, and transcripts keep
  both). In this case a task that contains a blank line followed by one of
  those openings ends early.

## Commit pointers

A commit can point to the agent sessions that made it, and from there to
what people asked in them, when it is made in a clone where `vessa hook
install` has run, its message is not one written in the editor (see
[What git says the commit is](#what-git-says-the-commit-is)), and the hook finds a
session of the clone active since the commit's parent: only those commits
carry `Agent-Session` trailers. Only the pointers go into the commit, and so to
wherever it is pushed. The words stay on this machine, where
`vessa messages --commit` lists them.

```sh
vessa hook install                 # once per clone
git commit -m "Fix the parser"     # the commit now names its sessions
vessa messages --commit HEAD       # what people typed in them, for this commit
```

### The hook

`vessa hook install` checks both hooks in the clone's common git folder
(`git rev-parse --git-common-dir`) before installing either. Every worktree
uses them. Run it again to add a missing hook without replacing an existing
Vessa hook. If either hook is custom or edited, or `core.hooksPath` sends
git elsewhere, it refuses without changing either hook.

To keep your own hooks, call `vessa hook prepare-commit-msg "$@" || true`
from `prepare-commit-msg` and `vessa hook post-commit || true` from
`post-commit`. The first adds pointers to the message. Only the second
records a local trace, using the new commit's ID and final trailers. A
rejected commit leaves no trace. A trace alone does not prove a check ran.

### Link a check to the commit

Inside a Toimija launch, choose the exact run at commit time. Use the
`run` ID from the Sykli receipt, not a commit or the receipt digest:

```sh
VESSA_CHECK_RUN="$run_id" git commit -m "Fix the widget"
```

Without that variable the hook writes session pointers only. With it,
the hook requires one matching concluded check and its work start from
this launch and checkout. It never picks the latest check. A missing or
ambiguous selection warns and leaves the trace unlinked. The hook never
changes the commit's trailers to include the check.

The three tools retain up to 200 raw events together per clone. For
each clone in the snapshot, `vessa collect` follows each linked trace
back to its check and start. `vessa digest --json` shows these paths in
`repos[].traces` when present, including the native session, commit,
operation, event IDs, run and outcome. They describe retained attempts,
not the digest's time window or proof of a commit. A failed check is
still a check. Unreadable records or missing links (including evicted
parents) give a separate `trace_warning` and exit 4; other complete
paths remain visible. `--no-collect` reads only the snapshot.

### The trailer

The hook adds one trailer for each agent session of this clone that was
active after the commit's parent:

```text
Agent-Session: claude 8f3fa77a-5e7d-4a63-a519-d62bbb9a6b1d (3 messages, 2026-11-12 11:02–11:40 UTC)
```

- the agent: `claude`, `codex`, `pi` or `opencode`;
- the agent's own session id. A subagent counts with its session, which
  the trailer names;
- how many messages people typed in it, its subagents included, after the
  parent, by the rules of [What counts as a person's
  message](#what-counts-as-a-persons-message): harness, tool, subagent and
  headless turns are not a person's, and a toimija launch prompt counts by
  its task. `at least 3 messages` when a transcript holds a record vessa
  could not read, a message with no time, or a transcript that could not
  be read, or when only a subagent's transcript was found and not its
  session's, so more may have been said. A session that worked with
  no one typing, such as `claude -p`, has `0 messages`;
- when it was active after the parent, to the minute, in UTC: its first and
  last record then.

**Never in the trailer:** what anyone typed or an agent replied, a path, a
user name or the machine's name. A session whose id reads as a secret or a
path, by the rules `share` applies to ids, gets no trailer; the hook says
how many on stderr.

### Which sessions

A session belongs to the clone by the rule `share` uses (see [Which
sessions are shared](#which-sessions-are-shared)): a folder it or a subagent
recorded is inside one of the clone's worktrees, or a structured tool call
names a file there. Free text never places one. It was active when it holds
a record, or an opencode message, dated after the parent's commit time.

Only transcripts, and opencode stores, last written after that time are
opened; the rest are only looked at. A store counts as written when its
log, `opencode.db-wal`, was, since SQLite writes there first. Older
transcripts are opened for two sessions: the session of a subagent active
since, so that its folder and files place the subagent too, and the session
a Codex fork active since was forked from, whose transcript tells the
history the fork copied from its own turns. Each is the transcript whose
name ends with the session's id, as Claude Code and Codex name them,
checked once read. It counts toward the other's place or messages, not its
time. opencode keeps a subagent's session in the same store. `--input` reads
other places than the agents' own folders, as elsewhere. A source that
cannot be read is said on stderr: the commit may then miss a pointer, and
the hook does not pretend otherwise.

### What git says the commit is

The parent's time is HEAD's commit time, with these exceptions:

| Commit | Window and pointers |
| --- | --- |
| The first of a repository | It has no parent: sessions active in the last 24 hours. |
| A merge | After the newest of the commits it joins, whether git writes its message or `git commit -m` concludes it (`MERGE_HEAD` says it is one). The merged commits name their own sessions; the merge, those active after all of them, as in resolving a conflict. |
| `git merge --squash` | The trailers of the commits it squashes (as `SQUASH_MSG` lists them, however the squash is concluded), as git reads them, each as it was, then the sessions active after HEAD. |
| An amend | git does not tell the hook it is one: after HEAD's time. The message's own pointers stay, unless `-m` replaces the message. |
| A rebase, cherry-pick or `git am` | None added: the replayed commit keeps the pointers its message carries. A squash in a rebase keeps them as text in the message; a fixup drops the folded message, and its pointers with it. |
| `git commit` without `-m` or `-F`, or with a template, or with a message of no words (`-m ""`) | None added, and said: git aborts a commit left empty, or left as its template, only while it is, and a pointer would make it neither. Commit with words, given with `-m` or `-F`, to have them. |

A session already named on an `Agent-Session` line anywhere in the message
(down to the diff `git commit -v` shows) is not named again, so running the
hook twice, an amend or a reused message adds nothing twice. vessa writes
the trailers itself where git keeps them: after the last paragraph, which
they join when it already holds trailers and is not the subject, and before
the comments that close the message. It runs no trailer command git is
configured with. A message that is not UTF-8 gets none. Where a message
the person writes in the editor holds them, the person sees them before
the commit is made; to abort that commit, delete them too.

### Never in the way

The prepare hook never stops a commit. On any error it adds nothing,
says why in one line on stderr, and exits 0. It gives up after 3 seconds
and says so. It writes the message beside the file git gave it, then
renames it over that file, so a write that fails leaves the message as it
was. The hook script ends in `|| true`, so a commit goes on even where
`vessa` is not on `PATH`. Neither hook uses the network.

The post-commit hook gives Git three seconds in total to read the commit
and locate its git directory. It skips trailers whose agent or session ID
is missing or unsafe to store and reports the omission without printing the ID.
If time runs out it stops starting new writes; the commit is already made.

How long it takes depends on how many session files were written since the
parent. On one machine with about 1,100 transcripts, it took 0.1 seconds with 13
written since the parent, and under 0.7 seconds with 409, read in parallel.

### `vessa messages --commit REV`

`messages --commit REV` reads the commit's `Agent-Session` trailers and
lists, for each session they name, the messages people typed in it after
the commit's parent and up to the commit, each with the reply it follows,
scrubbed as `messages` always is. The window is the hook's: after the
newest parent's commit time (a first commit's, less 24 hours), up to the
commit's own, inclusive. A commit that names no session lists none.
`--since`, `--session` and `--agent` do not apply.

A session that is not among the sessions read on this machine, such as a
teammate's, is said to be, never shown as having no messages: a warning
on stderr, `"found": false`, and exit 4.

A rebase, cherry-pick or squash gives a commit a new time and parent, so
its window moves with it; its trailers still say what was counted when it
was made, and `vessa messages --session ID` lists a session whole.

With `--json`, the `vessa-messages.v1` document adds:

- `commit`: the commit's full `id`; `after` and `until`, the window; and
  `sessions`, each session its trailers name: `agent`, `id` and its
  `trailer` as written, each scrubbed since anyone can write a trailer;
  `found`; and how many `messages` it and its subagents gave here;
- in `coverage`, `until`, and `later`: the messages after the commit.
  `user_turns` is then `human`, every count in `excluded`, `earlier`,
  `later` and `undated`.

Neither appears without `--commit`.

## With a team

A repository's team is whoever can push to it. `vessa share` adds each
person's usage to that repository, under git refs of its own, and
`vessa team` reads what everyone shared. There is no server. A share
holds the person's git name and email, and for each session its agent,
the agent's session id, times, git branch, subagent ids, provider and
model names, token counts and limitations by kind (see [The
record](#the-record)). It holds nothing anyone wrote, no path and no
machine name.

```sh
vessa share --dry-run   # what would be shared, and nothing else
vessa share --dry-run --json   # the record always, an empty `sessions` meaning no new or changed sessions
vessa share             # share your sessions in this repository, and push
vessa team              # each person's sessions, with a team total
vessa team --by branch  # the same sessions, by branch
```

### Which sessions are shared

`vessa share` runs inside a clone, in any of its worktrees. A session, with
its subagents, belongs to the repository when either is true:

- **Its folders.** A folder it or one of its subagents recorded (its `cwd`,
  at the start or in any later record or turn) is inside the top folder of
  the clone's main worktree or of one of its linked worktrees, as
  `git worktree list` names them.
- **The files it touched.** One of its structured tool calls, or one of its
  subagents', names a file or folder inside one of those worktrees:
  - Claude Code: `file_path` of `Read`, `Write`, `Edit` and `MultiEdit`,
    `notebook_path` of `NotebookEdit`, `path` of `Glob` and `Grep`;
  - Codex: the `workdir` of a shell call (`exec_command`, `shell`), and the
    files an `apply_patch` names on its `*** Add File:`, `*** Update
    File:`, `*** Delete File:` and `*** Move to:` lines;
  - pi: a tool call's `path` argument;
  - opencode: a tool part's `state.input.path` or `filePath`.

  A relative path is taken against the folder the session recorded at that
  point: the record's `cwd` for Claude Code, the turn's for Codex, the
  session's for pi and opencode.

Paths are compared part by part, after each is resolved as the file system
resolves it (symbolic links, and Windows' short names and drive
spellings). A path that no longer exists is normalized by its words (`.`
dropped, `..` taking away the name before it) and placed by the part of it
that still exists. A session that recorded no folder, or only relative
ones, is placed by what else it says. Time never decides.

Free text is never read for paths: not a shell command, a prompt, a reply
or a tool's output. A session that only ran shell commands in the
repository from another folder is not found. So it is with Codex's `exec`
tool, which takes code, and with the shell tools of every agent (Claude
Code's `Bash`, pi's `bash`, opencode's `shell`): a session that worked
only through them is found by its folder alone.

The paths are used on this machine, to decide, and nowhere else: they are
never written, logged or printed.

A session that touched several repositories counts in full in each of
them, and its record says how many in `repositories_touched`. The
repositories are counted by the `.git` above its folder and each path it
touched: the worktrees of one clone are one repository. `vessa team` marks
such sessions, since a total across repositories would count them more
than once.

vessa reads every session, as `vessa usage` does, so each is counted as
`usage` counts it, and then shares those of this repository. A session's
subagents are counted with it. `--input` reads other places than the
agents' own folders, as elsewhere; `--agent` and `--session` do not apply.
`share` says on stderr how many sessions it found, and by which rule.

### The record

Each share is one `vessa-team-usage.v1` record, the one file of a commit
on the person's ref (see [Where it is kept](#where-it-is-kept)):

```json
{
  "schema": "vessa-team-usage.v1",
  "person": {"name": "Ada Lovelace", "email": "ada@example.org"},
  "shared_at": "2026-11-11T09:36:15Z",
  "entries_include_subagents": true,
  "source_warnings": 0,
  "sessions": [
    {
      "agent": "claude",
      "id": "ada-1",
      "started_at": "2026-11-09T09:00:00Z",
      "ended_at": "2026-11-09T09:20:00Z",
      "branch": "main",
      "subagents": [],
      "partial": false,
      "limitations": {},
      "entries": [
        {"provider": "anthropic", "model": "demo-model", "input_tokens": 1200,
         "output_tokens": 420, "cache_read_tokens": 9100, "cache_write_tokens": 640}
      ]
    }
  ]
}
```

- `person`: `git config user.name` and `user.email` in the clone.
- `shared_at`: when it was shared, in UTC.
- `entries_include_subagents`: always true.
- `source_warnings`: the warnings of this share alone: each source vessa
  could not read, since sessions of this repository may be among them, and
  one more when sessions of this repository were left out because their id
  reads as a secret or a path.
- `sessions`: the sessions new since, or changed from, their latest record
  in the ref's history, in agent and id order. Each is whole, as it stood
  when shared:
  - `agent`, and `id`: the agent's own session id;
  - `started_at`, and `ended_at`: the time of its latest usage record, its
    subagents' included. RFC 3339 in UTC; null when unknown;
  - `branch`: the first git branch its transcript records (Claude Code's
    `gitBranch`, Codex's `git.branch`). Null when it records none, as pi and
    opencode do not;
  - `subagents`: each subagent its entries include, with its `id`, as `vessa
    status` names it, and its own `entries`;
  - `repositories_touched`: how many repositories it touched, only when
    more than one;
  - `entries`: its tokens by provider and model, as `vessa usage` counts
    them, its subagents' included. A category the agent did not record is
    null;
  - `partial`, and `limitations`: vessa's limitations of the session, counted
    by kind. A partial session's numbers are incomplete; on the machine that
    shared it, `vessa status --session ID` says why.

| Kind | The session |
| --- | --- |
| `malformed_record` | holds a record that is not JSON |
| `unreadable_record` | holds a record vessa could not read for usage |
| `subagent_not_read` | launched a subagent whose transcript was not read |
| `conflicting_usage` | holds two snapshots of one request that disagree |
| `no_usage_recorded` | recorded no usage |
| `counted_with_another_session` | holds requests counted with another session |
| `lineage_loop` | is a subagent whose lineage loops |
| `copied_launch_records` | and another hold copies of each other's launch records |
| `codex_cache_writes` | is a Codex session that recorded cache writes |
| `messages_unreadable` | is an opencode session whose messages could not be read |
| `other` | has another limitation |

**Never in the record:** what a person or an agent wrote (prompts, replies,
thinking, tool input and output, commit messages, summaries), any file path,
absolute or relative, the paths that placed a session, the machine's name,
and prices or costs. A limitation's own words are not kept, since they
quote record ids, other sessions' ids and names: only its kind is.

**Branch names.** A branch is kept when it is a valid git branch name, as
`git check-ref-format --branch` judges one (vessa checks git's rules
itself), and is not a path from the root, from home or from a dot; else it
is written `[path]`. `HEAD`, which Claude Code records for a detached
checkout, is no branch name, so it is written `[path]` too. A branch kept is
scrubbed by the rules under [Redaction](#redaction).

**Provider and model names** are scrubbed by those rules, and one that
reads as a path is written `[path]`. A name reads as a path when it holds a
separator (`/` or `\`), starts with `~` or a dot, is a file URL, or ends in
an extension model weights are kept in (`.gguf`, `.ggml`, `.ggjt`, `.bin`,
`.safetensors`, `.pt`, `.pth`, `.onnx`, `.ckpt`, `.h5`, `.tflite`,
`.mlmodel`, `.llamafile`, `.pkl`). Names withheld alike in one session are
one entry. A separator is kept only in the one model shape vessa itself
writes: the entry's own provider, `/`, then the model (`anthropic/claude-…`
under the provider `anthropic`).

**Session ids.** A session is known by its id, and its subagents by
theirs. A session is not shared at all when its id or a subagent's id would
be changed by the scrub or reads as a path: any stand-in made from it would
be its fingerprint. The one id with a separator that is written as it is,
is the one vessa writes for a Claude Code subagent, `<session>/<agentId>`.
`share` says how many sessions were left out, and counts it in
`source_warnings`.

`--dry-run` prints the record that would be written, and changes nothing;
when nothing is new, it prints nothing and says so. `--json` prints the
record that was written, byte for byte, and nothing when none was.

### Where it is kept

The record is the one file, `usage.json`, of a commit on
`refs/vessa/usage/<key>`. `<key>` is the first 16 hex digits of the git
hash of the lower-cased email, so the ref name does not spell the address:

```sh
printf %s ada@example.org | git hash-object --stdin | cut -c1-16
```

A share adds; it never edits. Each share is a new commit on the one before,
with the person as its author and `shared_at` as its time, and holds only
the sessions that are new, or whose record differs from their latest one
anywhere in the ref's history. Nothing written is ever rewritten. Warnings
other than the most recent share's (none, before a first share) are new
too, since `team` shows those: such a share holds them and no session. A share with nothing new makes no
commit, and says so; a share this clone made earlier and has not pushed yet
is pushed then. The record's bytes are
written as they are, with git's plumbing (`hash-object`, `mktree`,
`commit-tree`, `update-ref`).

The history is the record: reading it gives each session's latest record.
A session whose transcript is gone (agents delete old ones) or whose
worktree was removed still counts, from its record. A share grows with what
changed since the last one: one record for each new or changed session,
none for the rest. The ref grows by that much at each share, and nothing is
pruned.

### A push the remote refuses

`share` then pushes that one ref to `origin`, or to the remote `--remote
NAME` names. `--no-push` keeps it in the clone. The push is never forced.

When the remote refuses it because the ref moved, someone shared under the
same key: from another clone, another machine, or another person with the
same email. vessa fetches that share into
`refs/vessa/remotes/<remote>/usage/<key>`, pushes nothing, and says whose
share it is (exit 1). Nothing on the remote is overwritten, and the new
share stays in the clone. `vessa share` run again joins the two copies with
a commit on both, whether or not it adds a session, and pushes. Reading
both histories then gives the sessions of both.

### `vessa team`

`vessa team` fetches `refs/vessa/usage/*` from `origin`, or the remote
`--remote NAME` names, into `refs/vessa/remotes/<remote>/usage/*`, and drops
those the remote no longer has. It never fetches into `refs/vessa/usage/`,
so a share kept in the clone is never replaced. `--no-fetch` reads only what
the clone already has.

Of each person it reads the whole history of their ref, this clone's copy
and the remote's together, every parent of a join included. Of each session
it keeps the record from the most recent share that holds it: a share comes
before the ones it follows, and otherwise by its time. It reads nothing
else, never anyone's session files: `--input`, `--agent` and `--session` do
not apply.

One rule is applied on reading, within one person: a session's latest
record that is a subagent alone, which another session's latest record
names in `subagents`, gives way to that session, which counts it. How many
did is shown (`subagents_counted_with_their_session`, and in the plain form
beside the person). When such a record was shared after the session's, and
holds other numbers than the session holds for it or is partial, the
subagent went on after its session was shared (its session's transcript
gone by then): what it says is not counted, and is counted in
`subagents_newer_than_their_session`.

A person is partial when their most recent share had source warnings, when
one of their sessions' latest records is partial, or when a subagent went on
after its session was shared.

It prints one block per person, with when they last shared, their sessions,
and their tokens by agent, provider and model, then the team total. `--by
agent|model|week|branch` groups the sessions by that instead. A week is the
ISO week of a session's start, in UTC, named as `stats` names it. It says
how many people have shared. A person who has not shared does not appear,
and is never counted as zero. A sum with an unknown category is unknown.
Partial sessions, and sessions that touched several repositories, are
counted and listed.

With `--json` it emits `vessa-team.v1`:

- `remote`; `fetched`, false with `--no-fetch` or when the fetch failed;
  `by`, `person` unless `--by` names another;
- `people`: each person's `key`, `name`, `email`, `shared_at` (their most
  recent share), `shares` (how many their history holds), `pushed` (false
  when this clone's copy is ahead of the remote's), `partial`,
  `source_warnings` (of their most recent share),
  `subagents_counted_with_their_session`,
  `subagents_newer_than_their_session`, and `sessions`, each the latest
  record;
- `groups`: by person, with the person's key as `key`, or by what `--by`
  names. Each has its `key` (null when unknown: no branch recorded, no
  start, no usage recorded), how many `people`, `sessions`,
  `partial_sessions` and `sessions_in_several_repositories` it holds, and
  `entries` by agent, provider and model, each with how many `sessions` it
  sums;
- `total`: the same, for everyone, without a key;
- `warnings`.

### Network

`share` and `team` use the network only through git, only while they run,
and only to push or fetch `refs/vessa/usage/*`. Each push and fetch names
its refspec, and takes no tags and no submodules, whatever the clone's
settings say. git uses the remote's own address and credentials. The one
other use is `collect`'s (and so a `digest`'s that starts a collect): one
`gh api search/issues` to GitHub, with the `gh` login of this machine,
whose query names the GitHub owners of the work's repositories (see [The
digest](#the-digest)). Every other command works offline.

### Exit codes of `share` and `team`

| Code | Meaning |
| --- | --- |
| 0 | Every session found or shown is complete, and every source was read. |
| 4 | Partial. `share`: a session of this repository with limitations, or a source warning. `team`: a partial person (their most recent share had warnings, a session's latest record is partial, or a subagent went on after its session was shared), or a warning (a fetch that failed, a share that cannot be read). |
| 1 | It failed: not in a clone, no git name or email, a remote name git would take for an option, a push the remote refused, or a git command that failed. |

## Privacy

- vessa reads local files, and `collect` asks git, sykli and GitHub (see
  [The digest](#the-digest)). It writes stdout; the `--output` file of
  `report`; the `--to` folder of `backup`; for `share` its record under
  this repository's `refs/vessa/usage/`; for `hook install` the two hooks;
  for the prepare hook the `Agent-Session` trailers in the message git gives
  it; for the post-commit hook local events under the clone's common git
  directory in `false/occurrences/`;
  and its own state under `$XDG_STATE_HOME/vessa/` (or
  `~/.local/state/vessa/`): the imported receipts, the snapshot and its
  lock, the digest's cursor, and the line's cursor and log.
- A commit holds pointers only: an agent, a session id, a count and a time
  (see [Commit pointers](#commit-pointers)).
- Only `messages` prints conversation text, and it redacts secret-looking
  tokens unless `--raw` is given.
- Text from transcripts that a command prints for a terminal (the status
  line, the plain form of every command, warnings and limitations) drops
  control characters and the bidirectional formatting characters that would
  reorder what is shown. JSON keeps the text as it was read.
- JSON printed to stdout gets the permissions of wherever you send it.

## Limits

vessa reads selected sessions into memory. For a very large archive, select
narrower input directories, or list headers alone with `sessions --headers`.

A local transcript cannot establish everything. These limit what vessa can
say:

- schema versions it does not support;
- fork history inherited without its original source;
- model rerouting that the logs do not record;
- requests that were never logged;
- a clone made with `git clone --separate-git-dir`: its common git folder
  is not a `.git` folder inside its main worktree, so `collect` cannot tell
  which worktree is the main one and asks sykli in the first worktree a
  session ran in, where receipts kept only in the main worktree may be
  missed;
- agent runs that keep no session file. vessa cannot detect them: their
  sessions and tokens are in no count, and nothing says they ran. `sykli
  review` runs Codex as `codex exec --ephemeral`, which writes no session
  file, so the reviews it runs with Codex are such runs.

## Development

The Rust toolchain is pinned in `rust-toolchain.toml`. The tests that build
an opencode store need `sqlite3` on `PATH`.

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo run -- usage --input examples/claude.jsonl --input examples/codex.jsonl --input examples/pi.jsonl
```

The files in `examples/` are synthetic. Real transcripts, credentials and
generated reports do not belong in this repository.

The exports use these schemas: `vessa-usage.v2`, `vessa-status.v2`,
`vessa-statistics.v2`, `vessa-session-headers.v1`, `vessa-messages.v1`,
`vessa-digest.v1`, `vessa-line.v1`, `vessa-backup.v1`,
`vessa-team-usage.v1`, `vessa-team.v1` and `agent-usage.v1`. vessa's own
state uses `vessa-collected.v2`, `vessa-digest-cursor.v1` and
`vessa-line-cursor.v1`. Consumers must check the schema.
