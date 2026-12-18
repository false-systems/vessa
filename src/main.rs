mod digest;
mod hook;
mod import;
mod imported;
mod line;
mod metrics;
mod model;
mod occurrence;
mod opencode;
mod render;
mod scrub;
mod team;
mod work;

use anyhow::{ensure, Context, Result};
use clap::{Parser, Subcommand};
use std::io::Write;
use std::path::PathBuf;

#[derive(Parser, Clone)]
#[command(
    name = "vessa",
    version,
    about = "Local agent token usage and conversation evidence."
)]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
    /// Native JSONL file/directory, opencode's SQLite store (read with the
    /// sqlite3 command), or an ohjaa-sessions.v1 JSON file of linked session
    /// records; repeatable.
    #[arg(long, global = true)]
    input: Vec<PathBuf>,
    #[arg(long, global = true)]
    agent: Option<String>,
    /// The agent's own session ID, not a linked record's ID.
    #[arg(long, global = true)]
    session: Option<String>,
    #[arg(long, global = true)]
    json: bool,
    /// Refresh in the foreground; for status, usage or stats. Ctrl-C stops it.
    #[arg(long, global = true, value_parser = clap::value_parser!(u64).range(1..))]
    watch: Option<u64>,
    /// Stop after this many refreshes; requires --watch.
    #[arg(long, global = true, requires = "watch", value_parser = clap::value_parser!(u64).range(1..))]
    samples: Option<u64>,
}

#[derive(Subcommand, Clone)]
enum Cmd {
    /// List native sessions and source coverage.
    Sessions {
        /// Each session's header alone (identity, lineage, start, folder,
        /// origin), read from a transcript's opening records only. With
        /// --json: vessa-session-headers.v1.
        #[arg(long)]
        headers: bool,
    },
    /// Token categories by session/provider/model.
    Usage {
        /// Sum deduplicated usage across native sessions for each agent/model.
        #[arg(long)]
        by_agent: bool,
    },
    /// Write a standalone, private HTML report. Refuses to overwrite.
    Report {
        #[arg(long)]
        output: PathBuf,
    },
    /// Emit one session's usage as an agent-usage.v1 receipt.
    Receipt,
    /// Current recorded usage for exactly one explicitly selected session.
    Status,
    /// Calendar usage statistics, in UTC. Weeks use ISO week years.
    Stats {
        #[arg(long, value_enum, default_value = "month")]
        period: metrics::Period,
    },
    /// Keep a usage receipt from elsewhere — an `agent-usage.v1` document
    /// exactly as `vessa receipt` writes it — in vessa's own state, one per
    /// session, so `vessa usage` and `vessa stats` count sessions that ran
    /// on another machine. Strict: only that schema, no money fields.
    /// Repeatable. Exit codes: 0 kept, 2 a file refused (the others are
    /// still kept), 1 vessa's state cannot be written.
    Import {
        /// One receipt file.
        #[arg(long = "file", required = true)]
        file: Vec<PathBuf>,
    },
    /// Copy every kept imported receipt into a directory of your choosing,
    /// with a manifest — the one part of vessa's state that cannot be re-read
    /// from anywhere. Restore by importing the files again. Exit codes: 0
    /// written, 1 the directory cannot be made or written.
    Backup {
        /// Where to write the backup.
        #[arg(long = "to", required = true)]
        to: PathBuf,
    },
    /// Render Claude Code's native status-line JSON from stdin.
    ClaudeStatusline,
    /// What happened, for the person at a terminal's opening: the agent
    /// sessions started today (UTC) and their usage, one line, from this
    /// machine's session folders. Prints only at a terminal that is not an
    /// agent's own shell, once a day or when it changes; gaps are said,
    /// never an all-clear. Reads no git and no network, starts nothing,
    /// always exits 0.
    Line {
        /// Print now, whatever the cursor and stdout say; counts as shown.
        #[arg(long)]
        always: bool,
    },
    /// Gather what `vessa digest` reads into one snapshot: the sessions of
    /// the last seven days, with their subagents, usage and last record's
    /// time, and the sources' warnings; the work those sessions did, as
    /// other programs on this machine judge it; and the team's open pull
    /// requests, from one question to GitHub. One collect at a time. Exit
    /// codes: 0 all read, 4 partial, 1 the snapshot could not be written.
    ///
    /// The work: one `git rev-parse --show-toplevel --git-common-dir` per
    /// folder the sessions ran in (the worktrees of one clone are one
    /// repository); per repository found, `sykli status --json` for its
    /// remote's default branch and `sykli status --commit` for that
    /// commit's proof; and
    /// the proposal files in ohjaa's state that `ohjaa review --list` takes
    /// up. The team's work: one
    /// `gh api search/issues` for the open pull requests of those repositories'
    /// GitHub owners (read from each clone's `origin`), its only network
    /// use. Partial (exit 4, said on stderr): a session read only in part
    /// or not placed in time, a source warning, a repository sykli could
    /// not be asked about or could not judge (except a commit with no
    /// contract, shown with sykli's reason), proposals that could not be
    /// counted, or GitHub not read.
    Collect {
        /// Started by `digest`: says nothing.
        #[arg(long, hide = true)]
        background: bool,
    },
    /// What happened since the last digest (or `--since`, which moves no
    /// cursor): one line per session, a day at a time, who is live on this
    /// machine, the team's open pull requests on GitHub, and the gaps said
    /// as gaps. Collects first when the snapshot is old (that collect asks
    /// GitHub, as `vessa collect` does),
    /// waiting at most 10 s; past that it shows the old snapshot, says how
    /// old it is, and the collect goes on in the background (with --json:
    /// collect_pending and snapshot_age_seconds). Exit codes: 0 all read, 4
    /// partial, its refresh failed (the collect ended without a snapshot or
    /// could not start), or nothing collected.
    Digest {
        /// Show everything since then instead (`7d`, `24h`, a date or an
        /// RFC 3339 time); the cursor does not move.
        #[arg(long, value_parser = crate::since)]
        since: Option<chrono::DateTime<chrono::FixedOffset>>,
        /// Use the snapshot as it is, however old.
        #[arg(long)]
        no_collect: bool,
    },
    /// The messages people typed into agent sessions, each with the agent
    /// reply it follows; harness, tool, subagent and headless turns are
    /// counted by rule, not listed. Every secret-looking token in what is
    /// printed becomes [redacted], and how many were is said. With --json:
    /// vessa-messages.v1.
    Messages {
        /// Only messages from this time on: RFC 3339, a UTC date
        /// (YYYY-MM-DD), or an age such as 7d or 12h.
        #[arg(long)]
        since: Option<String>,
        /// Print secret-looking tokens as written, not redacted; said on
        /// stderr. Nothing else turns the scrub off.
        #[arg(long)]
        raw: bool,
        /// The messages of the sessions this commit's Agent-Session
        /// trailers name, typed after its parent and up to it; a session
        /// not on this machine is said to be.
        #[arg(long, value_name = "REV", conflicts_with = "since")]
        commit: Option<String>,
    },
    /// Pointers from commits to the agent sessions that made them.
    Hook {
        #[command(subcommand)]
        hook: HookCmd,
    },
    /// Share your usage in this repository with its team: the numbers of
    /// your sessions recorded in this clone's worktrees, or that touched
    /// files in them, new or changed since you last shared, added to
    /// refs/vessa/usage/ and pushed. The record holds your git user.name and
    /// user.email, and per session its agent, session id, times, branch,
    /// subagent ids, provider and model names, token counts and limitation
    /// kinds; never what anyone wrote, a path or the machine's name. With
    /// --json or --dry-run: the vessa-team-usage.v1 record.
    Share {
        /// The remote to push to.
        #[arg(long, default_value = "origin")]
        remote: String,
        /// Keep the share in this clone; do not push it.
        #[arg(long)]
        no_push: bool,
        /// Print the record that would be written, and change nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// What the team shared in this repository: each person's sessions, the
    /// latest record of each from their shares' history, with a team total.
    /// Reads only what was shared. With --json: vessa-team.v1.
    Team {
        /// The remote to fetch shares from.
        #[arg(long, default_value = "origin")]
        remote: String,
        /// Read only the shares this clone already has; do not fetch.
        #[arg(long)]
        no_fetch: bool,
        /// Group by agent, model, week (ISO, of a session's start, in UTC)
        /// or branch, instead of by person.
        #[arg(long, value_enum)]
        by: Option<team::By>,
    },
}

#[derive(Subcommand, Clone)]
enum HookCmd {
    /// Write the prepare-commit-msg and post-commit hooks into this clone's
    /// common git folder, for every worktree of it. Refuses to replace a
    /// hook that is not vessa's own.
    Install,
    /// What the hook runs: appends an Agent-Session trailer to the message
    /// for each agent session of this clone active since the commit's
    /// parent (the agent, its session id, how many messages people typed
    /// since, and when). Never words, paths or names. Never stops a commit.
    PrepareCommitMsg {
        /// The commit message file git gives the hook.
        file: PathBuf,
        /// Where the message comes from, as git says: message, template,
        /// merge, squash or commit.
        source: Option<String>,
        /// The commit a reused message comes from.
        sha: Option<String>,
    },
    /// What the post-commit hook runs: emits one session.traced occurrence
    /// per Agent-Session trailer the new commit carries. Never fails a commit
    /// that has already happened.
    PostCommit,
}

fn run(cli: Cli) -> Result<i32> {
    if let Some(seconds) = cli.watch {
        ensure!(
            matches!(
                cli.command,
                Cmd::Usage { .. } | Cmd::Status | Cmd::Stats { .. }
            ),
            "--watch supports status, usage or stats only"
        );
        let mut sample = 0u64;
        loop {
            let code = run_once(cli.clone())?;
            sample += 1;
            if cli.samples.is_some_and(|n| sample >= n) {
                return Ok(code);
            }
            std::thread::sleep(std::time::Duration::from_secs(seconds));
        }
    }
    run_once(cli)
}

fn run_once(cli: Cli) -> Result<i32> {
    if matches!(cli.command, Cmd::ClaudeStatusline) {
        // A status line that fails goes blank: input that cannot be read is
        // said on stderr, and every field shows as unknown.
        use std::io::Read;
        let mut bytes = Vec::new();
        let input = match std::io::stdin().take(1_048_577).read_to_end(&mut bytes) {
            Err(error) => Err(format!("cannot read stdin: {error}")),
            Ok(_) if bytes.len() > 1_048_576 => Err("exceeds 1 MiB".into()),
            Ok(_) => serde_json::from_slice(&bytes).map_err(|error| error.to_string()),
        }
        .unwrap_or_else(|error| {
            eprintln!("vessa: status-line input unreadable ({error}); every field is unknown");
            serde_json::Value::Null
        });
        println!("{}", metrics::claude_statusline(&input));
        return Ok(0);
    }
    if let Cmd::Import { file } = &cli.command {
        return imported::store(file);
    }
    if let Cmd::Backup { to } = &cli.command {
        return imported::backup(to);
    }
    if let Cmd::Line { always } = cli.command {
        // A line reads the agents' own folders unless told otherwise, and
        // never fails a terminal: its errors are said, and it exits 0.
        let (paths, not_installed) = match inputs(&cli) {
            Ok(found) => found,
            Err(error) => {
                eprintln!("vessa line: {error:#}");
                return Ok(0);
            }
        };
        return line::run(&paths, &not_installed, cli.json, always);
    }
    if let Cmd::Collect { background } = cli.command {
        let (paths, not_installed) = inputs(&cli)?;
        return digest::collect(&paths, &not_installed, background);
    }
    if let Cmd::Digest { since, no_collect } = &cli.command {
        let (paths, _not_installed) = inputs(&cli)?;
        return digest::digest(
            &paths,
            since.map(|since| since.to_rfc3339()).as_deref(),
            *no_collect,
            cli.json,
        );
    }
    if let Cmd::Messages { since, raw, commit } = &cli.command {
        return messages(&cli, since.as_deref(), *raw, commit.as_deref());
    }
    if let Cmd::Hook { hook } = &cli.command {
        return match hook {
            HookCmd::Install => hook::install(),
            // Never stops a commit: whatever fails is said, and it exits 0.
            HookCmd::PrepareCommitMsg { file, source, .. } => match inputs(&cli) {
                Ok((paths, _)) => Ok(hook::prepare_commit_msg(file, source.as_deref(), paths)),
                Err(error) => {
                    eprintln!("vessa: no Agent-Session pointers added: {error:#}");
                    Ok(0)
                }
            },
            HookCmd::PostCommit => match hook::post_commit() {
                Ok(code) => Ok(code),
                Err(error) => {
                    eprintln!("vessa: no occurrences written: {error:#}");
                    Ok(0)
                }
            },
        };
    }
    if let Cmd::Share {
        remote,
        no_push,
        dry_run,
    } = &cli.command
    {
        ensure!(
            cli.agent.is_none() && cli.session.is_none(),
            "share shares every session of this repository; --agent and --session do not apply"
        );
        let (paths, not_installed) = inputs(&cli)?;
        return team::share(
            &paths,
            not_installed,
            team::Share {
                remote,
                push: !no_push,
                dry_run: *dry_run,
                json: cli.json,
            },
        );
    }
    if let Cmd::Team {
        remote,
        no_fetch,
        by,
    } = &cli.command
    {
        ensure!(
            cli.input.is_empty() && cli.agent.is_none() && cli.session.is_none(),
            "team reads only what was shared, never session files; --input, --agent and --session do not apply"
        );
        return team::team(remote, !no_fetch, *by, cli.json);
    }
    if matches!(cli.command, Cmd::Status) {
        ensure!(
            !cli.input.is_empty() || cli.session.is_some(),
            "status requires --input or --session; never guesses the latest session"
        );
    }
    let headers = matches!(cli.command, Cmd::Sessions { headers: true });
    let (paths, not_installed) = inputs(&cli)?;
    let mut report = if headers {
        import::headers(&paths)?
    } else {
        import::read(&paths)?
    };
    report.warnings.extend(not_installed);
    // Receipts imported from elsewhere count with the native sessions, in
    // the commands that count. A receipt whose session is also read from
    // its transcript here is skipped, said, never counted twice.
    if matches!(cli.command, Cmd::Usage { .. } | Cmd::Stats { .. }) {
        let native: std::collections::BTreeSet<(&str, &str)> = report
            .sessions
            .iter()
            .map(|session| (session.agent.as_str(), session.id.as_str()))
            .collect();
        let mut adding = Vec::new();
        for session in imported::sessions() {
            if native.contains(&(session.agent.as_str(), session.id.as_str())) {
                eprintln!(
                    "vessa: an imported receipt of {} session {} is not counted; its transcript is read here",
                    crate::render::for_terminal(&session.agent),
                    crate::render::for_terminal(&session.id)
                );
                continue;
            }
            adding.push(session);
        }
        report.sessions.extend(adding);
    }
    if let Some(agent) = cli.agent {
        supported(&agent)?;
        report.sessions.retain(|s| s.agent == agent);
    }
    if let Some(id) = cli.session {
        // A session's subagents are part of it: its id selects them too.
        report
            .sessions
            .retain(|s| s.id == id || s.subagent_of() == Some(id.as_str()));
        // Never answer for a session with its subagents alone: its own usage
        // would be unknown, and a subagent is not the session.
        let subagents = report.sessions.iter().filter(|s| s.id != id).count();
        // A main transcript some of whose records say they are a sidechain
        // was read, but as one of its subagents.
        let taken = report.sessions.iter().find(|s| s.partly_sidechain);
        ensure!(
            report.sessions.len() > subagents,
            "native session {id} not found{}",
            match taken {
                Some(s) => format!(
                    "; its transcript {} was read as its subagent {}, because some of its records say they are a sidechain and some that they are not",
                    s.source, s.id
                ),
                None if subagents > 0 => format!(
                    "; its main transcript was not read, only {subagents} of its subagents"
                ),
                None => String::new(),
            }
        );
    }
    // Partial means a source warning or session limitation.
    let source_warnings = report.warnings.len();
    let limited = report
        .sessions
        .iter()
        .filter(|s| !s.limitations.is_empty())
        .count();
    let incomplete = source_warnings > 0 || limited > 0;
    // Every command below prints the report's warnings and limitations, and
    // the report and exports its linked session records: words from
    // transcripts and those records, scrubbed of secrets as `messages`
    // scrubs its own.
    let found = scrub::report(&mut report);
    // Imported names are untrusted terminal content, on stderr too.
    use render::for_terminal as clean;
    for warning in &report.warnings {
        eprintln!("vessa: {}", clean(warning));
    }
    match cli.command {
        Cmd::ClaudeStatusline
        | Cmd::Messages { .. }
        | Cmd::Hook { .. }
        | Cmd::Import { .. }
        | Cmd::Backup { .. }
        | Cmd::Line { .. }
        | Cmd::Collect { .. }
        | Cmd::Digest { .. }
        | Cmd::Share { .. }
        | Cmd::Team { .. } => unreachable!(),
        Cmd::Status => {
            let families = model::families(&report.sessions);
            ensure!(
                families.len() == 1,
                "status needs exactly one native session; select --session"
            );
            let family = &families[0];
            let s = family.main;
            let last_recorded = last_recorded_at(family.usage());
            if cli.json {
                let subagents = family
                    .subagents
                    .iter()
                    .map(|sub| {
                        Ok(serde_json::json!({"id":sub.id,"source":sub.source,"last_recorded_at":last_recorded_at(sub.usage.iter()),"entries":model::aggregate(sub)?}))
                    })
                    .collect::<Result<Vec<_>>>()?;
                json(
                    &serde_json::json!({"schema":"vessa-status.v2", "agent":s.agent,"session_id":s.id,"last_recorded_at":last_recorded,"entries":family.totals()?,"main_entries":model::aggregate(s)?,"subagents":subagents,"insights":work::summarize(s)?,"limitations":family.limitations(),"warnings":report.warnings}),
                )?;
            } else {
                let n = family.subagents.len();
                // pi writes no subagents.
                let scope = if s.agent == "pi" {
                    String::new()
                } else if let Some(parent) = s.subagent_of() {
                    format!(" · subagent of {parent}")
                } else {
                    match n {
                        0 => " · no subagent transcripts read".into(),
                        1 => " · totals include 1 subagent".into(),
                        n => format!(" · totals include {n} subagents"),
                    }
                };
                println!(
                    "{} {} · last recorded {}{}",
                    clean(&s.agent),
                    clean(&s.id),
                    last_recorded.as_deref().unwrap_or("unknown"),
                    clean(&scope),
                );
                let print = |indent: &str, entries: Vec<model::Entry>| {
                    if entries.is_empty() {
                        println!("{indent}usage unknown");
                    }
                    for e in entries {
                        println!("{indent}{}", render::usage_line(&e));
                    }
                };
                print("  ", family.totals()?);
                if n > 0 {
                    println!("  main transcript");
                    print("    ", model::aggregate(s)?);
                    for sub in &family.subagents {
                        println!(
                            "  subagent {} · last recorded {}",
                            clean(&sub.id),
                            last_recorded_at(sub.usage.iter())
                                .as_deref()
                                .unwrap_or("unknown")
                        );
                        if sub.usage.is_empty() && sub.counted_elsewhere > 0 {
                            println!(
                                "    no requests of its own; {} counted in another transcript",
                                sub.counted_elsewhere
                            );
                        } else {
                            print("    ", model::aggregate(sub)?);
                        }
                    }
                    println!("Commands below are the main transcript's; subagent usage is in the totals above.");
                }
                println!("{}", work::text(&work::summarize(s)?));
            }
        }
        Cmd::Stats { period } => {
            let buckets = metrics::history(&report, period)?;
            if cli.json {
                json(
                    &serde_json::json!({"schema":"vessa-statistics.v2","timezone":"UTC","buckets":buckets,"warnings":report.warnings,"limitations":report.sessions.iter().flat_map(|s| s.limitations.iter().map(move |l| format!("{}/{}: {l}",s.agent,s.id))).collect::<Vec<_>>() }),
                )?;
            } else {
                println!("Calendar usage · UTC · selected local records");
                for b in buckets {
                    println!(
                        "{} {} · {}{} · {} usage records",
                        b.period,
                        clean(&b.agent),
                        render::many(b.sessions, "session"),
                        if b.subagents > 0 {
                            format!(" · {}", render::many(b.subagents, "subagent"))
                        } else {
                            String::new()
                        },
                        b.records,
                    );
                    for e in b.entries {
                        println!("  {}", render::usage_line(&e));
                    }
                }
            }
        }
        Cmd::Report { output } => {
            let html = render::html(&report)?;
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(&output).with_context(|| {
                format!(
                    "cannot create {}; reports never overwrite existing files",
                    output.display()
                )
            })?;
            file.write_all(html.as_bytes())?;
            println!(
                "report: {} · {}",
                output.display(),
                model::counted(&report.sessions)
            );
        }
        Cmd::Receipt => {
            let families = model::families(&report.sessions);
            ensure!(
                families.len() == 1,
                "receipt needs exactly one session; select with --session"
            );
            json(&model::receipt(&families[0])?)?;
        }
        Cmd::Usage { by_agent: true } => {
            let mut groups = std::collections::BTreeMap::<&str, Vec<&model::Usage>>::new();
            for session in &report.sessions {
                groups
                    .entry(&session.agent)
                    .or_default()
                    .extend(&session.usage);
            }
            let totals = groups
                .into_iter()
                .map(|(agent, usage)| Ok((agent, model::aggregate_usage(usage.into_iter())?)))
                .collect::<Result<std::collections::BTreeMap<_, _>>>()?;
            if cli.json {
                json(&totals)?;
            } else {
                println!("Deduplicated agent totals");
                for (agent, entries) in totals {
                    println!("{}", clean(agent));
                    if entries.is_empty() {
                        println!("  usage unknown");
                    }
                    for entry in entries {
                        println!("  {}", render::usage_line(&entry));
                    }
                }
            }
        }
        Cmd::Sessions { headers: true } => {
            if cli.json {
                json(&serde_json::json!({
                    "schema": report.schema,
                    "sessions": report.sessions.iter().map(model::Session::header).collect::<Vec<_>>(),
                    "warnings": report.warnings,
                }))?;
            } else {
                for s in &report.sessions {
                    println!(
                        "{} {} · started {} · {}",
                        clean(&s.agent),
                        clean(&s.id),
                        clean(s.started_at.as_deref().unwrap_or("unknown")),
                        clean(&s.cwd)
                    );
                }
            }
        }
        Cmd::Sessions { .. } | Cmd::Usage { .. } if cli.json => {
            let mut export = serde_json::to_value(&report)?;
            // `totals` stays each transcript's own; a session's subagents are
            // named and summed with it in additive fields.
            let families: std::collections::HashMap<_, _> = model::families(&report.sessions)
                .into_iter()
                .filter(|f| !f.subagents.is_empty())
                .map(|f| ((f.main.agent.as_str(), f.main.id.as_str()), f))
                .collect();
            for (value, session) in export["sessions"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .zip(&report.sessions)
            {
                let totals = model::aggregate(session)?;
                let family = families.get(&(session.agent.as_str(), session.id.as_str()));
                let (subagents, with_subagents) = match family {
                    Some(f) => (
                        f.subagents.iter().map(|s| s.id.as_str()).collect(),
                        f.totals()?,
                    ),
                    None => (Vec::new(), totals.clone()),
                };
                value["totals"] = serde_json::to_value(totals)?;
                value["subagents"] = serde_json::to_value(subagents)?;
                value["totals_with_subagents"] = serde_json::to_value(with_subagents)?;
                value["synthetic_records"] = session.synthetic.len().into();
                value["insights"] = serde_json::to_value(work::summarize(session)?)?;
            }
            json(&export)?;
        }
        Cmd::Sessions { .. } => {
            for s in &report.sessions {
                println!(
                    "{} {} · {} usage records{} · {}",
                    clean(&s.agent),
                    clean(&s.id),
                    s.usage.len(),
                    match s.synthetic.len() {
                        0 => String::new(),
                        n => format!(" · {n} synthetic records (no usage)"),
                    },
                    clean(&s.cwd)
                );
            }
        }
        Cmd::Usage { .. } => {
            println!("Input excludes cached tokens. Unknown is not zero.");
            for s in &report.sessions {
                println!("{} {}", clean(&s.agent), clean(&s.id));
                let entries = model::aggregate(s)?;
                if entries.is_empty() {
                    println!("  usage unknown");
                }
                for e in entries {
                    println!("  {}", render::usage_line(&e));
                }
            }
        }
    }
    for s in &report.sessions {
        for limitation in &s.limitations {
            eprintln!(
                "vessa: {} {}: {}",
                clean(&s.agent),
                clean(&s.id),
                clean(limitation)
            );
        }
    }
    if let Some(said) = found.said() {
        eprintln!("vessa: {said}");
    }
    if incomplete && headers {
        // Headers read no usage, so they carry no limitations: only a
        // transcript that could not be read leaves the list partial.
        eprintln!(
            "vessa: partial session list (exit 4): {source_warnings} source {}",
            if source_warnings == 1 {
                "warning"
            } else {
                "warnings"
            },
        );
        return Ok(4);
    }
    if incomplete {
        // Last, so a long list of limitations still ends with why exit is 4.
        eprintln!(
            "vessa: partial usage evidence (exit 4): {limited} {} with limitations, {source_warnings} source {}",
            if limited == 1 { "session" } else { "sessions" },
            if source_warnings == 1 { "warning" } else { "warnings" },
        );
        return Ok(4);
    }
    Ok(0)
}

/// The paths given with `--input`, else the agents' own session folders,
/// and opencode's store unless `--agent` asks for another agent.
/// A default folder that does not exist is an agent not installed here, or
/// one that has kept no session yet: nothing to read, and no gap. A path
/// given with `--input` that does not exist is a warning, and so is the
/// folder of an agent asked for with `--agent`: what was asked for cannot
/// be read. Returns the paths to read, and those warnings.
fn inputs(cli: &Cli) -> Result<(Vec<PathBuf>, Vec<String>)> {
    if !cli.input.is_empty() {
        return Ok((cli.input.clone(), Vec::new()));
    }
    let home = PathBuf::from(std::env::var_os("HOME").context("HOME unavailable; pass --input")?);
    let mut paths = Vec::new();
    let mut warnings = Vec::new();
    let sources = [
        ("claude", home.join(".claude/projects")),
        ("codex", home.join(".codex/sessions")),
        ("pi", home.join(".pi/agent/sessions")),
    ]
    .into_iter()
    .chain(opencode::default_store().map(|store| ("opencode", store)));
    for (agent, path) in sources {
        // opencode's store is read apart from the folders: asked for another
        // agent, it is not read, so what is wrong with it cannot leave that
        // answer partial.
        if agent == "opencode" && cli.agent.as_deref().is_some_and(|asked| asked != agent) {
            continue;
        }
        // Any other failure to look, such as a folder that cannot be read,
        // is still read and reported.
        let missing = std::fs::symlink_metadata(&path)
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound);
        if !missing {
            paths.push(path);
        } else if cli.agent.as_deref() == Some(agent) {
            warnings.push(format!(
                "{agent}: not installed here ({} does not exist), so its sessions cannot be read",
                path.display()
            ));
        }
    }
    Ok((paths, warnings))
}

fn supported(agent: &str) -> Result<()> {
    ensure!(
        ["claude", "codex", "pi", "opencode"].contains(&agent),
        "unsupported agent {agent}"
    );
    Ok(())
}

/// `--since`: RFC 3339, a UTC date, or an age in days or hours.
pub(crate) fn since(text: &str) -> Result<chrono::DateTime<chrono::FixedOffset>> {
    if let Ok(time) = chrono::DateTime::parse_from_rfc3339(text) {
        return Ok(time);
    }
    if let Ok(date) = chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d") {
        return Ok(date
            .and_time(chrono::NaiveTime::MIN)
            .and_utc()
            .fixed_offset());
    }
    let unit = |suffix: char, seconds: i64| {
        text.strip_suffix(suffix)
            .and_then(|n| n.parse::<i64>().ok())
            .filter(|n| *n >= 0)
            .and_then(|n| n.checked_mul(seconds))
    };
    let age = unit('d', 86_400)
        .or_else(|| unit('h', 3_600))
        .with_context(|| {
            format!("--since {text}: expected RFC 3339, YYYY-MM-DD, or an age such as 7d or 12h")
        })?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
    let at = i64::try_from(now.as_secs())?.saturating_sub(age);
    Ok(chrono::DateTime::from_timestamp(at, 0)
        .context("--since is out of range")?
        .fixed_offset())
}

/// `vessa-messages.v1`, written as messages arrive, one a line. The document
/// opens with its first message, so a run that fails before one leaves
/// nothing on stdout, and one that fails after ends it with its `error`.
struct Document<W: Write> {
    out: W,
    written: usize,
}

impl<W: Write> Document<W> {
    fn new(out: W) -> Self {
        Document { out, written: 0 }
    }

    fn message(&mut self, m: &model::Message) -> Result<()> {
        if self.written == 0 {
            write!(
                self.out,
                "{{\"schema\":\"vessa-messages.v1\",\"messages\":["
            )?;
        } else {
            write!(self.out, ",")?;
        }
        writeln!(self.out)?;
        serde_json::to_writer(&mut self.out, m)?;
        self.written += 1;
        Ok(())
    }

    /// Ends the document with what was read, the commit read for, if any,
    /// and what was redacted (`found`; None under `--raw`).
    fn finish(
        &mut self,
        listing: &import::Listing,
        commit: Option<&serde_json::Value>,
        found: Option<&scrub::Redactions>,
    ) -> Result<()> {
        if self.written == 0 {
            write!(
                self.out,
                "{{\"schema\":\"vessa-messages.v1\",\"messages\":["
            )?;
        }
        write!(self.out, "\n],\n\"sessions\":")?;
        serde_json::to_writer(&mut self.out, &listing.sessions)?;
        write!(self.out, ",\n\"coverage\":")?;
        serde_json::to_writer(&mut self.out, &listing.coverage)?;
        write!(self.out, ",\n\"warnings\":")?;
        serde_json::to_writer(&mut self.out, &listing.warnings)?;
        if let Some(commit) = commit {
            write!(self.out, ",\n\"commit\":")?;
            serde_json::to_writer(&mut self.out, commit)?;
        }
        self.redacted(found)?;
        writeln!(self.out, "}}")?;
        self.out.flush()?;
        Ok(())
    }

    /// Ends a document the failure left open. Its messages are those read
    /// before it; without coverage, it says nothing of the rest.
    fn fail(&mut self, error: &anyhow::Error, mut found: Option<&mut scrub::Redactions>) {
        if self.written > 0 {
            let error = format!("{error:#}");
            let error = match found.as_deref_mut() {
                Some(found) => found.text(&error),
                None => error,
            };
            let _ = write!(self.out, "\n],\n\"error\":");
            let _ = serde_json::to_writer(&mut self.out, &error);
            let _ = self.redacted(found.as_deref());
            let _ = writeln!(self.out, "}}");
        }
        let _ = self.out.flush();
    }

    /// How many secret-looking tokens the document's text had redacted, in
    /// all and by rule; both null under `--raw`, which redacts nothing.
    fn redacted(&mut self, found: Option<&scrub::Redactions>) -> Result<()> {
        write!(self.out, ",\n\"redacted\":")?;
        serde_json::to_writer(&mut self.out, &found.map(scrub::Redactions::total))?;
        write!(self.out, ",\n\"redacted_by_rule\":")?;
        serde_json::to_writer(&mut self.out, &found.map(scrub::Redactions::by_rule))?;
        Ok(())
    }
}

/// One message in the plain form: where it was said, then its text,
/// scrubbed of secrets into `found` unless `--raw` (None). The reply and
/// question are not printed here, so not counted.
fn plain(
    out: &mut impl Write,
    m: &model::Message,
    found: Option<&mut scrub::Redactions>,
) -> Result<()> {
    let text = match found {
        Some(found) => std::borrow::Cow::Owned(found.text(&m.text)),
        None => std::borrow::Cow::Borrowed(m.text.as_str()),
    };
    let mut notes = String::new();
    if m.kind != "message" {
        notes.push_str(" · ");
        notes.push_str(m.kind);
    }
    if m.reply.as_ref().is_some_and(|r| r.failed) {
        notes.push_str(" · after a failed reply");
    }
    // Imported text is untrusted terminal content, where it was said too.
    use render::for_terminal as clean;
    writeln!(
        out,
        "{} {} · {} · {} · {}:{}{notes}",
        clean(&m.agent),
        clean(&m.session),
        clean(m.at.as_deref().unwrap_or("undated")),
        clean(&m.cwd),
        clean(&m.source),
        m.line,
    )?;
    for line in text.lines() {
        writeln!(out, "  {}", clean(line))?;
    }
    Ok(())
}

/// Each message is written as its transcript is read; secrets are scrubbed
/// unless the person explicitly asks for `messages --raw`. With `commit`,
/// the sessions its Agent-Session trailers name, in its window.
fn messages(cli: &Cli, from: Option<&str>, raw: bool, commit: Option<&str>) -> Result<i32> {
    if let Some(agent) = &cli.agent {
        supported(agent)?;
    }
    let commit = match commit {
        Some(rev) => {
            ensure!(
                cli.agent.is_none() && cli.session.is_none(),
                "--commit selects the sessions its Agent-Session trailers name; --agent and --session do not apply"
            );
            Some(hook::commit(rev)?)
        }
        None => None,
    };
    // The sessions the commit names, once each, and its trailers that name
    // none vessa can read.
    let mut named: Vec<(String, String)> = Vec::new();
    let mut unnamed = Vec::new();
    for (value, session) in commit.iter().flat_map(|c| &c.trailers) {
        match session {
            Some(session) if !named.contains(session) => named.push(session.clone()),
            Some(_) => {}
            None => unnamed.push(value.as_str()),
        }
    }
    let select = import::Selection {
        agent: cli.agent.clone(),
        session: cli.session.clone(),
        named: named.clone(),
        since: match &commit {
            Some(c) => Some(c.after),
            None => from.map(since).transpose()?,
        },
        until: commit.as_ref().map(|c| c.until),
    };
    let (paths, not_installed) = inputs(cli)?;
    // A commit that names no session has no messages to list.
    let nothing = commit.is_some() && named.is_empty();
    let read = |emit: &mut dyn FnMut(&model::Message) -> Result<()>| {
        if nothing {
            return Ok(import::Listing {
                coverage: model::Coverage {
                    since: select.since.map(|t| t.to_rfc3339()),
                    until: select.until.map(|t| t.to_rfc3339()),
                    later: Some(0),
                    ..Default::default()
                },
                ..Default::default()
            });
        }
        import::messages(&paths, &select, !raw, emit)
    };
    // What is redacted, by rule; None under `--raw`, which redacts nothing.
    // Each message is scrubbed as it is printed, after it was read, so the
    // rules that tell a person's messages apart see the words as written.
    let mut found = (!raw).then(scrub::Redactions::default);
    if raw {
        eprintln!("vessa: --raw: secret-looking tokens are printed as written, not redacted");
    }
    // What the commit's trailers say, as they are printed: scrubbed too.
    let said = |text: &str, found: Option<&mut scrub::Redactions>| match found {
        Some(found) => found.text(text),
        None => text.to_owned(),
    };
    // What is said of the commit beside its messages: each session it names,
    // as found here, and its trailers that name none.
    let about = |listing: &mut import::Listing, found: Option<&mut scrub::Redactions>| {
        let c = commit.as_ref()?;
        let mut found = found;
        let short = &c.id[..12.min(c.id.len())];
        for value in &unnamed {
            listing.warnings.push(format!(
                "an Agent-Session trailer of commit {short} names no session: {}",
                said(value, found.as_deref_mut())
            ));
        }
        let mut sessions = Vec::new();
        for n in &listing.named {
            let trailer = c
                .trailers
                .iter()
                .find(|(_, s)| s.as_ref() == Some(&(n.agent.clone(), n.id.clone())))
                .map(|(value, _)| said(value, found.as_deref_mut()))
                .unwrap_or_default();
            if !n.found {
                listing.warnings.push(format!(
                    "{} {}: named by commit {short}, and not among the sessions read on this machine, so its messages cannot be listed",
                    n.agent, n.id
                ));
            }
            // Anyone can write a trailer: what it names is printed scrubbed.
            sessions.push(serde_json::json!({
                "agent": said(&n.agent, found.as_deref_mut()),
                "id": said(&n.id, found.as_deref_mut()),
                "trailer": trailer, "found": n.found, "messages": n.messages,
            }));
        }
        Some(serde_json::json!({
            "id": c.id, "after": c.after.to_rfc3339(), "until": c.until.to_rfc3339(),
            "sessions": sessions,
        }))
    };
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    let listing = if cli.json {
        let mut doc = Document::new(&mut out);
        let read = read(&mut |m| match found.as_mut() {
            Some(found) => doc.message(&found.message(m)),
            None => doc.message(m),
        });
        match read {
            Ok(mut listing) => {
                listing.warnings.extend(not_installed);
                let commit = about(&mut listing, found.as_mut());
                scrubbed(&mut listing, found.as_mut());
                doc.finish(&listing, commit.as_ref(), found.as_ref())?;
                listing
            }
            Err(error) => {
                doc.fail(&error, found.as_mut());
                return Err(error);
            }
        }
    } else {
        if let Some(c) = &commit {
            writeln!(
                out,
                "Commit {}: {} named; their messages after {}, up to {}",
                &c.id[..12.min(c.id.len())],
                render::many(named.len(), "agent session"),
                c.after.to_rfc3339(),
                c.until.to_rfc3339(),
            )?;
        }
        let mut listing = read(&mut |m| plain(&mut out, m, found.as_mut()))?;
        listing.warnings.extend(not_installed);
        if let Some(commit) = about(&mut listing, found.as_mut()) {
            for s in commit["sessions"].as_array().into_iter().flatten() {
                let text = |key: &str| render::for_terminal(s[key].as_str().unwrap_or_default());
                writeln!(
                    out,
                    "{} {}: {} · committed as: {}",
                    text("agent"),
                    text("id"),
                    if s["found"] == true {
                        format!(
                            "{} in this window",
                            render::many(s["messages"].as_u64().unwrap_or(0) as usize, "message")
                        )
                    } else {
                        "not on this machine".into()
                    },
                    text("trailer"),
                )?;
            }
        }
        scrubbed(&mut listing, found.as_mut());
        let c = &listing.coverage;
        let rules = c
            .excluded
            .iter()
            .map(|(rule, n)| format!("{rule} {n}"))
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(
            out,
            "{} from {} ({} headless) · {} other user turns not listed{} · {} Codex subagent transcripts not read",
            render::many(c.human, "message"),
            render::many(
                listing.sessions.iter().filter(|s| s.messages > 0).count(),
                "session"
            ),
            listing.sessions.iter().filter(|s| s.headless).count(),
            c.excluded.values().sum::<usize>(),
            if rules.is_empty() { String::new() } else { format!(": {rules}") },
            c.subagent_transcripts,
        )?;
        if let Some(since) = &c.since {
            match (&c.until, c.later) {
                (Some(until), Some(later)) => writeln!(
                    out,
                    "after {since}, up to {until}: {} earlier, {later} later and {} undated messages not listed; {} transcripts unmodified since, not read",
                    c.earlier, c.undated, c.unmodified_transcripts
                )?,
                _ => writeln!(
                    out,
                    "after {since}: {} earlier and {} undated messages not listed; {} transcripts unmodified since, not read",
                    c.earlier, c.undated, c.unmodified_transcripts
                )?,
            }
        }
        out.flush()?;
        listing
    };
    drop(out);
    let c = &listing.coverage;
    use render::for_terminal as clean;
    for warning in listing.warnings.iter().chain(&c.gaps) {
        eprintln!("vessa: {}", clean(warning));
    }
    for limitation in &c.limitations {
        eprintln!("vessa: {}", clean(limitation));
    }
    // The document says it in `redacted`; the plain form, here.
    if let Some(said) = found.as_ref().and_then(scrub::Redactions::said) {
        if !cli.json {
            eprintln!("vessa: {said}");
        }
    }
    let gaps = listing.warnings.len() + c.gaps.len();
    if gaps + c.limitations.len() > 0 {
        eprintln!(
            "vessa: partial message list (exit 4): {gaps} source {}, {} {}",
            if gaps == 1 { "warning" } else { "warnings" },
            c.limitations.len(),
            if c.limitations.len() == 1 {
                "limitation"
            } else {
                "limitations"
            },
        );
        return Ok(4);
    }
    Ok(0)
}

/// What `messages` says of its sources, which quotes paths, ids and model
/// names from transcripts, scrubbed into `found` as the messages are;
/// untouched under `--raw` (None).
fn scrubbed(listing: &mut import::Listing, found: Option<&mut scrub::Redactions>) {
    if let Some(found) = found {
        let c = &mut listing.coverage;
        found.lines(
            listing
                .warnings
                .iter_mut()
                .chain(&mut c.gaps)
                .chain(&mut c.limitations),
        );
    }
}

/// The time of the latest usage record, so an old transcript is not taken
/// for a live balance.
fn last_recorded_at<'a>(usage: impl Iterator<Item = &'a model::Usage>) -> Option<String> {
    usage
        .filter_map(|u| u.at.as_deref())
        .filter_map(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .max()
        .map(|t| t.to_rfc3339())
}

fn json(value: &impl serde::Serialize) -> Result<()> {
    serde_json::to_writer_pretty(std::io::stdout().lock(), value)?;
    println!();
    Ok(())
}

fn main() {
    let cli = Cli::parse();
    // An error can quote what was read, or typed: scrubbed of secrets as
    // the rest is, unless `messages --raw` asked for the words as written.
    let raw = matches!(cli.command, Cmd::Messages { raw: true, .. });
    match run(cli) {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            let error = format!("{e:#}");
            let error = if raw {
                error
            } else {
                scrub::Redactions::default().text(&error)
            };
            eprintln!("vessa: {}", render::for_terminal(&error));
            std::process::exit(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(text: &str) -> model::Message {
        model::Message {
            agent: "claude".into(),
            session: "claude-demo".into(),
            parent: None,
            kind: "message",
            id: Some("u1".into()),
            at: Some("2026-09-30T09:00:00Z".into()),
            cwd: "/demo/widget".into(),
            text: text.into(),
            question: None,
            reply: None,
            source: "/demo/claude-demo.jsonl".into(),
            line: 1,
        }
    }

    #[test]
    fn a_failure_mid_stream_still_leaves_one_json_document() {
        let mut out = Vec::new();
        let mut doc = Document::new(&mut out);
        doc.message(&message("Run the checks.")).unwrap();
        doc.message(&message("Then commit.")).unwrap();
        let mut found = scrub::Redactions::default();
        let key = ["gh", "p_", "Ab3dE5gH7jK9mN1pQ3sT5vW7yZ9bC1dF3hJ5"].concat();
        doc.fail(
            &anyhow::anyhow!("transcript vanished after {key}"),
            Some(&mut found),
        );
        let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(v["schema"], "vessa-messages.v1");
        assert_eq!(v["messages"].as_array().unwrap().len(), 2);
        assert_eq!(v["error"], "transcript vanished after [redacted]");
        assert_eq!(v["redacted"], 1);
        assert_eq!(v["redacted_by_rule"], serde_json::json!({"github": 1}));
        assert!(v.get("coverage").is_none());
        // Under --raw, nothing is redacted, and the document says it counted
        // nothing.
        let mut out = Vec::new();
        let mut doc = Document::new(&mut out);
        doc.message(&message("Run the checks.")).unwrap();
        doc.fail(&anyhow::anyhow!("transcript vanished"), None);
        let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert!(v["redacted"].is_null());
        assert!(v["redacted_by_rule"].is_null());
    }

    #[test]
    fn a_failure_before_any_message_leaves_nothing() {
        let mut out = Vec::new();
        Document::new(&mut out).fail(&anyhow::anyhow!("no such session"), None);
        assert!(out.is_empty());
    }
}
