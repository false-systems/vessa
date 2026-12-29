# vessa reference

Exit codes: 0 done; 1 failed; 2 wrong usage; 3 refused; 4 partial; 75 busy.
With `--json`, command errors on stderr have `code`, `message` and `cause`.
A report on stdout can still carry warnings. A partial report is not complete.


## Commands

| Command | Result |
| --- | --- |
| `sessions` | Native sessions, lineage and coverage (`vessa-sessions.v1`). Use `--headers` for opening records only. |
| `messages` | Locally recorded messages, redacted by default. |
| `hook install` | Set up commit pointers and local trace events. Refuses to replace another hook. |
| `line` | Today's session activity at shell startup. |
| `collect`, `digest` | Gather or read recent work and missing evidence. |
| `cockpit` | Write a private, offline HTML snapshot of the local workflow. |
| `share`, `team` | Append or read session metadata via dedicated Git refs. |

Use `vessa COMMAND --help` for options. A full listing reports source warnings
and per-session limitations; if coverage is incomplete it exits 4. A missing
timestamp is unknown. A subagent is linked to its parent when the records
establish that relationship. Vessa does not compute token totals.

## Inputs and selection

Without `--input`, vessa reads the default folders of the agents, from the
built-in `harness.v1` profiles:

- `~/.claude/projects` (Claude Code)
- `~/.codex/sessions` (Codex)
- `~/.pi/agent/sessions` (pi)
- `$XDG_DATA_HOME/opencode/opencode.db`, else
  `~/.local/share/opencode/opencode.db` (opencode)
- `~/.vibe/logs/session/unified` (Mistral Vibe)

More harnesses join by a profile: a `~/.config/toimija/harnesses/*.yaml`
(global) or a repository's `.toimija/harnesses/*.yaml` names a harness's
transcript format and where its sessions live, and vessa reads those too. A
format vessa ships no importer for is untraced, never guessed.
Use the program name without a path. Vessa looks for repository profiles
at the nearest checkout root, including linked worktrees. It does not
inherit profiles from a surrounding checkout.

A default folder that does not exist means that agent is not installed. That
is not a gap. With `--agent`, a missing folder for the agent asked for is a
warning (`codex: not installed here`), because what was asked for cannot be
read.

`--input` accepts:

- a `.jsonl` transcript of Claude Code, Codex or pi;
- a directory, which is searched for `.jsonl` transcripts, for files
  named `opencode.db`, and for Vibe session directories (a directory whose
  `CURRENT` file declares the `mistral.vibe.unified-session-store/` format
  and whose `journal/` holds `.jsonl` record files is one session, taken
  whole);
- an opencode store: a SQLite database, or a file ending in `.db`, read
  through the `sqlite3` command, read-only, which gets 10 s and 1 MiB on each
  of stdout and stderr — one that does not answer in time or writes past the
  cap is stopped and said, and the store counts as unread, a gap;
- an `ohjaa-sessions.v1` JSON export, given as a file (see
  [Linked session records](#linked-session-records)). A directory search
  does not pick up `.json` files, so an agent's own metadata is not mistaken
  for a session source.

Pass explicit paths when an agent's folder is somewhere else, or to read a
bounded selection. A transcript given with `--input` brings its `subagents/`
directory along. Each file is read once per run, by its canonical path. A
symbolic link is not followed: give its real path.

A Vibe session directory (`vibe-journal`) is one session: `meta.json` and
`listing-summary.json` say its identity, folder and times; its history is
the sealed `chunks/*.json` entry arrays plus the live `journal/*.jsonl`
`projection_delta` records, read together and deduplicated by entry id. A
`child-<hex>` directory is a subagent session, counting to the root its
listing entry names. Token usage is not imported.

`--agent` and `--session` filter the result. `--session` takes the agent's
own session id.

Missing paths, malformed records and unsupported formats are reported. They
are never counted as zero.

## Linked session records

An explicit `ohjaa-sessions.v1` file links session IDs only by an exact
agent and session ID match in the record's references. Neither the directory
nor the timestamp establishes a link. The `ohjaa` array contains only IDs;
unmatched or unreadable records produce warnings. `messages` reads no export.

## Session ID grammar and quarantine (D-07)

Native session identities are validated as raw, structured values under grammar
version `vessa-session-id.v1`. The version does not prefix or rewrite an ID.
An ordinary ID is 1–256 bytes of ASCII letters, digits, `-`, `_` or `.`, with
no leading `-` or `.`, trailing `.` or `..`, and is neither path-like nor a
secret-looking token. Agent names use the same ASCII component shape; that
shape check is not permission to disclose a historical secret-looking name,
which is visibly redacted at the output boundary as described below. Thus the
ordinary UUID-shaped IDs vessa already reads and writes remain byte-for-byte
unchanged.

An ordinary ID remains ordinary when it has a parent. The Claude Code
compound subagent form is exactly `<session>/<agentId>`: both components are
ordinary IDs, their combined length is bounded, the agent is `claude`, and a
native compound subagent's parent must exactly equal the `<session>`
component. A standalone compound in an older shared record is checked by the
same two-component rule. Other agents and other slash-containing forms do not
gain a compound form by flattening or normalization. Hook `Agent-Session`
pointers and occurrence filenames carry the ordinary parent session ID; the
compound remains structured in native session and share records and is never
flattened into a filename.

Before any formatting, validation rejects empty or overlong components,
controls, whitespace (including indented continuations), bidirectional
formatting characters, quotes and enclosing delimiters, path separators and
path-like forms, dot segments, file URLs, and model-weight filename
extensions. The only accepted separator is the single slash in the exact
Claude compound above. Validation never removes attacker-controlled
characters and then accepts the result as a new, valid-looking identity.

An unsafe ID quarantines its whole session family, not just the offending
member. Listings, messages, digest snapshots and line counts omit it; shares
omit the family; hook pointers and occurrences do not name it. A generic
withheld/gap note remains visible without repeating the hostile value, and
the usual partial-evidence exit is 4. Hook failure remains non-blocking exit
0. At most the one intended safe pointer is added.

The same ID rule applies to legacy snapshot and share records in memory. This
is not a blanket claim that every field of every legacy record is safe to
print: legacy share agent names have the separate, explicit output-redaction
rule under [With a team](#with-a-team). A quarantined
newer family also tombstones its keys so an older safe-looking record cannot
reappear as current. Legacy trailer values are parsed raw: Git continuations
are not unfolded into identities. Invalid values produce a scrubbed inline
gap, never a new identity or occurrence. Reading or reporting legacy data does
not rewrite snapshots, commit messages, share commits or share blobs.

## Session headers

`vessa sessions --headers` lists each session's header alone: what its
transcript says about itself. It reads a transcript only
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

- `agent` is `claude`, `codex`, `pi`, `opencode` or `vibe`. `id` is the agent's own
  session id; a Claude Code subagent is `<session>/<agentId>`.
- `parent` is the session it descends from: a Claude Code subagent's
  session, a Codex fork's `forked_from_id`, a pi `parentSession`, an
  opencode fork's origin, a Vibe subagent's session. Null for none.
- `started_at` (RFC 3339) and `cwd` come from the header, else from the
  first record that has them. Unknown is null and `""`.
- `source` is the transcript read. Of copies of one session, it is the first
  path.
- `entrypoint` (Claude Code: `cli`, or `sdk-cli` for `claude -p`) and
  `originator` (Codex: `codex-tui`, or `codex_exec` for `codex exec`) say
  how a session was started. They are null when unknown and for other
  agents.

Each field equals the session's field of the same name in `vessa-sessions.v1`.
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

Both listings keep the first copy's header when copies are merged. Header
mode reports source warnings (exit 4), not limitations from unread records.

## The terminal line

```sh
vessa line              # at a terminal's opening: once a day or when it changes
vessa line --always     # print it now, whatever the cursor says
vessa line --json       # the vessa-line.v2 record, and nothing is kept
```

The line counts sessions started today (UTC), not work carried over from
yesterday. It reads local sessions and recent collected state for pending
decisions. It starts no programs and does not access the network. A shell
inside an agent is skipped. Startup always exits 0; gaps are reported on the
line rather than blocking a terminal.

What was shown is kept under `$XDG_STATE_HOME/vessa/` (or
`~/.local/state/vessa/`): the cursor in `line.json`
(`vessa-line-cursor.v1`) and one record per shown line in `line-log.jsonl`.
`--json` inspects and keeps nothing.

To show it as a terminal opens, add to `~/.zshrc`:

```sh
command -v vessa >/dev/null && vessa line
```

## The cockpit

```sh
vessa cockpit --output "$HOME/leon.html"
vessa cockpit . ../another-checkout --output "$HOME/next.html"
```

Keep the file outside version control. Open it in a browser.
Expand a row for details or filter activity
by tool. There are no scripts, external assets, server or automatic updates.
Run again with a fresh filename to refresh. Without `--output` HTML goes to
stdout. The global input, session, agent and JSON options do not apply.

The first worktree named per Git clone (default: here) sets the current
branch. Vessa asks `toimija sessions --json` for sessions and overlap
notices, and `sykli status --json` for current and ahead branches against
the last fetched base. The `toimija sessions --json` answer is dual-read
(E-11, the owner's OQ-5 answer): the unversioned document toimija emits
today, and the versioned one naming `"schema": "toimija-sessions.v1"`; a
document naming any other schema is a said gap, never parsed field by
field. It does not fetch. Failures, review and approval
requests appear above branch details. Pending proposals come from
`ohjaa review --list --json` **across the machine**, not just these clones.
Nothing is reviewed, approved or run on your behalf.

The post-commit hook appends a valid `TOIMIJA_WORK_ID` (`wid.` plus 32
lowercase hex digits) to the local trace's correlation keys, including
workspace launches. This labels the commit, not the authorship of every
session. It never selects a check, goes in a trailer or changes a share.

Activity is a separate history of retained Leon events, not a count of
all work. Each clone's Git common directory and Ohjaa's configuration
directory keep up to 200 events each. Only recorded, unambiguous links
connect commits to checks. A partial store read withholds these links
without hiding the commits. A linked run is not proof of the commit.
An acceptance event describes the past, not the current proposal queue.
Missing commands, incomplete reports, unreadable events or broken links
leave visible warnings and exit 4. The page may contain local names, IDs
and diagnostic paths. Keep it private. Vessa reads no conversations,
starts no collection and includes no proposal bodies or agent arguments.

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
branch and its commit (that answer stays `sykli-branch-status.v1`), and
`sykli status --commit <commit> --contract sykli.json --json` judges that
commit by the `sykli.json` the commit itself carries, whatever the
worktree sykli runs in holds. vessa asks the commit's status with
`SYKLI_COMMIT_STATUS_V2=1` — sykli's shadow opt-in, default off at the
producer — and reads either answer: the legacy `sykli-commit-status.v1`
(an older sykli ignores the variable and answers v1) or the shadow
`sykli-commit-status.v2`; any other version is a gap. vessa judges only
`sykli.json` contracts. It is
not this clone's own branch of that name, which may be far behind. Nothing
is fetched: a clone not fetched lately shows an older commit. An answer
for another commit than the tip is one vessa cannot read.

The proof tokens are the ratified table: `proven`, `failed`, `conflict`,
`none`, `pending`, `partial`, `stale` and `unknown`. The legacy v1 token
`passed` maps to `proven` in the v1 reading only. An old producer's v1
document carries no timestamps or ordering, so vessa applies only what it
carries and claims nothing stronger (the ratified old-producer
limitation). A `partial` proof names its reason from explicit coverage or
gap data, or says `partial proof; reason unknown`, never an invented
reason, and a gap that affects only history never stands in as that
reason; `stale` is recognized for legacy and future documents, which no
current producer emits. A verdict outside the table is one vessa cannot
read, and unknown tokens never become proof.

A v2 answer's `evidence_gaps` are kept structured, apart from the display
warning: a gap with `affects_current: true` forces the proof `unknown`
whatever the verdict says and is the gap (`not judged (why)`, exit 4),
while sykli's readable words stay beside it; gaps that affect only history
stay visible beside a readable proof as its reason and do not make the
digest partial (exit 0 when nothing current-affecting exists). An
`unknown` verdict is never quiet: a current-affecting gap is its warning,
and an answer that says unknown without one — which no ratified producer
emits — carries vessa's own word for it; both exit 4, with everything
readable kept visible beside them. The v2 `tree` and
`contract.hash` are deliberately not verified: no claim is made about
either, and adding verification is a separate later decision. vessa also looks for a `sykli.rs` at the tip (one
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
shows sykli's word for it. Where sykli names no default branch (it writes
`base` as null then), that is a gap, not a fact: the row says
`not judged (sykli names no default branch: …)` with sykli's readable
warnings kept in it, counted in `not all read` and exit 4; an answer with
no `base` at all is a different gap, one vessa cannot read. A tip with no
contract and a `conflict` word are facts, not gaps. Every other exit 2 (sykli could not read the repository, its
receipts or its runs) is missing evidence, and so is a v1 verdict beside runs
sykli lists as unreadable (`unreadable_runs`), and sykli that cannot
run, does not answer in time, fails otherwise, or answers what vessa
cannot read: a gap, `not judged (why)` with sykli's words, counted in
`not all read` and exit 4. What was readable is said beside a gap, never
erased by it. With `--json`, each of `repos` has
`name`, `root` (the worktree sykli was asked in), `remote`, `branch`,
`commit`, `proof`, `reason` (sykli's), `ahead` and `behind` (this clone's
own branch of that name against it, null when it has none), `warning`
(the gap) and `evidence_gaps` (the structured v2 gaps, each with its
`code`, safe `run`/`record`/`path` identifiers, `scope`, `affects_current`
and `message`; absent for a v1 answer). The line carries what waits too: a fresh snapshot appends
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
vessa digest --json         # the vessa-digest.v2 record, nothing kept
```

`collect` writes one snapshot, `$XDG_STATE_HOME/vessa/collected.json`
(`vessa-collected.v4`; a v3 snapshot is read as legacy, said): every session of the last seven days with its
subagents and latest observed activity, plus source warnings and the number
of sessions no record places in time. One
collect runs at a time, under `collect.lock`. On supported Unix platforms,
ownership is a native OS lock held on an open file descriptor, never the
file's mtime. A live holder's lock is never taken over because it looks old:
a foreground collect that finds the lock busy exits 75 without replacing the
snapshot. Normal owner exit explicitly unlocks and closes only its own
descriptor, including when a fork temporarily duplicated that descriptor.
Process death relies on the OS descriptor cleanup that releases the lock, so
the next collect can recover even when the rendezvous file remains. Vessa
does not unlink that file on owner exit; there is no mtime-based stale
cleanup, and an old owner therefore cannot unlink a successor's lock. After
acquisition vessa re-checks that the path still names the locked inode and
makes only a bounded number of retries if the path was replaced. Platforms
without the required Unix lock support fail closed before starting a collect,
with an explicit unsupported-platform error and no mtime or check-then-create
fallback. The lock is advisory for cooperating vessa collectors, not a
boundary against a hostile writer to the state directory. Advisory locking
follows symlinks, so the held lock can be on the symlink target. The inode
recheck detects a replacement visible at that check; a non-cooperating writer
can still replace the path afterwards. That post-`same_file` window remains an
explicit limitation, not a reproduced cooperating-collector failure. Besides
the folders every command reads, it runs `git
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
list. A snapshot an older vessa wrote (`vessa-collected.v1` or `vessa-collected.v2`) followed
other rules and is not read: a digest collects anew, and `--no-collect`
says nothing was collected. Its one network use is one `gh api
search/issues` (open pull requests) for the GitHub owners of those repositories, read from
each clone's `origin` by `git remote get-url origin` (one per repository;
it applies `insteadOf` aliases, as a fetch does). Every program it asks gets 30 s and 1 MiB on
each of stdout and stderr; one that does not answer in time or writes past
the cap is stopped and said, and what it was asked for counts as unknown, a
gap — an over-cap answer is refused, never truncated into a shorter truth. git that cannot run, or fails in a folder for
another reason than "not a git repository", leaves that work, and so its
owner, unknown (`the work: unknown (why)`), a gap. Exit codes: 0 all read;
4 partial, said on stderr with each reason: a session read only in part
(its limitations, as `vessa sessions` names them) or not placed in time, a
source warning, a repository sykli could not judge (sykli could not run,
did not answer in time, exited other than 0, exited 2 for any reason but a
commit with no `sykli.json`, judged a tip that carries `sykli.rs`,
listed runs it could not read (v1), carried a v2 gap that affects the
current proof, named no default branch, answered for another commit, gave
a verdict it does not document, or answered what vessa cannot read, a
version it does not read among them; a
commit with neither `sykli.json` nor `sykli.rs` is shown with sykli's
reason, not a gap), proposal files not all read, or GitHub not read; 75 a
foreground collect found a live lock holder; 1 the snapshot could not be
written, or the lock could not be acquired or is unsupported on this platform.

**Terminal-safe text and data-only digest JSON (D-16).** Collect errors,
warnings and session cwd values are secret-redacted and visibly escaped on
both stdout and stderr. A cwd's whole value is secret-redacted before its
final path component is selected; the retained component is then escaped so
an escape's backslash cannot become a path separator and cut away more text.
Backslashes, controls, line breaks and bidirectional formatting characters
use visible forms such as `\\`, `\n`, `\r`, `\t` and `\u{202e}`. Ordinary
Unicode is unchanged. This projection does not silently strip, join or drop
characters, and an indented continuation cannot become an attacker-created
warning line. Exit 4 and the real gap message are preserved.

`digest --json` is a data-only contract for declared machine consumers,
including Toimija's side pane. IDs, paths, cwd, warnings and other evidence
strings—including legitimate multiline, tab and Unicode values—round-trip
exactly through the JSON encoder; vessa does not recursively redact, escape or
otherwise rewrite their values. Raw JSON is data, not terminal-safe text: its
stdout can hold raw control characters and secret-looking text, so a consumer
parses it and applies its own terminal boundary before displaying a value;
never print it directly to a terminal. These output projections do not rewrite
the snapshot.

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

Activity uses observed record times, including subagents. The `by_agent`
summary counts sessions, not tokens. A partial Sykli verdict describes a
selected check, not proof for the commit.

`digest` shows what happened since the last digest (or the last 24 h the
first time): one line per session — when, the agent, the folder it worked
in — a day at a time, then by-agent totals, who is live on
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
(`vessa/digest.json`, `vessa-digest-cursor.v2`) is a frontier, not a
timestamp (WP-10, CUR-001..CUR-008): `shown` maps each shown session's
stable identity (`<agent>/<id>`) to the activity time it was shown at, and
`high_water` is the snapshot time they were proven against — never the
run's wall clock, which is what used to leave activity falling between
windows and duplicate the overlap. Catch-up skips what the frontier
already showed at that activity time or later — a session whose activity
has advanced past it is new and shown again — looks back over the
`LIVE_WITHIN` overlap so a session first appearing just before the
high-water mark is not skipped, and says when nothing is new; activity
older than the lookback that was never shown is said as such, never
silently skipped. A question asked with `--since` shows its whole window,
reads no cursor and moves none. The frontier moves only when a person at
a terminal catches up over a complete digest, and only after the digest
reached the terminal: a render that fails is said and leaves the cursor
where it was, never a panic; a partial digest (exit 4) moves nothing
either, and the high-water mark never moves backwards or past the
snapshot. Identities that age out of the snapshot are pruned at the next
advance, so the frontier stays bounded by the snapshot's own coverage. A
v1 cursor imports as legacy with its limitation said (sessions before its
time are not replayed); one ahead of the snapshot is a said gap, frozen,
never blindly rewound. A corrupt or foreign-schema cursor or snapshot is
unreadable, never absent: it is said, exits 4, and freezes the cursor,
where the old code would have silently shrunk the window to a day. An
unreadable snapshot is never overwritten by an automatic collect — that
would silently heal over the evidence — and the advancing path holds a
lock (`digest.lock`) from before the cursor is read until after it is
written, so two terminal digests cannot overwrite each other's frontier;
one that cannot take the lock renders but moves nothing, and says so; the
state directory is made first, so a fresh installation can advance. A
legacy import's floor (not_before) is kept in the cursor, and the
lookback never reaches before it, so the migration replays nothing it
promised not to. The JSON record also carries gaps, the said gaps, so a
partial result is explained for machine consumers. The
snapshot is `vessa-collected.v4`: each session carries its stable `key`,
and `dropped_older` counts the sessions age dropped, so the snapshot's
coverage is known; a v3 snapshot is read as legacy with what it did not
count said. The JSON record keeps `since` and adds `already_shown`,
`earlier_unshown`, `dropped_older` (null when a legacy snapshot did not
count them — unknown, never zero), `cursor_import` and `cursor_gap`;
catch-up JSON lists what the frontier has not shown, and `--since` JSON
the whole window. Gap accounting covers the whole window, not only what
is new: a session already shown that has become partially readable still
makes the digest partial. `--agent` and
`--session` are refused for `line`, `collect` and `digest` with a usage
error (exit 2): those commands read every agent's folders, and a selector
they would silently ignore is never accepted (CUR-007). `--input` stays
honored — it names the transcripts to read. Both the snapshot and the cursor are published atomically
(WP-07B, LOCK-004): the bytes go to a freshly created temporary beside
the target — `create_new`, so a pre-planted symlink or file at that name
is refused, never followed — synced, then renamed over the target, so a
reader sees the old or the new complete file, never a mixture, and
concurrent writers never share a temporary name. A temporary left by a
writer that did not finish is inert (readers ignore it, new writers
refuse it); it is said on stderr and left in place, removed by hand once
its writer has exited — vessa says, never guesses. Exit codes: 0 all read; 4 partial — what collect
counts as partial, with the sessions read only in part taken from the
digest's window — a refresh that failed, nothing collected yet, or a
cursor or snapshot that could not be read. `not all read:` says each gap
and where to look: `vessa sessions` for the sessions, the work section for
the repositories.

## Session-fact envelopes (shadow gate, CL-02-V)

Under `VESSA_ENVELOPES=1` — default **off**; without it every artifact is
byte-identical to before and no envelope is written (X-2) — vessa emits
minimal session-fact envelopes beside the existing artifacts:

- `vessa collect` writes each kept session's `vessa-session-fact.v1` into
  the common folder of the clone the session ran in,
  content-addressed at `<git-common>/vessa/facts/<aa>/<sha256>.json` and
  indexed by `refs/vessa/facts/<agent>/<id>` (a blob of the same canonical
  bytes, so facts travel with the repository). The fact carries the
  structured, grammar-versioned session identity, the source transcript's
  hash, activity ordering, `placement_class`, a repo identity hash and
  structured coverage — never a `cwd`, path, machine name, message text or
  message count (V-1/V-2, X-6). A compound Claude `<session>/<agentId>` is
  joined inside ONE ref component with `+`, so a parent session and its
  child agents coexist (V-3). A fact that cannot be written is said and
  never fails the collect (V-9).
- The snapshot is written as `vessa-collected.v5`, adding each session's
  `fact_id` and structured `vessa-gap.v1` coverage (V-6); under the gate a
  v4 snapshot reads as legacy, said, and without the gate a v5 snapshot is
  an unknown schema, failed closed (X-5).
- The digest cursor is written as `vessa-digest-cursor.v3`, its frontier
  the envelope ids already shown (V-5); under the gate a v2 cursor imports
  as legacy with its `not_before` floor preserved, said.
- `vessa hook post-commit` writes each valid `Agent-Session` trailer's
  `vessa-pointer.v1` into the same clone's common folder, content-addressed
  at `<git-common>/vessa/pointers/<aa>/<sha256>.json` and indexed by
  `refs/vessa/pointers/<commit>/<agent>+<id>` (every ref component a single
  Git path segment). The pointer links the commit to the session-fact head
  the trailer resolves to — `resolved`, or said `unresolved` with its
  `unresolved_pointer` gap, never guessed; a facts store that cannot be
  read is said on stderr and mints no pointer. The trailer is referenced by
  content hash, never embedded, and a pointer is not proof that the session
  caused the commit. Emission reads apart under the hook's budget and any
  failure is said on stderr, never a non-zero exit (V-9); without the gate
  nothing pointer-shaped is written or said.
- `vessa digest --json` still emits `vessa-digest.v2` with the same shape
  (V-8); the hook's trailers are unchanged (V-8) and never blocked (V-9).

Contracts: `docs/contracts/vessa-session-fact.v1.md`,
`vessa-pointer.v1.md`, `vessa-gap.v1.md`, `vessa-digest-cursor.v3.md`,
`vessa-collected.v5.md`. Facts are immutable: an unchanged session keeps
its head fact's id and writes nothing new; a changed session writes a new
fact linking the prior head in `previous`. Retention budgets are the open
OQ-7 — the 7-day window stays a projection filter, not a delete (X-4).

## Messages

`vessa messages` lists what people wrote in their agent sessions, each
message with the agent reply it follows. It reads Claude Code, Codex, pi,
opencode and Mistral Vibe sessions with the same discovery as the other
commands. It keeps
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
  `payload.id` where Codex writes one, a Vibe entry's `id`;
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
error event, a pi error stop or a Vibe error outcome. A message after a failed turn answers a
failure, so "try again" there is a retry, not a correction. `reply` is null
when no agent turn came before.

**`sessions`** lists each transcript read, with copies of one session as one
entry, and how many messages it gave. `headless` marks a session whose every
prompt a program sent. `subagent` marks a Claude Code subagent or a Vibe
`child-` session.

**`coverage`** says what was read and why each other user turn is not
listed. `user_turns` equals `human` plus every count in `excluded` plus
`earlier` and `undated` (with `--since`: a message at or before it, or with
no time), plus `later` with `--commit` (a message after the commit's
window). Codex subagent transcripts and Vibe `child-` session directories
are counted in `subagent_transcripts`
and not read. With `--since`, transcripts last written before it are counted
in `unmodified_transcripts` and not read; an opencode store holds every
session, so its sessions are placed by their newest message instead; a Vibe
session directory is placed by its newest write. `gaps`
names sources vessa knows of and does not read. It is empty, because vessa
reads every source it knows of.

**Order.** Transcripts are read in path order, a Codex fork after the
sessions it was forked from. Messages come in file order.

**Damaged records.** Malformed JSON records, including invalid UTF-8, are
skipped without losing valid records elsewhere in the transcript. The session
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

The briefing in a launch prompt starts in one of three ways:

- At the first line that, trimmed of whitespace, opens with
  `<!-- ohjaa:knowledge begin` and closes with `-->` — the markers ohjaa
  actually writes to open a block it owns (both `brief --write`'s and
  `ohjaa apply`'s begin lines open so, ohjaa src/knowledge.rs
  BLOCK_PREFIX; WP-12-V, the owner's OQ-4 answer). Only the first such
  whole line counts: the same text inside a longer line, or quoted again
  later in the briefing, does not.
- Legacy dual-read: at the first line that opens with the old
  `<!-- ohjaa-briefing ` and closes with `-->`, which no current ohjaa
  emits but transcripts written against it still carry. The version in
  the line does not matter. The same text inside a longer line does not
  count.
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

The installed hooks call the installing binary by its own absolute path, so
a different or stale `vessa` earlier on `PATH` at commit time never answers.
Running `vessa hook install` again upgrades a hook it wrote before this
change (the bare-`vessa` form) in place, and reports it as `updated`.

To keep your own hooks, call `vessa hook prepare-commit-msg "$@" || true`
from `prepare-commit-msg` and `vessa hook post-commit || true` from
`post-commit`. The first adds pointers to the message. Only the second
records a local trace, using the new commit's ID and final trailers. A
rejected commit leaves no trace. A trace alone does not prove a check ran.

### Link a check to the commit

Inside a Toimija launch, the handshake (the launch's session, work and
repository) links the commit's trace to the work's check automatically: the
one concluded check for that work, never the latest. `VESSA_CHECK_RUN` pins
the run when the work has more than one (or you want one in particular); use
the `run` ID from the Sykli receipt, not a commit or the receipt digest:

```sh
VESSA_CHECK_RUN="$run_id" git commit -m "Fix the widget"
```

Without that variable the hook still links when exactly one check concluded
for this launch's work, and only when that check's `run` is a digest ID like
the pinned one: a concluded check whose run is malformed or absent is left
unlinked rather than linked to a run no digest could read back. With it, the
hook requires that run's concluded check and its work start from this launch
and checkout. A missing or ambiguous selection warns and leaves the trace
unlinked. The hook never changes the commit's trailers to include the check.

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

- the agent: `claude`, `codex`, `pi`, `opencode` or `vibe`;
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

A commit made inside a toimija session is that operation's work, not the
window's. When `TOIMIJA_SESSION` names a valid operation id
(`<unix-secs>-<pid>`, a shape that can never name a path), the hook reads
the operation's marker — `.toimija/sessions/<id>/session.json` under the
launch repository `TOIMIJA_REPO_ROOT` names, or the state dir
`TOIMIJA_STATE_DIR` names for a session launched outside any repository —
and asks which agent is committing. When that agent is one vessa does not
trace, no traced session made the commit, so no trailer is added for the
active sessions rather than a false one, and stderr says why; a marker that
cannot be resolved withholds the window too, a guess not being a pointer. An
operation whose agent vessa does trace keeps the rule below, and an
environment that names no valid operation changes nothing. A squash's own
trailers are history and stay either way.

A session belongs to the clone by the rule `share` uses (see [Which
sessions are shared](#which-sessions-are-shared)): a folder it or a subagent
recorded is inside one of the clone's worktrees, or a structured tool call
names a file there. Free text never places one. It was active when it holds
a record, an opencode message, or a Vibe history entry, dated after the
parent's commit time.

Only transcripts, opencode stores, and Vibe session directories, last
written after that time are
opened; the rest are only looked at. A store counts as written when its
log, `opencode.db-wal`, was, since SQLite writes there first; a Vibe session
directory counts as written when any of its files was. Older
transcripts are opened for two sessions: the session of a subagent active
since, so that its folder and files place the subagent too, and the session
a Codex fork active since was forked from, whose transcript tells the
history the fork copied from its own turns. Each is the transcript whose
name ends with the session's id, as Claude Code and Codex name them,
checked once read. It counts toward the other's place or messages, not its
time. opencode keeps a subagent's session in the same store; a Vibe `child-`
session is its own directory, found by its name. `--input` reads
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
is missing, malformed or unsafe to store and reports the omission without
printing the ID. Trailer values stay raw: an indented continuation is not
unfolded and flattened into a valid-looking identity. Only a block Git
itself would read is read: the lines after the last blank line, below a
non-blank line, every column-0 line in the block trailer-shaped, and no
indented line before the first trailer line. A trailer-shaped line in a
subject or a prose paragraph names no session, as Git reads no trailer
there; a hand-written block mixing prose and trailers, which Git would
still read, is left unread rather than read loosely. Values are trimmed
of leading space and tab and of trailing space, tab and carriage return,
exactly as Git's formatter trims them; form feed, vertical tab and any
other whitespace stay raw and name no session. A blank line is empty or
all space, tab or carriage return, and the gap between a trailer's key
and its colon is space or tab only. If time runs out it
stops starting new writes; the commit is already made. Every failure remains
non-blocking exit 0, and the hook never rewrites the commit or its message.

How long it takes depends on how many session files were written since the
parent. On one machine with about 1,100 transcripts, it took 0.1 seconds with 13
written since the parent, and under 0.7 seconds with 409, read in parallel.

### `vessa messages --commit REV`

`messages --commit REV` reads the commit's `Agent-Session` trailers, by
the post-commit hook's rule above, and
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
  `sessions`, each session its trailers name: `agent`, `id` and its valid
  `trailer` as written, scrubbed since anyone can write a trailer; `found`;
  and how many `messages` it and its subagents gave here. An invalid or
  unsafe trailer names no session: its warning value is whole-string
  terminal-scrubbed inline text, with continuations kept raw for rejection
  rather than unfolded into an identity;
- in `coverage`, `until`, and `later`: the messages after the commit.
  `user_turns` is then `human`, every count in `excluded`, `earlier`,
  `later` and `undated`.

Neither appears without `--commit`.

## With a team

```sh
vessa share --dry-run  # inspect the record, change nothing
vessa share --no-push  # append in this clone without pushing
vessa share            # append and push
vessa team --no-fetch  # read already fetched shares
vessa team             # fetch and read the team's traces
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
  - opencode: a tool part's `state.input.path` or `filePath`;
  - Vibe: a tool effect's `detail.input` `path`, `file_path` or `cwd`.

  A relative path is taken against the folder the session recorded at that
  point: the record's `cwd` for Claude Code, the turn's for Codex, the
  session's for pi, opencode and Vibe.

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

Subagents travel with their parent. `--input` selects sources;
`--agent` and `--session` do not apply to a share. Every native ID in the
family must pass [the D-07 grammar](#session-id-grammar-and-quarantine-d-07);
an unsafe member withholds the whole family with a generic warning and exit
4. When new shares or `team` read older history, unsafe families are likewise
quarantined only in the in-memory projection, with older keys tombstoned so
they cannot reappear as current. The immutable share commits and `traces.json`
blobs are never edited to perform that quarantine.

A secret-looking value in a legacy share is not replaced by a new identity.
Wherever `team` prints an agent name, including `team --by agent`, it shows
`[redacted]`; team JSON applies the same visible redaction to every
untrusted string a share record carries — session `agent`, `branch`,
`started_at` and `ended_at`, each subagent's `ended_at`, limitation kind
names (two kinds that redact to the same marker keep their total, summed),
the person's `name`, `email` and `shared_at`, person and group `key`
values, and warnings — while leaving other bytes to the JSON encoder.
Session and subagent ids are never replaced by a marker: quarantine already
refuses any id a scrub would change, so a surviving id is byte-identical to
its redacted form, and the raw identity must stay the identity. Grouping
still uses the raw values, so distinct records are not merged and the marker
never becomes a key in the stored record. Team text also uses the visible,
non-lossy escaping above. The immutable ref, commit and blob remain
byte-for-byte unchanged.

Team JSON stdout is data-only, not terminal-safe text: bytes no rule
redacts — including raw control characters a hostile record carries — go to
the JSON encoder as they are. Parse it and apply your own terminal boundary
before displaying a value; never print it straight to a terminal.

### The record

`vessa-team-trace.v1` records Git name and email, share time, source warning
count and changed sessions. A session carries its agent, native ID, start,
latest activity, branch, subagent IDs, partial flag and limitation counts.
`repositories_touched` marks sessions placed in more than one repository.
No conversation text, file paths, hostnames, provider, model or token counts
are shared. A count-only change does not cause a new share. Old refs are not
read, rewritten or deleted.

### Where it is kept

The record is the one file, `traces.json`, of a commit on
`refs/vessa/traces/<key>`. `<key>` is the first 16 hex digits of the git
hash of the lower-cased email, so the ref name does not spell the address:

```sh
printf %s ada@example.org | git hash-object --stdin | cut -c1-16
```

Records are read within bounds (follow-up #78): a `cat-file` header line
over 4096 bytes, a record file over 1 MiB, or a string field over 4096
characters is a said gap for that record — over-cap bytes are drained in
bounded chunks, so memory stays bounded — never an unbounded parse or
carry, and never a guess. The `cat-file` child itself gets 10 s (WP-03B): one
that does not answer in time is killed, reaped and said, and reading stops at
the first record that cannot be resynchronised. These per-record bounds stay
this child's cap rather than one total — a single maximal record already
exceeds 1 MiB — by the owner's word of 2026-12-27 (review round 1). Its
stderr is drained to EOF keeping the first 64 KiB, so a chatty git is never
handed EPIPE mid-read; the deadline bounds how long that drain can run. Error messages that quote what git printed or
what a record held are scrubbed where they are built, not only through
the global handler (follow-up #77).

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
`refs/vessa/remotes/<remote>/traces/<key>`, pushes nothing, and says whose
share it is (exit 1). Nothing on the remote is overwritten, and the new
share stays in the clone. `vessa share` run again joins the two copies with
a commit on both, whether or not it adds a session, and pushes. Reading
both histories then gives the sessions of both.

### `vessa team`

`vessa team` fetches `refs/vessa/traces/*` from `origin`, or the remote
`--remote NAME` names, into `refs/vessa/remotes/<remote>/traces/*`, and drops
those the remote no longer has. It never fetches into `refs/vessa/traces/`,
so a share kept in the clone is never replaced. `--no-fetch` reads only what
the clone already has. Each git it runs, fetch included, gets 10 s and — but
the history reader named above — 1 MiB on each of stdout and stderr; one that
does not answer in time or writes past the cap is killed and reaped and said —
it never hangs on a child, and a cut-short answer is never read as a whole
one. Where a failure surfaces
depends on the command: a fetch that fails is a warning, and the reading goes
on with what the clone already has, exit 4; a share's push that fails fails
the command, said, and the share stays in this clone.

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
holds different activity than the session holds for it or is partial, the
subagent went on after its session was shared (its session's transcript
gone by then): what it says is not counted, and is counted in
`subagents_newer_than_their_session`.

A person is partial when their most recent share had source warnings, when
one of their sessions' latest records is partial, or when a subagent went on
after its session was shared.

The default grouping is by person. Use `--by agent`, `--by week` (ISO
week of the UTC start) or `--by branch`. `--json` returns `vessa-team.v2`.
A missing source or incomplete share remains visible, including in groups.

### Network

`share` and `team` use the network only through git, only while they run,
and only to push or fetch `refs/vessa/traces/*`. Each push and fetch names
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

Message text stays local. Treat session listings, exports and command output
as private. Review `share --dry-run` before publishing Git identity, branch
names or session IDs. Redaction reduces risk; it does not guarantee that all
sensitive text has been removed.

## Development

Use synthetic fixtures only. Run `cargo fmt --check`,
`cargo clippy --all-targets --locked -- -D warnings`, `cargo test --locked`
and `cargo run --locked -- sessions --input examples/pi.jsonl`.

The versioned JSON contracts vessa emits are specified in `docs/contracts/`:
[vessa-digest.v2](contracts/vessa-digest.v2.md),
[vessa-digest-cursor.v2](contracts/vessa-digest-cursor.v2.md),
[vessa-collected.v4](contracts/vessa-collected.v4.md),
[vessa-team-trace.v1](contracts/vessa-team-trace.v1.md) and
[vessa-messages.v1](contracts/vessa-messages.v1.md) (WP-12-V).
