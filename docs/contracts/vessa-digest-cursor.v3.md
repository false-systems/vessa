# Contract: `vessa-digest-cursor.v3`

> **Status:** spec, 29 December 2026 (CL-02-V V-5; vessa#86; ratified
> 2026-12-28). Emitter: `vessa digest`'s catch-up advance, only under the
> default-off shadow gate `VESSA_ENVELOPES=1` (X-2). File:
> `$XDG_STATE_HOME/vessa/digest.json` (else `~/.local/state/vessa/`),
> published by the same unique/no-follow/atomic rule as every vessa state
> file, under `digest.lock`.

The cursor is the frontier of what a person was already shown. v3 replaces
the v2 timestamp dedup map with **envelope ids**: the frontier is the set
of session-fact envelope ids whose facts were shown, so a session whose
fact changed (a new envelope id) is new, and one whose fact is unchanged is
not shown again — the timestamp gap/overlap design (CUR-001..CUR-003) is
gone.

## Fields

| Field | Meaning |
| --- | --- |
| `schema` | always `vessa-digest-cursor.v3` |
| `store` | `vessa/facts` — the store the frontier belongs to |
| `subject` | `digest` — what the cursor covers |
| `frontier` | array of `sha256:<hex>` envelope ids already shown |
| `coverage` | `{state, gaps}` — the structured coverage of the read that wrote the cursor |
| `projector_version` | the projector that wrote it, `vessa/<version>` |
| `not_before` | the floor a legacy import started from, preserved (below) |

## Version negotiation (X-2, X-5, V-5)

- **Without the gate:** a v2 cursor is current exactly as today
  (`vessa-digest-cursor.v2`); a v1 cursor imports as legacy, said; a v3
  cursor is an unknown schema — unreadable, frozen, exit 4, never absent.
- **Under the gate:** a v3 cursor is current; a v2 cursor **imports as
  legacy with its shown frontier and `not_before` floor preserved, said**,
  and the next complete digest writes a v3 cursor whose `not_before` is the
  v2 cursor's own floor; a v1 cursor imports as today.
- The read is fail-closed: an unrecognized store/subject, an unreadable
  frontier id or coverage is an unreadable cursor, never a silently dropped
  field.
- A session with no fact id cannot be deduplicated by id: it is shown and
  said, never silently skipped or silently repeated.
- The cursor still moves only when a person at a terminal reads a complete
  digest, after the text reached the terminal, never past the snapshot it
  was proven against (CUR-003..CUR-006, D-09); a partial digest or an
  anomaly moves nothing.
