# Contract: `vessa-digest-cursor.v2`

> **Status:** spec, 28 December 2026 (WP-12-V; register E-20). Emitter and sole reader: `vessa`
> itself — intra-tool versioned state, registered as such, not proposed as a public read scope
> (the owner's OQ-7 answer registers the read; see *Reads* below). File: `vessa/digest.json` in
> vessa's state directory (`$XDG_STATE_HOME/vessa/` else `~/.local/state/vessa/`).

The cursor answers: **what was this person already shown, and proven against which snapshot?**
It is a **frontier, not a timestamp** (WP-10, CUR-001…CUR-008): `shown` maps each shown
session's stable identity to the activity time it was shown at, and `high_water` is the
snapshot time they were proven against — never the run's wall clock, which is what used to
leave activity falling between windows and duplicate the overlap.

## Fields

| Field | Type | Meaning |
| --- | --- | --- |
| `schema` | string | always `vessa-digest-cursor.v2` |
| `shown` | object | maps each shown session's stable identity (`<agent>/<id>`) to the RFC 3339 activity time it was shown at; a session whose activity has advanced past that time is new and shown again |
| `high_water` | string | the RFC 3339 snapshot time the `shown` entries were proven against |
| `not_before` | string \| null | the floor a legacy v1 import started from; the lookback overlap never reaches before it, so the migration replays nothing it promised not to |

## Movement rules

1. The frontier moves **only when a person at a terminal catches up over a complete digest, and
   only after the digest reached the terminal**: a render that fails is said and leaves the
   cursor where it was, never a panic. An agent's shell may run the command, and `--since`
   answers a question rather than catching up, so neither moves it; `--json` moves nothing.
2. A partial digest (exit 4) or a refresh that failed moves nothing; the high-water mark never
   moves backwards and never past the snapshot's evidence time.
3. Catch-up skips what the frontier already showed at that activity time or later, looks back
   over the `LIVE_WITHIN` overlap so a session first appearing just before the high-water mark
   is not skipped, and says when nothing is new; activity older than the lookback that was
   never shown is said as such, never silently skipped.
4. Identities that age out of the snapshot are pruned at the next advance, so the frontier
   stays bounded by the snapshot's own coverage.
5. The advancing path holds a lock (`digest.lock`) from before the cursor is read until after
   it is written, so two terminal digests cannot overwrite each other's frontier; one that
   cannot take the lock renders but moves nothing, and says so. The state directory is made
   first, so a fresh installation can advance. Publication is atomic (WP-07B, LOCK-004): bytes
   go to a freshly created temporary beside the target (`create_new`, so a pre-planted symlink
   is refused, never followed), synced, then renamed over the target.

## Migration and legacy (ratified WP-10 + D-09)

- A **v1 cursor** (`{"schema": "vessa-digest-cursor.v1", "at": <RFC 3339 time>}`, which held
  only a wall-clock time) **imports as legacy with its limitation said**: "cursor imported from
  vessa-digest-cursor.v1: sessions before <time> are not replayed, and sessions no record
  places in time are never covered" (vessa `src/digest.rs:1104`). Its `at` becomes the import
  floor, kept in `not_before`.
- A cursor **ahead of the snapshot** is a said gap, frozen, never blindly rewound.
- A **corrupt or foreign-schema cursor** (unparseable JSON, unknown or missing `schema`, a v2
  that does not deserialize, a v1 without a time) is **unreadable, never absent**: it is said,
  exits 4, and freezes the cursor — collapsing it into absent would silently shrink the window
  to a day and say nothing (CUR-006). An unreadable snapshot is never overwritten by an
  automatic collect — that would silently heal over the evidence.

## Reads (read scope — the owner's OQ-7 answer, WP-12-V)

vessa reads **its own cursor file** `vessa/digest.json` (E-20): registered as intra-tool
versioned state, read by `digest` on the catch-up and advancing paths only. No other tool reads
it; no cross-tool consumer is registered.

## Rules a consumer relies on

1. The cursor is a frontier of *shown* identities against a *proven* snapshot time — never a
   wall-clock guess, never proof that a session did or did not happen.
2. Unreadable state is said and frozen, never treated as empty.
3. A partial digest never advances the frontier.

## Vectors

vessa `src/digest.rs:3842,3980-3995,4502-4546` tests, `tests/digest.rs`.
Matrix: CUR-001…CUR-006, ARC-006, E2E-011.
