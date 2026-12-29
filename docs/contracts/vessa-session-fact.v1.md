# Contract: `vessa-session-fact.v1`

> **Status:** spec, 29 December 2026 (CL-02-V V-1/V-2/V-3; vessa#86; ratified 2026-12-28).
> Emitter: `vessa collect`, only under the default-off shadow gate
> `VESSA_ENVELOPES=1` (X-2); without the gate no fact is written and every
> existing artifact is byte-identical. Readers: vessa itself, and any
> team/leon projector that fetches the repository. File:
> `<git-common>/vessa/facts/<aa>/<sha256>.json` — content-addressed, written
> through the same unique/no-follow/atomic publication as every vessa state
> file (`digest::write`), and indexed by the ref
> `refs/vessa/facts/<agent>/<id>` pointing at a Git blob of the same
> canonical bytes, so facts travel with the repository.

The fact is the minimal durable statement of one agent session (design
§6.3): **that this session existed, from this source, active between these
times, belonging to this repository this way, read with this coverage.** It
is an envelope in the CL-01 chosen form (false-brain
`agent-tooling/contracts/envelope.v1.md` §2/§9): canonical bytes are
serde_json's compact serialization of the sorted-key value; duplicate keys
and all floats are rejected; the `id` is `sha256:<64 lowercase hex>` over
`schema ‖ 0x00 ‖ canonical bytes` with the `id` field excluded from its own
hash.

## Fields

| Field | Meaning |
| --- | --- |
| `schema` | always `vessa-session-fact.v1` (also the identity domain) |
| `id` | `sha256:<hex>` over the canonical envelope without `id` |
| `producer` | `{domain: "false-systems/vessa", instance: "vessa/<version>"}` |
| `subject` | `{type: "session", agent, id, grammar: "vessa-session-id.v1"}` — the structured, grammar-versioned identity; the legitimate compound Claude `<session>/<agentId>` form is carried as written; an identity outside the grammar is refused, never repaired |
| `observed_at` / `recorded_at` | RFC 3339 UTC, normalized to one spelling per instant (`Z` offset); `recorded_at` is adapter metadata, never an authority or ordering input (ARC-003) |
| `payload.source_sha256` | `sha256:<hex>` of the source transcript's bytes — the source reference, without its path. A session family of one transcript uses that transcript's hash as-is; a family of several hashed transcripts (a session with subagents) uses the `sha256:<hex>` of the members' hashes concatenated in sorted order, so the hash substantiates all the activity the fact records; members read without a hash (a shared store) contribute nothing |
| `payload.first_at` / `payload.last_at` | activity ordering, RFC 3339; **absent when no record places the session in time** — the unknown is preserved, never zeroed, and coverage carries `unplaced_session` |
| `payload.placement_class` | `folder` (the session recorded inside a worktree of the clone) or `files` (its structured tool calls named a file inside one) — mirrors `team::Placed` |
| `payload.repo_sha256` | `sha256:<hex>` of the repository identity string: the clone's origin URL when git reads one (the identity two clones of one repository share), else the common folder's path; only the hash ever leaves the machine |
| `coverage` | `{state: "complete" \| "partial", gaps: [...]}` — structured `vessa-gap.v1` gaps, never free text |
| `previous` | optional envelope ids of the head facts of the same session this fact links forward (the per-subject DAG). An unchanged session keeps its head's id and writes nothing new (`same_fact` sets aside `id`/`recorded_at`/`previous`); a changed session writes a new fact whose `previous` links the prior head |

## What never enters the fact (V-1/V-2, X-6)

No `cwd`, no absolute path, no machine name, no message text, and no
`message_count`/span — a count is a coverage claim that today rides into
pushed commit messages. Where the existing structures persist raw paths,
the fact carries `placement_class` + `repo_sha256` only.

## The index ref's mechanical constraint (V-3, review fix 2026-12-29)

Every ref component is a single Git path segment. A compound
`<session>/<agentId>` identity is joined inside ONE component with `+` —
legal in a Git ref and impossible inside a grammar-valid id component — so
no ref is ever another ref's directory prefix (Git forbids a ref at a path
that is another ref's directory) and a parent session and its child agents
remain simultaneously representable: `refs/vessa/facts/claude/<session>`
and `refs/vessa/facts/claude/<session>+<agentId>` coexist. Unsafe ids are
quarantined (`unsafe_session_id`), never flattened into a ref.

## Retention (X-4)

Facts are immutable (ARC-004): a new observation is a new content-addressed
file, never an edit. Because `recorded_at` sits inside the hashed bytes,
each collect under the gate writes a new fact file per changed session;
retention/eviction budgets are OQ-7 (open) — the 7-day KEPT window remains
a projection filter, not a delete.
