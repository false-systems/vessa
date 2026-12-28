# Contract: `vessa-collected.v4`

> **Status:** spec, 28 December 2026 (WP-12-V; register E-21). Emitter: `vessa collect` (and a
> `digest` that collects). Sole reader: `vessa` itself — intra-tool versioned state, registered
> as such (the owner's OQ-7 answer registers the read; see *Reads* below). File:
> `$XDG_STATE_HOME/vessa/collected.json` (else `~/.local/state/vessa/collected.json`), written
> under `collect.lock`, one collect at a time (vessa `src/digest.rs:6-7,50-51`).

The snapshot answers: **what did the last collect read, as of when, and what could it not
read?** A collect gathers the sessions of the last seven days, each with its subagents and
latest observed activity, plus source warnings, the repositories the work touched as this
machine's sykli judges them, what waits for the person, and the team's open work as GitHub
said at collect time.

## Top-level fields

| Field | Type | Meaning |
| --- | --- | --- |
| `schema` | string | always `vessa-collected.v4` |
| `at` | string | the snapshot's time, RFC 3339 |
| `sessions` | array | one `SnapSession` per session kept (below) |
| `unplaced` | number | sessions read that no record places in time: not in the snapshot, not hidden either |
| `dropped_older` | number \| null | sessions read but older than the snapshot keeps — said as a count so coverage is known, never guessed; null when the snapshot did not count them (a legacy v3 one): unknown, never zero |
| `warnings` | array of strings | the sources' warnings |
| `repos` | array | the repositories the sessions worked in, each judged by this machine's sykli (below); absent in an older snapshot: none known then |
| `work_unread` | string \| null | why the work's repositories could not be found (git could not run or answer): then they, and their owners, are unknown, never none |
| `waiting` | number | the proposal files in ohjaa's state that `ohjaa review --list` takes up; a floor when not all could be read |
| `waiting_unread` | string \| null | why not every proposal file could be read; `waiting` is then a floor |
| `now` | object \| null | the team's open work as GitHub said at collect time (below); absent only in a snapshot from a vessa that did not ask — a gap |

## `sessions` entries (`SnapSession`)

| Field | Type | Meaning |
| --- | --- | --- |
| `agent` | string | the agent that ran the session |
| `id` | string | the native session id |
| `key` | string | the stable identity `<agent>/<id>`, written by the collecting vessa; a legacy snapshot that lacks it has it derived at read time, so an old snapshot and a new one agree on what a session is |
| `started_at` | string \| null | when the session started |
| `last_at` | string \| null | latest observed activity, independent of model metadata, including subagents |
| `subagents` | number | how many subagents it had |
| `cwd` | string | the folder it worked in |
| `limitations` | number | how many limitations its read carried |

## `repos` entries (`RepoState`)

`name` (the clone's name: its main worktree's folder), `root` (the worktree sykli was asked
in, absolute), `remote`, `branch` (the remote's default branch as sykli names it; null when
sykli names none — `reason` says why), `commit` (that branch's tip as this clone last fetched
it), `proof` (the ratified tokens `proven`, `failed`, `none`, `pending`, `conflict`, `partial`,
`stale`, `unknown`), `reason` (sykli's own words — a fact, not a gap), `ahead` / `behind`,
`warning` (why sykli could not be asked, or what it answered that vessa cannot read — a gap),
`evidence_gaps` (the structured `sykli-commit-status.v2` gaps: `code`, safe `run`/`record`/
`path` identifiers, `scope`, `affects_current`, `message`; empty for a v1 answer), and `traces`
/ `trace_warning` (the clone's retained trace links).

## `now`

`owners` (the GitHub owners asked, from the repositories' `origin`), `pull_requests` (latest
change first: `repository` as `owner/name`, `number`, `author`, `draft`, `title`, `updated_at`,
`url`), `more` (GitHub had more than the one page of 100 asked), `total` (GitHub's count; null
when not read) and `warning` (why GitHub was not read — never rendered as "none open").

## Migration and legacy (ratified WP-10)

- **v4** since each session carries its stable `key` and the snapshot says how many sessions
  age dropped (`dropped_older`), so the snapshot's coverage is known.
- A **v3 snapshot is read as legacy with what it did not count said**: "the snapshot is legacy
  vessa-collected.v3: the sessions age dropped are not counted; run vessa collect to refresh
  it" (vessa `src/digest.rs:1111,2593`); `dropped_older` reads as null — unknown, never zero.
- A snapshot an older vessa wrote (**v1 or v2**) followed other rules and is **not read**: a
  digest collects anew, and `--no-collect` says nothing was collected.
- A **corrupt or foreign-schema snapshot** is unreadable, never absent: said, exit 4, cursor
  frozen (CUR-006) — and never overwritten by an automatic collect, which would silently heal
  over the evidence.
- Publication is atomic (WP-07B, LOCK-004): bytes go to a freshly created temporary beside the
  target (`create_new`), synced, then renamed over the target; a reader sees the old or the new
  complete file, never a mixture. The collect lock is a native OS lock on an open file
  descriptor on supported Unix platforms — never the file's mtime; a foreground collect that
  finds the lock busy exits 75 without replacing the snapshot; platforms without the required
  lock support fail closed before starting.

## Reads (read scope — the owner's OQ-7 answer, WP-12-V)

- vessa reads **its own snapshot file** (E-21): registered as intra-tool versioned state; no
  other tool reads it.
- `collect` reads **ohjaa's proposals folder** (`$XDG_STATE_HOME/ohjaa/proposals` else
  `~/.local/state/ohjaa/proposals`; the `.md` files directly in `mine/`, `machine/` and each
  repository's folder under `repo/`) — **counted, never parsed** ("vessa does not read ohjaa's
  format", vessa `src/digest.rs:552-556,2354-2380`); a folder not there holds none, an
  unreadable folder or entry is said and the count is a floor (`waiting_unread`).
- `collect` asks **programs on PATH, as programs**: `git rev-parse --show-toplevel
  --git-common-dir` once per folder the sessions ran in, `sykli status --json` and `sykli
  status --commit <commit> --contract sykli.json --json` once per repository found (plus one
  `git ls-tree` and at most one `git rev-parse` more per repository), `git remote get-url
  origin` once per repository, and one `gh api search/issues` — its only network use. Every
  program gets 30 s and 1 MiB on each of stdout and stderr; one that does not answer in time or
  writes past the cap is stopped and said, and what it was asked for counts as unknown, a gap.
- `collect` reads **session transcripts** through vessa's own discovery, local only.

## Rules a consumer relies on

1. A missing piece is `null` / said, never guessed and never zero; a floor is labeled a floor.
2. Unreadable state is said, never treated as empty, and never silently healed over.
3. The snapshot is evidence of what one collect read at one time — not proof of what happened.

## Vectors

vessa `src/digest.rs:3804,4101-4114,4303,4372` tests, `tests/digest.rs`.
Matrix: CUR-006, LOCK-001…LOCK-004 (collect lock, D-18).
