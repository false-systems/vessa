# Contract: `vessa-collected.v5`

> **Status:** spec, 29 December 2026 (CL-02-V V-6; vessa#86; ratified
> 2026-12-28). Emitter: `vessa collect` (and a `digest` that collects),
> only under the default-off shadow gate `VESSA_ENVELOPES=1` (X-2); without
> the gate a collect writes `vessa-collected.v4` byte-identically. File:
> `$XDG_STATE_HOME/vessa/collected.json`, under `collect.lock`. Sole reader:
> vessa itself — intra-tool versioned state.

v5 is v4 plus, per session, its **session-fact envelope id** and its
**structured coverage** (CL-02-V V-6). Everything else is unchanged.

## What v5 adds to `vessa-collected.v4`

Per `sessions` entry, two optional fields (absent in a v4 snapshot):

| Field | Meaning |
| --- | --- |
| `fact_id` | the `vessa-session-fact.v1` envelope id written for this session into its clone's common folder; absent when no fact was written (no repository, unreadable source, unsafe id) — said, never guessed |
| `coverage` | `{state: "complete" \| "partial", gaps: [...]}` — the structured `vessa-gap.v1` coverage of the session's read, never free text |

## Version negotiation (X-2, X-5, V-6)

- **Without the gate:** v4 is current exactly as today; a v3 snapshot reads
  as legacy, said; a **v5 snapshot is an unknown schema — unreadable,
  frozen, exit 4**, never silently read.
- **Under the gate:** v5 is current; a **v4 snapshot reads as legacy,
  said** ("its sessions carry no fact ids or structured coverage; run
  vessa collect to refresh it"); a v3 snapshot reads as legacy as today.
- The new fields are validated fail-closed on read: an unreadable
  `fact_id` or `coverage` (bad state token, unparseable gap) makes the
  snapshot unreadable, never a silently dropped field.

The digest's own JSON document is **not** versioned by this change
(V-8): `vessa digest --json` still emits `vessa-digest.v2` with the same
session shape; `fact_id`/`coverage` ride only on this snapshot.
