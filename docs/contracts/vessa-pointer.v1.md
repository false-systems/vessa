# Contract: `vessa-pointer.v1`

> **Status:** spec, 29 December 2026 (CL-02-V V-4; vessa#86; ratified
> 2026-12-28). Emitter: **none yet** — the envelope builder and its
> invariants are implemented and pinned (`src/pointer.rs`), and the commit
> hook's gated emission is a following commit; the hook's trailer writing
> is unchanged meanwhile (V-8) and a pointer failure never blocks a commit
> (V-9). When wired, emission rides the default-off shadow gate
> `VESSA_ENVELOPES=1` (X-2). Readers: none yet. The envelope form is the
> CL-01 chosen form, as in `vessa-session-fact.v1`.

The pointer links a commit to a session-fact envelope id (design §6.3).
The `Agent-Session` trailer stays the on-commit artifact; the pointer
references it by content hash, never embeds it. **A pointer is not proof
that the session caused the commit.**

## Fields

| Field | Meaning |
| --- | --- |
| `schema` | always `vessa-pointer.v1` (also the identity domain) |
| `id` | `sha256:<hex>` over the canonical envelope without `id` |
| `producer` | `{domain: "false-systems/vessa", instance: "vessa/<version>"}` |
| `subject` | `{type: "commit", id: <commit>}` — 40 or 64 lowercase hex |
| `observed_at` / `recorded_at` | RFC 3339 UTC, normalized to one spelling per instant |
| `payload.trailer_sha256` | `sha256:<hex>` of the exact trailer value bytes |
| `payload.fact_id` | the session-fact envelope id the trailer resolved to; **absent when the resolution is `unresolved` or `ambiguous`** — never a guess |
| `payload.agent` / `payload.session_id` | the agent and native session id the trailer names, validated against `vessa-session-id.v1` |
| `payload.resolution` | `resolved`, `unresolved` or `ambiguous` |
| `coverage` | `{state, gaps}` — a non-resolved resolution must carry its own gap token (`unresolved_pointer` / `ambiguous_pointer`); a resolution that contradicts its payload is refused |

## Resolution (V-4)

The resolution from the trailer's native id to a fact envelope is explicit:
`resolved` to exactly one fact, `unresolved` to none, `ambiguous` to more
than one — said with a structured gap, never guessed (design §6.3;
unresolved/ambiguous create gaps rather than guesses). Reading a pointer
back is fail-closed (X-5): an unrecognized resolution token or a payload
that contradicts it is refused.

## What never enters the pointer (V-2, X-6)

No message text, no path, no machine name: the trailer is referenced by
`trailer_sha256` only.
