use super::Snapshot;
use std::fmt::Write;

// Interpolate report strings only as escaped text, never in CSS, URLs or markup.
fn text(s: &str) -> String {
    crate::scrub::Redactions::default()
        .text(&crate::render::for_terminal(s))
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

pub(super) fn html(s: &Snapshot) -> String {
    // The clock unavailable is said in the snapshot's own time slot, never
    // a panic (CUR-008).
    let now = crate::line::now()
        .map(|now| now.format("%d %b %Y · %H:%M UTC").to_string())
        .unwrap_or_else(|| "clock unavailable".to_owned());
    let mut h = format!(
        r##"<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Leon · Vessa cockpit</title><style>{}</style></head>
<body><header><nav><strong><i aria-hidden="true"></i>Leon</strong>
<a href="#work">Work</a><a href="#sessions">Sessions</a><a href="#activity">Activity</a>
<span>Vessa &nbsp;/&nbsp; Local snapshot</span></nav></header>
<main><div class="top"><div><small>Workspace overview</small><h1>{}</h1></div>
<time>{}</time></div>"##,
        include_str!("style.css"),
        match (s.attention.len(), s.gaps.is_empty()) {
            (0, true) => "No attention items reported".into(),
            (0, false) => "Incomplete workspace view".into(),
            (1, true) => "1 item needs attention".into(),
            (n, true) => format!("{n} items need attention"),
            (n, false) => format!("At least {} to check", crate::render::many(n, "item")),
        },
        now
    );
    if !s.gaps.is_empty() {
        write!(
            h,
            "<details class=warning><summary>Partial coverage · {}<b>View</b></summary><ul>",
            crate::render::many(s.gaps.len(), "warning")
        )
        .unwrap();
        for warning in &s.gaps {
            write!(h, "<li>{}</li>", text(warning)).unwrap();
        }
        h.push_str("</ul></details>");
    }
    h.push_str("<div class=columns><div>");
    if !s.attention.is_empty() {
        h.push_str("<section><h2>Attention queue</h2><div class=rows>");
        for item in &s.attention {
            write!(h,"<details><summary><i class={}></i><span>{}<em>{}</em></span></summary><p>Inspect with <code>{}</code></p></details>",
                if item.urgent {"red"} else {"gold"},text(&item.title),text(&item.subject),item.command).unwrap();
        }
        h.push_str("</div></section>");
    }
    h.push_str("<section id=work><h2>Local branches<small>Sykli</small></h2>");
    for repo in &s.repos {
        write!(h, "<h3>{}</h3>", text(repo)).unwrap();
        if !s.branches.iter().any(|b| &b.repo == repo) {
            h.push_str("<p>No branch information to show.</p>");
        }
        for b in s.branches.iter().filter(|b| &b.repo == repo) {
            let tone = match b.proof.as_str() {
                "proven" => "mint",
                "failed" | "conflict" => "red",
                _ => "muted",
            };
            write!(h,"<details><summary><span>{}{}</span><b class={}>{}</b></summary><p>Review: {} · Approval: {}<em>Commit {}</em></p></details>",
                text(&b.name), if b.current {" <small>current</small>"} else {""},tone,text(&b.proof),text(&b.review),text(&b.approval),text(&b.commit)).unwrap();
        }
    }
    if s.repos.is_empty() {
        h.push_str("<p>No repository could be read.</p>");
    }
    h.push_str(
        "<p>Current and ahead branches against the last local base. No fetch.</p></section>
        <section id=sessions><h2>Sessions<small>Toimija</small></h2>",
    );
    if s.sessions.is_empty() {
        h.push_str("<p>No session records to show.</p>");
    }
    for (id, session) in &s.sessions {
        let (tone, label) = if session.active {
            ("mint", "active")
        } else {
            ("muted", "stale")
        };
        write!(h,"<details><summary><i class={tone}></i><span>{}<em>{} · {}</em></span><b class={tone}>{label}</b></summary><p>Session {}</p></details>",
            text(&session.program),text(&session.repos.join(", ")),text(session.work.as_deref().unwrap_or("no current branch reported")),text(id)).unwrap();
    }
    h.push_str("</section></div>");
    activity(s, &mut h);
    h.push_str("</div><footer>Private snapshot · Run <code>vessa cockpit</code> again to refresh.</footer></main></body></html>\n");
    h
}

fn activity(s: &Snapshot, h: &mut String) {
    h.push_str("<section id=activity><h2>Activity<small>UTC</small></h2><p>Retained events, newest first. Links describe runs, not proof.</p>");
    if s.events.is_empty() {
        h.push_str("<p>No retained events to show.</p></section>");
        return;
    }
    h.push_str("<fieldset><legend>Filter by source</legend><input id=all name=source type=radio checked><label for=all>All</label>");
    for (key, label) in [
        ("toimija", "Toimija"),
        ("sykli", "Sykli"),
        ("vessa", "Vessa"),
        ("ohjaa", "Ohjaa"),
    ] {
        if s.events.iter().any(|e| e.source == key) {
            write!(
                h,
                "<input id={key} name=source type=radio><label for={key}>{label}</label>"
            )
            .unwrap();
        }
    }
    h.push_str("<div class=feed>");
    for event in &s.events {
        let tone = match event.source.as_str() {
            "ohjaa" => "gold",
            "vessa" => "mint",
            "toimija" => "lilac",
            _ => "blue",
        };
        write!(h,"<details class={}><summary><time>{}<em>{}</em></time><i class={tone}></i><span>{}<em>{} · {}</em></span></summary><p>{}</p></details>",
            tone,event.at.format("%H:%M"),event.at.format("%d %b %y"),text(&event.title),text(&event.place),text(&event.source),text(&event.detail)).unwrap();
    }
    h.push_str("</div></fieldset></section>");
}
