# Contract: `vessa-team-trace.v1`

> **Status:** spec, 28 December 2026 (WP-12-V; register E-22). Emitter: `vessa share` (one
> record per key, appended to `refs/vessa/traces/<key>`; `vessa share --dry-run --json` prints
> the same record without writing). Consumers: `vessa team` (reads
> `refs/vessa/remotes/<remote>/traces/`), and **toimija**, which runs `vessa share --dry-run
> --json` and schema-checks the record (toimija `src/pending.rs:121,597-609`, including
> wrong-schema rejection at `:603`).

The record answers: **what session metadata did this person share, as of when?** It is the one
file, `traces.json`, of a commit on `refs/vessa/traces/<key>` — `<key>` the first 16 hex digits
of the git hash of the lower-cased email, so the ref name does not spell the address. A share
adds a commit on the one before; nothing written is ever rewritten — the ref's history is the
record, and reading it gives each session's latest record.

## Fields

| Field | Type | Meaning |
| --- | --- | --- |
| `schema` | string | always `vessa-team-trace.v1` |
| `person` | object | `{ "name", "email" }` — the person's git name and email |
| `shared_at` | string | the share's time, RFC 3339 (also the commit's time) |
| `source_warnings` | number | warnings of this share alone: sources vessa could not read, and one more when sessions were left out for their id |
| `sessions` | array | the sessions new since, or changed from, their latest record (below) |

## `sessions` entries (`Shared`)

| Field | Type | Meaning |
| --- | --- | --- |
| `agent` | string | the agent that ran the session |
| `id` | string | the native session id |
| `started_at` | string \| null | when the session started |
| `ended_at` | string \| null | latest observed activity, including subagents |
| `branch` | string \| null | the branch it worked on |
| `subagents` | array | `{ "id", "ended_at" }` links — no transcript or model data |
| `repositories_touched` | number \| null | present when the session was placed in more than one repository: it counts in full in each |
| `partial` | bool | the session's read was partial |
| `limitations` | object | vessa's limitations of this session, by kind: `{ kind: count }` |

**Never in the record:** conversation text, file paths, hostnames, provider, model or token
counts (vessa repo.yaml boundaries; `docs/reference.md` "The record"). A count-only change does
not cause a new share.

## Bounds (follow-up #78, WP-03B)

Records are read within bounds: a record file over 1 MiB, a string field over 4096 characters,
or a `cat-file` header line over 4096 bytes is a **said gap for that record** — over-cap bytes
are drained in bounded chunks, never an unbounded parse or carry, and never a guess. The
`cat-file` child itself gets 10 s; one that does not answer in time is killed, reaped and said,
and reading stops at the first record that cannot be resynchronised. Its stderr is drained to
EOF keeping the first 64 KiB. These per-record bounds stay this child's cap rather than one
total, by the owner's word of 2026-12-27.

## Migration and legacy

None registered: v1 is the only version emitted. Existing share records are dual-read per the
clean-slate artifact mapping (register E-22); a share never rewrites an earlier one, and old
refs are not read, rewritten or deleted. A push the remote refuses (the ref moved — someone
shared under the same key) is said with whose share it is, exit 1; nothing on the remote is
overwritten, and a later `share` joins the two histories with a commit on both.

## Reads (read scope — the owner's OQ-7 answer, WP-12-V)

- `share` reads **this clone's session transcripts** through vessa's own discovery, and the
  ref's own history, to find what is new or changed.
- `team` reads **only what was shared** — the fetched refs under
  `refs/vessa/remotes/<remote>/traces/` — never anyone's session files (vessa repo.yaml
  boundaries).
- Both use the network only through git, only while they run, and only to push or fetch
  `refs/vessa/traces/*`.

## Rules a consumer relies on

1. Schema-check the record (`schema == "vessa-team-trace.v1"`); a wrong or missing schema is
   refused, never parsed field by field.
2. A record holds session *metadata* only — never infer what was said, by whom, in which file.
3. The history is the record: keep the latest record of each session; never treat an older
   record as current.
4. An over-bound or unreadable record is a said gap for that record, never a guess and never a
   reason to hide the rest.

## Vectors

vessa `src/team.rs:2586` tests, `tests/team.rs`; toimija `src/pending.rs:597-609`.
Matrix: E2E-004, ARC-008.
