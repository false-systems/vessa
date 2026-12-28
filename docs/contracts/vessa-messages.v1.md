# Contract: `vessa-messages.v1`

> **Status:** spec, 28 December 2026 (WP-12-V; register E-23). Emitter: `vessa messages --json`,
> a streaming JSON document written as messages arrive (vessa `src/main.rs:608-647`). Consumers:
> people and agents; **no cross-tool consumer is registered** — a future consumer registers
> before relying on it.

The document answers: **what did people type, in which sessions, and what was redacted or left
out?** Vessa is the one reader of agent conversations: `messages` lists what people typed, on
demand, and keeps nothing. Everything printed of what was said is scrubbed of secret-looking
tokens first; only `messages --raw` prints them as written. Vessa does not judge what a message
means: that belongs to whoever reads its output.

## The document

One JSON document, streamed: each message is written as soon as its transcript is read, so
memory holds one transcript at a time. It opens with its first message — a run that fails
before one leaves **nothing** on stdout — and one that fails after ends it with its `error`.

| Field | Type | Meaning |
| --- | --- | --- |
| `schema` | string | always `vessa-messages.v1` |
| `messages` | array | one entry per message, in file order (below) |
| `sessions` | array | each transcript read, with copies of one session as one entry (below) |
| `coverage` | object | what was read and why each other user turn is not listed (below) |
| `warnings` | array of strings | source warnings |
| `commit` | object | present with `--commit REV`: the commit read for, its `Agent-Session` trailers and the window they select (`after` / `until`) |
| `redacted` | number \| null | how many secret-looking tokens were redacted, in all; null under `--raw` |
| `redacted_by_rule` | object \| null | the same, by rule (`{ rule: count }`); null under `--raw` |
| `error` | string | present only when a run failed after its first message — in place of `sessions`, `coverage` and `warnings`, so its messages are only those read before the failure; exits 1 |

## `messages` entries

| Field | Type | Meaning |
| --- | --- | --- |
| `agent` | string | the agent that ran the session |
| `session` | string | the native session id (a Claude subagent's is `<session>/<agentId>`) |
| `parent` | string \| null | the session it descends from |
| `kind` | string | `message` (typed into the conversation), `queued` (typed while the agent worked, handed over mid-turn), `answer` (a person's answer to the agent's question tool, with `question`), `rejection` (the reason given for rejecting a tool call), `task` (the task typed into a launch prompt — see below) |
| `id` | string \| null | the native id of the record it was read from, where the agent writes one |
| `at` | string \| null | when it was said, RFC 3339 |
| `cwd` | string | the record's folder (the turn's for Codex, else the session's) |
| `text` | string | the words, without the `<system-reminder>` blocks a harness writes into them; scrubbed unless `--raw` |
| `question` | string \| null | the question an `answer` answers |
| `reply` | object \| null | the agent turn the message follows: `text` (at most the last 600 characters, starting at a word), `truncated`, `failed` (a Claude API error, a Codex error event, a pi error stop — the message answers a failure, so "try again" is a retry, not a correction), `line`; null when no agent turn came before |
| `source` | string | the transcript it was read from |
| `line` | number | the record's line in that transcript |

## `sessions` entries

`agent`, `id`, `parent`, `subagent` (a Claude Code subagent), `started_at`, `cwd`, `source`,
`headless` (every prompt in it came from a program, so no person is in it) and `messages` (how
many it gave).

## `coverage`

`transcripts`, `subagent_transcripts` (Codex subagent transcripts, counted and not read),
`unmodified_transcripts` (last written before `--since`, not read), `user_turns` (equals `human`
plus every count in `excluded` plus `earlier`, `undated` and — with `--commit` — `later`),
`human` (messages listed), `excluded` (`{ rule: count }` — why each other user turn is not
listed), `since`, `until` and `later` (with `--commit`: the window's inclusive end and the
messages after it), `undated` (messages with no time), `gaps` (sources vessa knows of and does
not read — empty, because vessa reads every source it knows of) and `limitations`.

## The `task` kind and ohjaa's briefing markers (WP-12-V, the owner's OQ-4 answer)

A launch prompt's `task` is what lies between the last `Task:` line and ohjaa's briefing. The
briefing's start is the **first whole marker line** (after trimming) that closes `-->` and
opens with either sentinel opener, whichever comes first in the text:

- `<!-- ohjaa:knowledge begin` — **ohjaa's actual block markers** (ohjaa `src/knowledge.rs`
  BLOCK_PREFIX: both `brief --write`'s BLOCK_BEGIN and the `ohjaa apply` INSTRUCTIONS_BEGIN
  open so).
- `<!-- ohjaa-briefing ` — the **legacy opener**, which no current ohjaa emits, still read as
  dual-read so a transcript written against it keeps its task cut.

Only the first whole marker line ends the task: a marker quoted again later in the briefing
does not move the end, and a marker mentioned inside a line of the task is the person's words.
Where there is no marker line at all, the first of ohjaa's briefing part-openings after a
blank line ends the task instead (`FLAG: `, `Knowledge (ohjaa, knowledge-node.v1):`, `How this
session works (ohjaa):`, `System perimeter (derived by ohjaa …`, and the other registered
openings, vessa `src/import.rs` BRIEFING); a briefing with no marker can be the task line
itself.

## Migration and legacy

None registered for the document itself. Linked session records (`ohjaa-sessions.v1`, register
E-17) link session IDs by exact agent + session ID match only, in the commands that read them;
unmatched or unreadable records produce warnings, never guesses. `messages` reads no export: a
`.json` file of linked records given via `--input` holds no messages and is skipped with a said
warning (vessa `src/import.rs:1442-1448`). Exit 4 means the list is partial (a source warning, a gap or a
session limitation, each printed to stderr). A run that fails exits 1 and never leaves a
document that reads as complete: one that fails before its first message leaves stdout empty;
one that fails after ends the document with `error` in place of `sessions`, `coverage` and
`warnings`, so its messages are only those read before the failure.

## Reads (read scope — the owner's OQ-7 answer, WP-12-V)

- **Session transcripts**, through vessa's own discovery — local only; text goes only to
  stdout, and usage exports, receipts and reports carry no message text.
- With `--commit REV`: **the commit's message and trailers**, via git (`hook::commit`); the
  trailers it selects by were written by `vessa hook prepare-commit-msg`, which reads
  **toimija's session marker** `.toimija/sessions/<id>/session.json` under `TOIMIJA_REPO_ROOT`
  or, for a session launched outside any repository, `TOIMIJA_STATE_DIR` (vessa
  `src/hook.rs:493-511`) — a cross-boundary read registered per the owner's OQ-7 answer; an
  unresolvable marker withholds the trailers, never invents them.
- A **`.json` file of linked session records** (`ohjaa-sessions.v1`) given via `--input` is
  skipped with a said warning — `messages` reads no export and links no records from one (vessa
  `src/import.rs:1442-1448`); the linking of linked records belongs to the session-listing
  commands, not to this contract.

## Rules a consumer relies on

1. Redaction is the default: `[redacted]` substitutions with the counts said in `redacted` /
   `redacted_by_rule`; `--raw` prints as written and says it counted nothing (both null).
2. A missing piece is `null`, never guessed; `coverage` accounts for every user turn read.
3. A document ended by `error` holds only the messages read before the failure — never read it
   as complete.
4. No length limit and no prefix skip list are applied: deciding which messages matter is left
   to the reader of the output.

## Vectors

vessa `src/main.rs:1072-1091` tests (redaction, mid-stream failure), `src/import.rs`
`sentinel_tests` and `tests/cli.rs` (launch-prompt and marker tests, incl. the WP-12-V pins
against ohjaa's real marker strings), `tests/line.rs`.
