# Vessa

Run `toimija enter` first in this repository.

Rust only. Local session traces and activity reporting; no agent execution authority.
Preserve source references and unknown values. No spending features: do not import or calculate prices, currency estimates, credits or billing.
Vessa is the one reader of agent conversations: `messages` lists what people
typed, on demand, and keeps nothing. Everything Vessa prints of what was
said is scrubbed of secret-looking tokens first; only `messages --raw`
prints them as written. Vessa does not judge what a message means: that
belongs to whoever reads its output. Usage exports, receipts and reports
carry no message text.

The commit hook (`vessa hook prepare-commit-msg`) writes pointers only: one
`Agent-Session` trailer per session of the clone, placed by `share`'s rule,
active since the commit's parent, holding the agent, the agent's own
session id, how many messages people typed then (by `messages`' rules) and
when, to the minute. A commit made inside a named toimija session
(`TOIMIJA_SESSION`) whose marker names an agent vessa does not trace gets no
trailer for the active sessions rather than a false one; an unresolvable
marker withholds them too, and an operation whose agent vessa traces keeps
the rule. Never message text, a path, a user or machine name. It
never stops a commit: on any error it adds nothing, says so on stderr and
exits 0. `messages --commit` lists the words, on this machine only.

`share` never writes what anyone wrote, a path or the machine's name.
It adds, under the repository's own `refs/vessa/traces/`,
the person's sessions of the repository that are new or changed: those
recorded inside the clone's worktrees, or whose structured tool calls name
a file in them (never free text; those paths stay on the machine), with
their session ids, times, agent, coverage and branch
names, and the person's git name and email. A share never rewrites an earlier one; the ref's
history is the record. `team` reads only what was shared, never anyone's
session files.

No build dependency on any other repository. The Leon event types are vendored.
At run time `collect` (and a
`digest` that collects) asks other programs only as programs on PATH: `git
rev-parse` per session folder and `sykli status` (`--json`, then
`--commit` for the remote's default branch) per repository, and
it counts the proposal files `ohjaa review --list` takes up, not reading
ohjaa's format (a folder not there holds none; one unreadable is a gap); a program that is missing, slow or unreadable is said, never
guessed. `collect` also asks GitHub once, through `gh api search/issues`,
for the open pull requests of the work's GitHub owners: what teammates are
doing (Yair, 2026-12-02; ohjaa's digest showed it until 2026-11-12).
GitHub not read is a gap, exit 4, never "none open". No database or
daemon. That GitHub question (from `collect`, or a `digest` that
collects) names those owners. `share` and `team` use the network only
through git, only while they run, and only to push or fetch
`refs/vessa/traces/*`. Every other command works offline. opencode's SQLite store is read with the `sqlite3` command,
read-only; Vessa takes no SQLite dependency. Tests that make such a store
need `sqlite3` on PATH, and CI installs it. Never commit real transcripts or reports; use synthetic fixtures.
Validate with cargo fmt --check, cargo clippy --all-targets -- -D warnings,
and cargo test. Run the binary on a fixture before claiming completion.
`README.md` is the short introduction; detail lives in `docs/reference.md`.
Check every command and flag written in either against `vessa --help`.
The gate is `sykli run`, by this repository's own `sykli.json`: list a new
file in its tasks' inputs and run `sykli lock sykli.json`, or sykli serves
an old cached pass.
