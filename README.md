<img src="docs/assets/vessa.svg" alt="vessa: Tokens counted, not guessed." width="100%">

# vessa

**vessa is a local command-line tool that reads the session files coding
agents leave on disk and reports the token usage they recorded.**

It is for someone who works with coding agents such as Claude Code, Codex, pi
or opencode and wants to know what a session, a week or a model used. You
need git and Rust to install it from source, and the sessions of at least one
of those agents on your machine.

Claude Code, Codex, pi and opencode each write their sessions in a different
format, and none of them gives you one view across all of them. vessa reads
those files where they are and counts what they recorded, by session,
provider and model. It keeps measured numbers apart from anything inferred.
A count that is missing stays unknown; it never becomes zero. Most commands
work offline. `vessa collect`, and a `vessa digest` that starts one, ask
GitHub through `gh` for the open pull requests of the GitHub owners of the
repositories your sessions worked in, so that question names those owners.
`vessa share` pushes a record of your usage in a repository to that
repository, and `vessa team` fetches what others shared (see [With a
team](#with-a-team)). Where its hook is installed and finds a session of
the clone active since a commit's parent, that commit carries pointers to
its sessions wherever you push it; a commit whose message you write in the
editor (a plain `git commit`, without `-m` or `-F`) gets none. The files it reads are
never changed.

## See it

<img src="docs/assets/see-it.svg" alt="The command vessa usage --by-agent --input examples and its output: for claude, codex and pi, one line per model with the input, output, cache-read and cache-write tokens that agent recorded." width="100%">

<details><summary>The same, as text</summary>

```console
$ vessa usage --by-agent --input examples
Deduplicated agent totals
claude
  anthropic/demo-model in=1206 out=1675 cache-read=3300 cache-write=180
codex
  openai/demo-codex in=800 out=200 cache-read=700 cache-write=0
pi
  test/demo in=700 out=250 cache-read=800 cache-write=0
  zai/demo-glm in=220 out=110 cache-read=400 cache-write=0
```

</details>

This runs on the sample sessions in `examples/`, so you can repeat it in a
clone. Each line is what that agent recorded for one model: input, output and
cache tokens, kept apart. When a session cannot be read in full, vessa says
the result is partial, names each limitation and exits with code 4.

## Install

vessa runs on macOS and Linux; CI tests it on Linux. Windows is not
supported: its tests have failed since 2026-11-12 and CI no longer runs
them, and nobody has run the Windows binary the release ships. Under WSL
it runs as the Linux program.

Today vessa builds from source with Rust. The toolchain version is pinned in
`rust-toolchain.toml` (1.98), and `rustup` installs it on the first build.

```sh
git clone https://github.com/false-systems/vessa
cd vessa
cargo install --path .
```

vessa is not on crates.io yet. Once it is published, `cargo install vessa`
installs it with Rust 1.98 or newer; until then, use the commands above.

One release is published, v0.9.0 (2026-11-12). It predates `line`,
`collect`, `digest`, `import` and `backup`: for those, build from source as
above. This line installs a release's prebuilt binary to `~/.local/bin`
after checking it against the release's checksums, with `v<version>` being
the release's tag:

```sh
curl -fsSL https://raw.githubusercontent.com/false-systems/vessa/main/install.sh | sh -s -- v<version>
```

Reading opencode sessions also needs the `sqlite3` command (3.33 or newer)
on your `PATH`. The other agents need nothing extra.

## Use

A 60-second start, from the clone:

```sh
vessa usage --by-agent --input examples  # the sample sessions, to see the shape
vessa sessions                           # your own sessions: what it found and could not read
vessa usage --by-agent                   # your token totals for each agent and model
vessa stats --period week                # the same, week by week
```

Without `--input`, vessa reads the agents' default folders under your home
folder. Pass `--input PATH` to read a specific file or directory.

```sh
vessa sessions                     # which sessions it found, and what it could not read
vessa usage --by-agent             # token totals for each agent and model
vessa stats --period week          # usage by day, week, month or year, in UTC
vessa status --session ID          # the latest recorded usage of one session
vessa report --output report.html  # a private, standalone HTML report
```

`vessa messages` lists the messages people typed, with secret-looking tokens
redacted. Add `--json` to most commands for machine-readable output, and
`--agent claude|codex|pi|opencode` to select one agent.

Exit code 0 means the evidence is complete, 4 means it is partial, and 1
means the command failed. `vessa import` exits 2 when it refuses a receipt
file.

## With a team

A team sees what its agents used through the project's own git repository,
with no server: whoever can push to it is the team. In a clone, `vessa share`
adds a record of your sessions in that repository and pushes it, never
rewriting an earlier share; `vessa team` fetches everyone's and adds them
up. A record holds your git `user.name` and `user.email`, and for each
session the agent and its own session id, start and end times, the git
branch, its subagents' ids, token counts by provider and model, and its
limitations by kind. What anyone wrote, file paths and the machine's name
are never in it.

```sh
vessa share   # a record of your sessions in this repository, pushed
vessa team    # each person's latest share, and the team total
```

## From a commit back to what was asked

With its hooks installed, a commit names the agent sessions of the clone
that were active since its parent, when the hook finds any and the
message is not one you write in the editor (a plain `git commit`, without
`-m` or `-F`, gets none), in one
`Agent-Session` trailer each: the
agent, the session's id, how many messages people typed in it, and when.
Only those pointers go out with the commit. What was typed stays on your
machine, where `vessa messages --commit` lists it. After Git accepts the
commit, Vessa records a local trace for each session in its trailers.
Neither hook stops a commit.

```sh
vessa hook install             # once per clone, for every worktree of it
vessa messages --commit HEAD   # what people typed in the sessions HEAD names
```

```text
Agent-Session: claude 8f3fa77a-5e7d-4a63-a519-d62bbb9a6b1d (3 messages, 2026-11-12 11:02–11:40 UTC)
```

## How it fits

vessa is one of four small tools for working with coding agents. Each one does
one job and works alone.

<img src="docs/assets/loop.svg" alt="A piece of work moves through five steps: start, check, review, land, deploy. toimija starts it. sykli checks and reviews it, lets it land on main only with proof and a review, and runs the deploy. ohjaa holds what agents know, and vessa counts what agents used and, where its hook is installed and finds a session, points a commit back to its sessions, unless its message is written in the editor." width="100%">

- **toimija** starts the session and tells the agent where the work stands.
- **sykli** decides whether a change may reach main: it runs the declared checks, keeps the proof and has a second agent review the change, and its hook refuses a push to main without both. Deploys run through it too.
- **ohjaa** holds what agents are told, and writes it into each agent's own instruction file. A person decides it.
- **vessa** counts what agents used and, in a clone where `vessa hook install` has run, points a commit back to the agent sessions behind it when the hook finds a session of the clone active since the commit's parent. Commits made elsewhere, with no such session, or whose message you write in the editor (a plain `git commit`, without `-m` or `-F`) carry no `Agent-Session` trailers.

[Your first loop](https://github.com/false-systems/toimija/blob/main/docs/first-loop.md) walks one change through all four tools.

## What it does not do

- It has no prices, costs, credits, budgets or limits. It counts tokens.
- It does not estimate. A number the agent did not record stays unknown.
- It sees only the session files on this machine, not other devices or a
  provider's account.
- It does not run, launch or control agents, and it runs no daemon. The one
  thing it leaves running is a collect a digest started on an old snapshot,
  until that collect ends.
- It cannot tell which machine a session ran on: nothing it records names
  a machine. What teammates are doing it takes from GitHub, not from their
  machines: the digest's `now` lists the open pull requests of the work's
  owners.

## More

- [Reference](docs/reference.md): every command, the JSON formats, and how each agent's records are counted.
- [Agent guide](AGENTS.md): for agents that work on vessa itself.
- [Licence](LICENSE): MIT.

<p align="center"><sub>Part of <a href="https://false-systems.com">False Systems</a> · computing as craft</sub></p>
