<img src="docs/assets/vessa.svg" alt="vessa · From commit to session" width="100%">

# Which session led to this commit?

**Vessa links Git commits to coding sessions on your machine.**
When you revisit a change, you can find what you asked the agent to do.
The commit carries a pointer, not the conversation.

## Install

On macOS or Linux (including WSL), use Git and [rustup](https://rustup.rs/).
The checkout pins Rust 1.98.

```sh
git clone https://github.com/false-systems/vessa.git
(cd vessa &&
  cargo install --locked --path .)
```

Reading opencode sessions also needs `sqlite3` 3.33 or later on your
`PATH`. Native Windows is not supported.

## See it

Try the synthetic session in the checkout above. This reads the example,
not your own sessions:

```sh
vessa sessions --headers \
  --input vessa/examples/pi.jsonl
```

Look for the session ID `pi-demo` and the folder `/demo/widget`.
Here’s how an ID like that lets you look up the conversation later:

<img src="docs/assets/see-it.svg" alt="Git stores a session pointer such as pi-demo. Vessa looks up the conversation on the machine where the session ran." width="100%">

## From a commit back to what was asked

1. Run `vessa hook install` in the project you work on. Install once per
   clone, across all its worktrees. It won't replace someone else's hook.
2. Work with your agent. On a commit made with `git commit -m` or `-F`,
   the hook looks for sessions active in this clone since the parent commit.
   An editor-only `git commit` gets no automatic pointers.
3. After the commit, inspect its message with `git log -1`. If it has an
   `Agent-Session` trailer, run `vessa messages --commit HEAD` locally to
   see what people typed in the named sessions.

**Visible when you push:** each trailer lists the agent, session ID,
message count and time. Vessa records a local trace only after the commit
succeeds. Neither hook blocks the commit. A match tells you a session was
active, not that it wrote a particular line.

<details>
<summary>Which Sykli check belongs to the commit?</summary>

Inside a Toimija launch, a trace links automatically when there is one
valid concluded check for that work. After retries, set `VESSA_CHECK_RUN`
on the commit command to the exact `run` ID from the receipt. Without
a unique match or a valid selection, the link stays empty. A trace is not
proof that a check passed. [How to select a run](docs/reference.md#link-a-check-to-the-commit).

</details>

## Use

| To see | Run |
| --- | --- |
| Local session IDs and their relationships | `vessa sessions --headers` |
| Activity, checks, open work and gaps | `vessa digest` |
| Only the last saved snapshot, without collecting | `vessa digest --no-collect` |
| [Local Leon dashboard](docs/reference.md#the-cockpit) for this checkout | `vessa cockpit --output "$HOME/leon.html"` |

## With a team

Preview the separate team record with `vessa share --dry-run`.
It includes Git identity, session IDs, times, agents, branches, subagents
and coverage, but no prompts, file paths or model names. If you choose
to share it, `vessa share` pushes metadata under `refs/vessa/traces/`.
`vessa team --by week` fetches the shared records.

## Limits

Vessa can't recover missing transcripts. Keep the warnings with any
report: **exit 4 means partial coverage**. Vessa doesn't count tokens.
`collect` and [`digest`](docs/reference.md#the-digest) can contact GitHub.
Treat local output as private. [What Vessa shares](docs/reference.md#privacy).

## How it fits

<img src="docs/assets/loop.svg" alt="Toimija shows where work stopped. Sykli checks a change. Ohjaa supplies rules. Vessa traces a commit." width="100%">

Each tool works on its own. [Try one change with all four](https://github.com/false-systems/toimija/blob/main/docs/first-loop.md) or explore
[Toimija](https://github.com/false-systems/toimija),
[Sykli](https://github.com/false-systems/sykli) and
[Ohjaa](https://github.com/false-systems/ohjaa).

## More

[Reference](docs/reference.md) · [Agent guide](AGENTS.md) · [MIT licence](LICENSE)

<p align="center"><sub>Part of <a href="https://false-systems.com">False Systems</a> · computing as craft</sub></p>
