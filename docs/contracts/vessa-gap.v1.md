# Contract: `vessa-gap.v1`

> **Status:** spec, 29 December 2026 (CL-02-V V-7; vessa#86; ratified
> 2026-12-28). Carried inside the `coverage.gaps` of the new vessa
> structures (session facts, pointers, the v3 cursor, the v5 snapshot).
> The existing structures' free-text warnings never change (V-8, X-1).

A gap is evidence too (envelope.v1.md §4): a `vessa-gap.v1` gap is a
**code token** with its CL-01 kind, a safe scope and an optional safe
subject identifier — never free text, never a path (X-6). Rendering maps
the code to a sentence at the terminal boundary; the gap itself is data.

## Shape

| Field | Meaning |
| --- | --- |
| `schema` | always `vessa-gap.v1` |
| `code` | one of the ratified tokens below |
| `kind` | the CL-01 gap kind the code maps to — a reader never guesses; a kind that contradicts its code is refused |
| `scope` | `session`, `commit`, `snapshot`, `cursor` or `fact-store` |
| `subject` | optional safe identifier of the affected subject (a session key, a commit id): visible characters, no whitespace, unchanged by a scrub, never an absolute path |

## Code tokens

| Code | Kind | Meaning |
| --- | --- | --- |
| `unreadable_source` | `unreadable` | a source transcript could not be read (or was read only in part) |
| `unplaced_session` | `incomplete` | no record places the session in time; coverage is partial, never an empty window |
| `unsafe_session_id` | `invalid` | the id is outside the versioned grammar; quarantined, never flattened |
| `unsupported_schema` | `unsupported` | a document names a schema version this reader does not know (X-5) |
| `unreadable_cursor` | `unreadable` | the digest cursor exists but cannot be read (CUR-006) |
| `unreadable_snapshot` | `unreadable` | the collected snapshot exists but cannot be read (CUR-006) |
| `unreadable_fact` | `unreadable` | a stored fact fails verification (ARC-009/D-13) |
| `unresolved_pointer` | `unavailable` | a pointer's trailer names no fact (V-4 `unresolved`) |
| `ambiguous_pointer` | `conflicting` | a pointer's trailer names more than one fact (V-4 `ambiguous`); both preserved, no winner picked (ARC-005) |

An unrecognized code, kind or scope fails closed (X-5): refused, never
mapped to a guessed meaning. A gap is never silently converted into absent,
empty, none, passed or proven.
