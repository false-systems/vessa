# Contract: `vessa-digest.v2`

> **Status:** spec, 28 December 2026 (WP-12-V; register E-19). Emitter: `vessa digest --json`.
> Consumers: **toimija's side pane** (runs `vessa digest --since 24h --json --no-collect` and
> requires exactly `vessa-digest.v2`, toimija `src/side/tools.rs:260,278-279`), and people or
> agents reading the team picture. The human-readable `vessa digest` text is not this contract.

The document `vessa digest --json` answers: **what happened since the person last looked, and
what could not be read.** It is a data-only contract for declared machine consumers (D-16): IDs,
paths, cwd, warnings and other evidence strings round-trip exactly through the JSON encoder;
vessa does not recursively redact, escape or rewrite their values. Raw JSON is data, not
terminal-safe text — a consumer parses it and applies its own terminal boundary before
displaying a value; never print it directly to a terminal.

## Top-level fields

| Field | Type | Meaning |
| --- | --- | --- |
| `schema` | string | always `vessa-digest.v2` |
| `since` | string | the window's start, RFC 3339 — kept for Toimija consumers (WP-10) |
| `collected_at` | string | the snapshot's time, RFC 3339 |
| `snapshot_age_seconds` | number | the snapshot's age when the digest shows it (below zero only when the clock went back) |
| `collect_pending` | bool | true only while a collect the digest started is still running when it stops waiting |
| `collect_unfinished` | string \| null | what became of a collect the digest started that gave no new snapshot: `a collect goes on in the background`, `the collect this digest started ended without a new snapshot (another collect may hold its lock; vessa collect says why)`, or `a collect could not be started (why)`; null otherwise |
| `already_shown` | number | sessions the cursor's frontier had already shown at that activity time or later |
| `earlier_unshown` | number | activity older than the lookback that was never shown — said, never silently skipped |
| `dropped_older` | number \| null | sessions age dropped from the snapshot; null when a legacy snapshot did not count them — unknown, never zero |
| `cursor_import` | string \| null | the said limitation of a legacy v1 cursor import |
| `cursor_gap` | string \| null | a cursor anomaly (one ahead of the snapshot, unreadable, lock not taken): said, frozen |
| `gaps` | string \| null | the said gaps, so a partial result is explained for machine consumers |
| `sessions` | array | one entry per session in the window (below) |
| `by_agent` | array | `{ "agent", "sessions" }` totals; counts sessions, not tokens |
| `live` | array | agent names with a record within the last 30 minutes |
| `warnings` | array of strings | the snapshot's source warnings |
| `unplaced` | number | sessions read that no record places in time |
| `repos` | array | one row per clone the work touched (below) |
| `work_unread` | string \| null | why the work's repositories could not be found; then they and their owners are unknown, never none |
| `waiting` | number | the proposal files read in ohjaa's state — always a number, a floor when not all were read |
| `waiting_unread` | string \| null | why `waiting` is a floor; null when everything was read |
| `now` | object \| null | the team's open work as GitHub said at collect time (below); null only in a snapshot written by a vessa that did not ask — a gap |

A digest that collected nothing emits a `"collected": false` record instead: with
`clock_unavailable: true` (no window can be placed in time), with `collect_pending` /
`collect_unfinished` (nothing collected yet), or with `snapshot_unreadable` (the snapshot exists
but cannot be read — unreadable, never "nothing collected", CUR-006). Each exits 4.

## `sessions` entries

| Field | Type | Meaning |
| --- | --- | --- |
| `agent` | string | the agent that ran the session |
| `id` | string | the native session id |
| `key` | string | the stable identity `<agent>/<id>` the cursor's frontier deduplicates on |
| `started_at` | string \| null | when the session started |
| `last_at` | string \| null | latest observed activity, including subagents |
| `subagents` | number | how many subagents it had |
| `cwd` | string | the folder it worked in |
| `limitations` | number | how many limitations its read carried |

Catch-up JSON lists what the frontier has not shown; a question asked with `--since` lists the
whole window, reads no cursor and moves none.

## `repos` entries

One row per clone, judged at the remote's default branch as the clone last fetched it: `name`,
`root` (the worktree sykli was asked in), `remote`, `branch`, `commit`, `proof` (the ratified
tokens `proven`, `failed`, `conflict`, `none`, `pending`, `partial`, `stale`, `unknown`;
never an unknown token rendered as proof), `reason` (sykli's own words — a fact, not a gap),
`ahead` / `behind` (this clone's own branch of that name against it, null when it has none),
`warning` (the gap), and `evidence_gaps` (the structured `sykli-commit-status.v2` gaps, each with
`code`, safe `run`/`record`/`path` identifiers, `scope`, `affects_current` and `message`;
absent for a v1 answer). A gap with `affects_current: true` forces the proof `unknown` whatever
the verdict says. `traces` and `trace_warning` carry the clone's retained trace links.

## `now`

`owners` (the GitHub owners asked, from the repositories' `origin`; empty when no repository of
the work has its origin on GitHub — then nothing is asked), `pull_requests` (what one GitHub
search page returned, up to 100, latest change first: `repository` as `owner/name`, `number`,
`author`, `draft`, `title`, `updated_at`, `url` — the human-readable digest lists 20 of them and
counts the rest, but that limit is the text view's, not the JSON's), `more` (GitHub had more
than the page asked for), `total` (GitHub's count; null when not read) and `warning` (why
GitHub was not read). GitHub not read is a gap, exit 4 — never "none open".

## Migration and legacy (ratified WP-10 record, 2026-12-28)

- v2 keeps `since` for Toimija consumers; the never-read `shown_at` is dropped.
- Exit 4 or non-empty warnings render partial **with the numbers kept** — a consumer never
  reads a partial record as complete (toimija `src/side/tools.rs:281-285`).
- `--agent` and `--session` are refused for `digest` with a usage error, exit 2 (CUR-007): the
  digest reads every agent's folders, and a selector it would silently ignore is never accepted.
  `--input` stays honored — it names the transcripts to read.
- A v1 cursor imports as legacy with its limitation said (`cursor_import`); a corrupt or
  foreign-schema cursor or snapshot is an explicit error, exit 4, cursor frozen.

## Reads (read scope — the owner's OQ-7 answer, WP-12-V)

`digest` (and the `collect` it may start) reads, across tool boundaries:

- **its own state files** — the snapshot `vessa-collected.v4` and the cursor
  `vessa-digest-cursor.v2` (E-20/E-21; see their own specs);
- **ohjaa's proposals folder** — `$XDG_STATE_HOME/ohjaa/proposals` else
  `~/.local/state/ohjaa/proposals`: the `.md` files directly in `mine/`, `machine/` and each
  repository's folder under `repo/` are **counted, never parsed** ("vessa does not read
  ohjaa's format", vessa `src/digest.rs:552-556,2354-2380`); a folder not there holds none, an
  unreadable entry is said and the count is a floor;
- **programs on PATH, as programs** — `git rev-parse` per session folder, `sykli status --json`
  and `sykli status --commit <commit> --contract sykli.json --json` per repository, `git
  remote get-url origin` and one `git ls-tree` per repository, and one `gh api search/issues`
  (the only network use); a program missing, slow (30 s) or over-cap (1 MiB) is said, never
  guessed;
- **session transcripts**, through vessa's own discovery, local only.

## Rules a consumer relies on

1. A missing piece is `null` / said, never guessed and never zero.
2. A partial record (exit 4, non-empty `gaps` or warnings) is partial — never render it as
   complete, and never drop its numbers.
3. Proof tokens come from the ratified table only; an unrecognized token is a gap, never proof.
4. The JSON is data, not terminal-safe text: apply your own terminal boundary before display.

## Vectors

vessa `src/digest.rs` tests (`:1230`, `:3842`, `:3980-3995`, `:4192`, `:4502-4546`),
`tests/digest.rs`; toimija `src/side/tools.rs:367-425`, `src/side/look.rs:1798`.
Matrix: CUR-001…CUR-008.
