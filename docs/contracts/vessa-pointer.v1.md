# Contract: `vessa-pointer.v1`

> **Status:** spec, 29 December 2026 (CL-02-V V-4; vessa#86; ratified
> 2026-12-28); store layout ratified 2026-12-29 (vessa#88). Emitter:
> `vessa hook post-commit` under the default-off shadow gate
> `VESSA_ENVELOPES=1` (X-2) — each valid `Agent-Session` trailer of the new
> commit, resolved to its session-fact head through the facts index ref;
> content-addressed at `<git-common>/vessa/pointers/<aa>/<sha256>.json` and
> indexed by `refs/vessa/pointers/<commit>/<agent>+<id>`, every ref
> component a single Git path segment. Without the gate no pointer is
> written or said and every artifact is byte-identical (V-8); a pointer
> failure is said on stderr and never blocks or fails the commit (V-9).
> Readers: none yet (`read_pointer` / `read_head_pointer` in
> `src/pointer.rs` are the pinned reader seams). The envelope form is the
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

The hook resolves through the session's facts index ref
(`refs/vessa/facts/<agent>/<id>`): the ref's head fact is `resolved`; the
ref authoritatively absent is `unresolved`, said with the
`unresolved_pointer` gap on the commit. A lookup that fails — a timeout, a
corrupt repository, a broken ref (git exits 1 with a warning on stderr,
which is not the silence of absence), an unverifiable head fact — is
**not** absence: it is said on stderr and mints no pointer, never a false
`unresolved` claim. The hook's single-ref resolution cannot produce
`ambiguous`; the builder and reader pin it for writers that resolve over
more than one fact.

Every reader seam verifies the content against the name it was read by —
the ref is an index, never the record: a fact or pointer indexed under
another session's, commit's or agent's ref name is refused, and a broken
ref is an error, never an absent one.

## What never enters the pointer (V-2, X-6)

No message text, no path, no machine name: the trailer is referenced by
`trailer_sha256` only.
