<img src="docs/assets/vessa.svg" alt="vessa: session traces and team activity" width="100%">

# vessa

Vessa links Git commits to local coding sessions. See which sessions worked on
a change, read what you asked on this machine, and share activity with a team
without publishing conversations.

## See it

Try a synthetic session from this repository:

```sh
vessa sessions --headers --input examples/pi.jsonl
```

<img src="docs/assets/see-it.svg" alt="A pi session called pi-demo, started at 11:00 UTC in /demo/widget." width="100%">

The full listing reads the rest of each transcript. Warnings and limitations
stay visible; exit 4 means the report is partial.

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

Build from source for the commands documented here. This line installs a release's prebuilt binary to `~/.local/bin`
after checking it against the release's checksums, with `v<version>` being
the release's tag:

```sh
curl -fsSL https://raw.githubusercontent.com/false-systems/vessa/main/install.sh | sh -s -- v<version>
```

Reading opencode sessions also needs the `sqlite3` command (3.33 or newer)
on your `PATH`. The other agents need nothing extra.

## Use

```sh
vessa sessions --headers   # local identities and lineage
vessa sessions --json      # include coverage and limitations
vessa line                 # today's sessions at terminal startup
vessa digest               # activity, checks, open work and gaps
```

## With a team

```sh
vessa share --dry-run  # inspect the record without writing it
vessa share            # append and push session metadata via git
vessa team --by week   # fetch the team's shared traces
```

Sharing is explicit. Each record names the Git author and session IDs, times,
agents, branches, subagents and coverage. It contains no prompts, file paths,
model names or token counts. Team history lives in `refs/vessa/traces/`.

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

<img src="docs/assets/loop.svg" alt="Toimija starts a session. Sykli checks and reviews the change. A person or a gated workflow lands it. Vessa traces the commit back to its sessions. Ohjaa records decisions." width="100%">

- **toimija** starts the session and tells the agent where the work stands.
- **sykli** runs the checks, verifies receipts and requests an independent review.
- **ohjaa** holds what agents are told, and writes it into each agent's own instruction file. A person decides it.
- **vessa** links commits to local sessions where the hook finds a match.

[Your first loop](https://github.com/false-systems/toimija/blob/main/docs/first-loop.md) walks one change through all four tools.

## Limits

Vessa does not run agents or count tokens. It cannot reconstruct missing
transcripts. A partial Sykli check does not prove a commit. See the reference
for the network access used by `collect`, `digest`, `share` and `team`.

## More

- [Reference](docs/reference.md): every command, the JSON formats, and what stays local.
- [Agent guide](AGENTS.md): for agents that work on vessa itself.
- [Licence](LICENSE): MIT.

<p align="center"><sub>Part of <a href="https://false-systems.com">False Systems</a> · computing as craft</sub></p>
