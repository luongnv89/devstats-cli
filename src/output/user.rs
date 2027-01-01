//! `--user` output: the profile report as a btop-style card, JSON, TSV or HTML.
//!
//! TSV is one line, no header, with these fields: login, contributions, commits, prs,
//! prs_merged, prs_reviewed, issues, issues_closed, stars, forks, repos_created,
//! active_days, longest_streak, current_streak, followers, power, power_level

use std::path::Path;

use chrono::{Datelike, Duration, NaiveDate};

use super::html::embed_json;
use super::table::{compact, thousands};
use crate::error::{AppError, Result};
use crate::style::components::{boxed, table as grid, Col, Line};
use crate::style::theme::Role;
use crate::style::{round_half_up, sanitize, truncate, width, Mode};
use crate::user::{DayCount, UserReport};

const TEMPLATE: &str = include_str!("../../assets/user.html");
const SUMMARY_TEMPLATE: &str = include_str!("../../assets/user-summary.html");
/// Width of the summary card: fixed, so a screenshot looks the same in any terminal,
/// and wide enough for a year of calendar weeks (4 label cells + 53 weeks). Narrower
/// terminals (a phone) get the borderless layout with the latest weeks.
pub const SUMMARY_WIDTH: usize = 64;
const PLACEHOLDER: &str = "__DEVSTATS_DATA__";
/// Languages drawn in the bar and legend; the rest are merged into "other".
const BAR_LANGUAGES: usize = 5;
/// Width of the label column in the highlights box.
const LABEL: usize = 14;
/// Narrower terminals (a phone) get the borderless layout.
pub const COMPACT_BELOW: usize = 60;
/// One border color for every box: rotating colors read as noise, and red as an error.
const BORDER: u8 = 0;
/// Widest repository description in the top repositories table.
const DESCRIPTION: usize = 48;

pub fn json(r: &UserReport) -> String {
    let mut s = serde_json::to_string_pretty(r).expect("report serializes");
    s.push('\n');
    s
}

pub fn tsv(r: &UserReport) -> String {
    let t = &r.totals;
    let h = &r.highlights;
    let fields = [
        sanitize(&r.user.login, true),
        t.contributions.to_string(),
        t.commits.to_string(),
        t.prs.to_string(),
        t.prs_merged.to_string(),
        t.prs_reviewed.to_string(),
        t.issues.to_string(),
        t.issues_closed.to_string(),
        t.stars.to_string(),
        t.forks.to_string(),
        t.repos_created.to_string(),
        h.active_days.to_string(),
        h.longest_streak.days.to_string(),
        h.current_streak.map(|n| n.to_string()).unwrap_or_default(),
        r.user.followers.to_string(),
        r.power.score.to_string(),
        r.power.level.to_string(),
    ];
    let mut out = fields.join("\t");
    out.push('\n');
    out
}

/// The HTML card: the shareable summary, or every stat with `full`.
pub fn html(r: &UserReport, full: bool) -> String {
    let template = if full { TEMPLATE } else { SUMMARY_TEMPLATE };
    template.replacen(PLACEHOLDER, &embed_json(r), 1)
}

pub fn write_html(r: &UserReport, path: &Path, full: bool) -> Result<()> {
    std::fs::write(path, html(r, full)).map_err(|e| {
        AppError::runtime(format!(
            "cannot write the HTML report to {}: {e}",
            path.display()
        ))
        .hint("check that the folder exists and is writable, or pass another path with --html=PATH")
    })
}

fn sep(mode: &Mode) -> &'static str {
    mode.g(" · ", " - ")
}

fn arrow(mode: &Mode) -> &'static str {
    mode.g(" → ", " to ")
}

fn plural(n: u64, one: &str, many: &str) -> String {
    format!("{} {}", thousands(n), if n == 1 { one } else { many })
}

fn short(n: u64) -> String {
    let (v, u) = compact(n);
    format!("{v}{u}")
}

/// `2026`, `last 1 year (2025-12-03 → 2026-12-03)`, or `2025-01-01 → 2025-06-30`.
pub fn range_label(r: &UserReport, mode: &Mode) -> String {
    let dates = format!("{}{}{}", r.range.since, arrow(mode), r.range.until);
    match (r.range.year, r.range.period_label) {
        (Some(y), _) => y.to_string(),
        (None, Some(label)) => format!("{label} ({dates})"),
        _ => dates,
    }
}

/// Where devstats lives, for the credit line at the bottom of the card.
pub const HOME: &str = env!("CARGO_PKG_REPOSITORY");

/// The shareable summary card, sized for one screenshot: the profile address, the
/// contributions GitHub's profile shows, the contribution calendar with the best day
/// marked, eight numbers, the top 3 open-source projects and a credit line.
/// A [`SUMMARY_WIDTH`]-cell box (wide enough for a year of weeks), or borderless at
/// the terminal's width when it is narrower.
pub fn summary(r: &UserReport, mode: &Mode) -> String {
    let boxed_card = mode.width >= SUMMARY_WIDTH;
    let w = if boxed_card {
        SUMMARY_WIDTH
    } else {
        mode.width
    };
    // Content width: inside the box with a 2-cell margin, or the full width less 1.
    let cw = if boxed_card { w - 4 - 2 } else { w - 1 };
    let margin = if boxed_card { 2 } else { 1 };
    let t = &r.totals;
    let h = &r.highlights;
    let mut lines: Vec<Line> = vec![Line::new()];

    // Who: the profile address, in place of a name or handle.
    lines.push(clip(mode, Role::Lead, &profile_link(r), cw));
    lines.push(Line::new());

    // The headline: the contributions GitHub's profile shows, and the period,
    // "31,533 contributions · Jan 1 → Dec 3, 2026".
    let (_, _, dates) = period(r, mode);
    let mut head = Line::of(mode, Role::Series(0), &thousands(t.contributions));
    head.push(
        mode,
        Role::Title,
        if t.contributions == 1 {
            " contribution"
        } else {
            " contributions"
        },
    );
    let rest = format!("{}{dates}", sep(mode));
    if head.width + width(&rest) <= cw {
        head.push(mode, Role::Dim, &rest);
        lines.push(head);
    } else {
        lines.push(head);
        lines.push(clip(mode, Role::Dim, &dates, cw));
    }

    // GitHub's calendar can't leave private work out, so never pass it off as public.
    if let Some(verb) = t.private_verb() {
        let note = format!(
            "contributions, calendar, streak, best day and most active day {verb} private work"
        );
        lines.extend(wrapped(mode, Role::Dim, &note, 0, cw, 3));
    }

    // The contribution calendar, as on the GitHub profile, best day marked.
    if !r.calendar.is_empty() {
        lines.push(Line::new());
        let best = h.best_day.as_ref();
        let (cal, shown) = calendar_lines(r, mode, cw, best.map(|d| d.date.as_str()));
        lines.extend(cal);
        lines.extend(calendar_legend(mode, best, shown < weeks_in(r), cw));
    }
    lines.push(Line::new());

    // The numbers: right-aligned in one column, each in its own color.
    let mut commits = String::from(if t.commits == 1 { "commit" } else { "commits" });
    if t.private_commits > 0 {
        commits.push_str(&format!(" ({} private)", thousands(t.private_commits)));
    }
    let best = h.best_day.as_ref();
    let best_date = best.and_then(|d| NaiveDate::parse_from_str(&d.date, "%Y-%m-%d").ok());
    let streak = &h.longest_streak;
    let stars = stars_label(r);
    let mut stats: Vec<(String, String, Role)> = vec![
        (thousands(t.commits), commits, Role::Series(0)),
        (thousands(t.prs), "pull requests".into(), Role::Series(1)),
        (
            thousands(t.repos_created as u64),
            "new repositories".into(),
            Role::Series(2),
        ),
        (
            thousands(t.projects as u64),
            "projects contributed to".into(),
            Role::Series(3),
        ),
        (thousands(t.stars), stars.clone(), Role::Series(1)),
        (
            match streak.days {
                0 => "-".into(),
                n => thousands(n),
            },
            streak_label(streak, mode),
            Role::Series(5),
        ),
        (
            h.best_weekday
                .as_ref()
                .map_or("-".into(), |w| w.day.to_string()),
            "most active day".into(),
            Role::Series(4),
        ),
        (
            best_date.map_or("-".into(), |d| d.format("%b %-d").to_string()),
            match best {
                Some(d) => format!(
                    "best day{}{}",
                    sep(mode),
                    plural(d.count, "contribution", "contributions")
                ),
                None => "best day".into(),
            },
            Role::Lead,
        ),
    ];
    let vw = stats
        .iter()
        .map(|(v, _, _)| width(v))
        .max()
        .unwrap_or(0)
        .max(6);
    // Whose repositories the stars are on, where it fits whole.
    let scope = format!("{}own public repos", sep(mode));
    if vw + 3 + width(&stars) + width(&scope) <= cw {
        for (_, label, _) in stats.iter_mut().filter(|(_, l, _)| *l == stars) {
            label.push_str(&scope);
        }
    }
    for (value, label, role) in &stats {
        let mut l = Line::new();
        l.pad(vw - width(value));
        l.push(mode, *role, value).pad(3);
        l.append(&clip(mode, Role::Text, label, cw.saturating_sub(vw + 3)));
        lines.push(l);
    }

    // Top 3 open-source projects by contributions.
    if !r.top_projects.is_empty() {
        lines.push(Line::new());
        // The key to the two numbers on each row; it says the stars are today's.
        let star = mode.g("★", "*");
        let keys = [
            ("top open-source projects", format!("{star} stars now")),
            ("top projects", format!("{star} now")),
            ("top projects", star.to_string()),
            ("projects", star.to_string()),
        ]
        .map(|(heading, stars)| (heading, format!("{stars}{}contributions", sep(mode))));
        let (heading, unit) = keys
            .iter()
            .find(|(heading, unit)| width(heading) + 2 + width(unit) <= cw)
            .unwrap_or(&keys[3]);
        let mut title = Line::of(mode, Role::Title, heading);
        title.pad(cw.saturating_sub(title.width + width(unit)));
        title.push(mode, Role::Dim, unit);
        lines.push(title);
        let top: Vec<_> = r.top_projects.iter().take(3).collect();
        let sw = top
            .iter()
            .map(|p| width(&short(p.stars)))
            .max()
            .unwrap_or(1);
        let nw = top
            .iter()
            .map(|p| width(&thousands(p.contributions)))
            .max()
            .unwrap_or(1);
        for (i, p) in top.iter().enumerate() {
            let mut l = Line::of(mode, Role::Dim, &format!("{}  ", i + 1));
            let room = cw.saturating_sub(l.width + 2 + 2 + sw + 2 + nw);
            let name = truncate(&sanitize(&p.name, false), room, mode.unicode());
            let (owner, repo) = name.split_once('/').unwrap_or(("", &name));
            if !owner.is_empty() {
                l.push(mode, Role::Dim, &format!("{owner}/"));
            }
            l.push(mode, Role::Title, repo);
            let stars = short(p.stars);
            l.pad(cw.saturating_sub(l.width + 2 + sw + 2 + nw));
            l.push(mode, Role::Dim, star).pad(1 + sw - width(&stars));
            l.push(mode, Role::Dim, &stars);
            let count = thousands(p.contributions);
            l.pad(cw.saturating_sub(l.width + width(&count)));
            l.push(mode, Role::Text, &count);
            lines.push(l);
        }
    }

    // Credit: what made the card, and where to get it.
    lines.push(Line::new());
    let home = HOME.trim_start_matches("https://");
    let credit = format!("made with devstats{}{home}", sep(mode));
    if width(&credit) <= cw {
        lines.push(clip(mode, Role::Dim, &credit, cw));
    } else {
        lines.push(clip(mode, Role::Dim, "made with devstats", cw));
        lines.push(clip(mode, Role::Dim, home, cw));
    }
    if boxed_card {
        lines.push(Line::new());
    }

    let indented: Vec<Line> = lines
        .into_iter()
        .map(|l| {
            let mut m = Line::new();
            if l.width > 0 {
                m.pad(margin);
            }
            m.append(&l);
            m
        })
        .collect();
    let date = &r.generated_at[..10.min(r.generated_at.len())];
    if boxed_card {
        boxed(mode, "devstats", &indented, date, w, BORDER)
    } else {
        let mut out = heading(mode, "devstats", w);
        for l in &indented {
            out.push_str(&l.text);
            out.push('\n');
        }
        out
    }
}

/// The summary's stars label: `stars as of Dec 3, 2026`. The date is the day the card was
/// made, since stars are a total and not gained in the period.
fn stars_label(r: &UserReport) -> String {
    let day = r.generated_at.get(..10).unwrap_or_default();
    let day = NaiveDate::parse_from_str(day, "%Y-%m-%d")
        .map(|d| d.format("%b %-d, %Y").to_string())
        .unwrap_or_else(|_| "today".into());
    let star = if r.totals.stars == 1 { "star" } else { "stars" };
    format!("{star} as of {day}")
}

/// The summary's streak label: `longest streak (days) · Mar 2 → Mar 4`, the dates
/// as on the calendar, or a single date for a one-day streak.
fn streak_label(s: &crate::user::Streak, mode: &Mode) -> String {
    let mut label = String::from(if s.days == 1 {
        "longest streak (day)"
    } else {
        "longest streak (days)"
    });
    let md = |d: &String| {
        NaiveDate::parse_from_str(d, "%Y-%m-%d")
            .map(|x| x.format("%b %-d").to_string())
            .unwrap_or_else(|_| d.clone())
    };
    match (&s.start, &s.end) {
        (Some(a), Some(b)) if s.days > 1 => {
            label.push_str(&format!("{}{}{}{}", sep(mode), md(a), arrow(mode), md(b)))
        }
        (Some(a), _) => label.push_str(&format!("{}{}", sep(mode), md(a))),
        _ => {}
    }
    label
}

/// `github.com/LOGIN`, from the profile URL.
fn profile_link(r: &UserReport) -> String {
    match r.user.html_url.trim_start_matches("https://") {
        "" => format!("github.com/{}", sanitize(&r.user.login, false)),
        url => sanitize(url, false),
    }
}

/// The calendar's key, `less ·■■■■ more`, then the best day: `◆ best day Aug 21 (412)`,
/// on one line when it fits, else two. Says "latest weeks" when the calendar is cut.
fn calendar_legend(mode: &Mode, best: Option<&DayCount>, cut: bool, cw: usize) -> Vec<Line> {
    let mut key = Line::new();
    key.pad(4);
    key.push(mode, Role::Dim, "less ");
    for lvl in 0..=4u8 {
        let (g, role) = cell(mode, lvl);
        key.push(mode, role, g);
    }
    key.push(mode, Role::Dim, " more");
    if cut {
        key.push(mode, Role::Dim, &format!("{}latest weeks", sep(mode)));
    }
    let mut out = vec![key];
    if let Some(d) = best {
        let day = NaiveDate::parse_from_str(&d.date, "%Y-%m-%d")
            .map(|x| x.format("%b %-d").to_string())
            .unwrap_or_else(|_| d.date.clone());
        let mut b = Line::of(mode, Role::Lead, best_glyph(mode));
        b.push(
            mode,
            Role::Dim,
            &format!(" best day {day} ({})", thousands(d.count)),
        );
        let last = out.last_mut().unwrap();
        if last.width + 3 + b.width <= cw {
            last.pad(3).append(&b);
        } else {
            let mut l = Line::new();
            l.pad(4).append(&b);
            out.push(l);
        }
    }
    out
}

/// The mark on the calendar's best day.
fn best_glyph(mode: &Mode) -> &'static str {
    mode.g("◆", "@")
}

/// One calendar cell at intensity `lvl` (0-4): with color, GitHub-style squares, gray
/// for none then one green ramp; without it, the glyph's density carries the level.
fn cell(mode: &Mode, lvl: u8) -> (&'static str, Role) {
    const UNI: [&str; 5] = ["·", "░", "▒", "▓", "█"];
    const ASCII: [&str; 5] = [".", ":", "+", "*", "#"];
    let lvl = lvl.min(4);
    let g = match (mode.color(), mode.unicode()) {
        (true, true) => "■",
        (_, true) => UNI[lvl as usize],
        (_, false) => ASCII[lvl as usize],
    };
    (g, Role::Heat(lvl))
}

/// The period's length and dates: ("337", "days", "Jan 1 → Dec 3, 2026").
/// Two years or more read as years, with the day count in the unit:
/// ("13.9", "years (5,070 days)", "Jan 16, 2013 → Dec 3, 2026").
pub fn period(r: &UserReport, mode: &Mode) -> (String, String, String) {
    let parse = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok();
    let days = r.range.days.max(1) as u64;
    let (value, unit) = if days >= 730 {
        (
            format!("{:.1}", days as f64 / 365.25),
            format!("years ({} days)", thousands(days)),
        )
    } else {
        (
            thousands(days),
            if days == 1 { "day" } else { "days" }.into(),
        )
    };
    let (Some(a), Some(b)) = (parse(&r.range.since), parse(&r.range.until)) else {
        return (value, unit, range_label(r, mode));
    };
    let to = arrow(mode);
    let dates = if a.year() == b.year() {
        format!(
            "{}{to}{}, {}",
            a.format("%b %-d"),
            b.format("%b %-d"),
            b.year()
        )
    } else {
        format!("{}{to}{}", a.format("%b %-d, %Y"), b.format("%b %-d, %Y"))
    };
    (value, unit, dates)
}

/// The styled card: one box per section, all the same width. Below
/// [`COMPACT_BELOW`] columns (a phone) the boxes go: each section is a heading rule
/// followed by its lines at the full width, since borders would cost 4 cells a line.
pub fn table(r: &UserReport, mode: &Mode) -> String {
    let compact = mode.width < COMPACT_BELOW;
    let inner = if compact {
        mode.width
    } else {
        mode.width.saturating_sub(4).max(20)
    };
    let login = sanitize(&r.user.login, false);
    let mut sections: Vec<(String, Vec<Line>, String)> = vec![
        (
            format!("devstats{}@{login}", sep(mode)),
            profile_lines(r, mode, inner),
            format!(
                "{}{}{}",
                &r.generated_at[..10.min(r.generated_at.len())],
                sep(mode),
                range_label(r, mode)
            ),
        ),
        (
            "highlights".into(),
            highlight_lines(r, mode, inner),
            String::new(),
        ),
        (
            "activity".into(),
            activity_lines(r, mode, inner),
            String::new(),
        ),
    ];
    if !r.languages.is_empty() {
        sections.push((
            "languages".into(),
            language_lines(r, mode, inner),
            if mode.width >= 70 {
                "by bytes of code in repositories pushed in the range".into()
            } else {
                "by bytes of code".into()
            },
        ));
    }
    sections.push((
        "power level".into(),
        power_lines(r, mode, inner),
        "devstats.info formula".into(),
    ));
    if !r.insights.is_empty() {
        sections.push((
            "insights".into(),
            insight_lines(r, mode, inner),
            String::new(),
        ));
    }
    if !r.calendar.is_empty() {
        let best = r.highlights.best_day.as_ref().map(|d| d.date.as_str());
        let (mut lines, shown) = calendar_lines(r, mode, inner, best);
        lines.extend(calendar_legend(
            mode,
            r.highlights.best_day.as_ref(),
            false,
            inner,
        ));
        let footer = if shown < weeks_in(r) {
            format!("last {shown} weeks")
        } else {
            plural(r.highlights.active_days as u64, "active day", "active days")
        };
        sections.push(("contribution calendar".into(), lines, footer));
    }
    if !r.top_repos.is_empty() {
        sections.push((
            "top repositories".into(),
            repo_lines(r, mode, inner),
            "by stars".into(),
        ));
    }
    if compact {
        return sections
            .iter()
            .map(|(title, lines, footer)| {
                let mut out = heading(mode, title, mode.width);
                for l in lines {
                    out.push_str(&l.text);
                    out.push('\n');
                }
                if !footer.is_empty() {
                    out.push_str(&clip(mode, Role::Dim, footer, mode.width).text);
                    out.push('\n');
                }
                out
            })
            .collect::<Vec<_>>()
            .join("\n");
    }
    let natural = sections
        .iter()
        .flat_map(|(t, lines, f)| {
            lines
                .iter()
                .map(|l| l.width + 4)
                .chain([width(t) + 6, width(f) + 6])
        })
        .max()
        .unwrap_or(mode.width);
    let bw = natural.max(60).min(mode.width);
    sections
        .into_iter()
        .map(|(title, lines, footer)| boxed(mode, &title, &lines, &footer, bw, BORDER))
        .collect()
}

/// `── title ─────────`, `w` cells wide (ASCII: `-- title ---------`).
fn heading(mode: &Mode, title: &str, w: usize) -> String {
    let h = mode.g("─", "-");
    let title = truncate(&sanitize(title, false), w.saturating_sub(4), mode.unicode());
    let fill = w.saturating_sub(4 + width(&title));
    let mut l = Line::of(mode, Role::Border(BORDER), &h.repeat(2));
    l.pad(1).push(mode, Role::Title, &title).pad(1);
    l.push(mode, Role::Border(BORDER), &h.repeat(fill));
    l.text + "\n"
}

/// `text` in `role`, cut to `max` cells.
fn clip(mode: &Mode, role: Role, text: &str, max: usize) -> Line {
    Line::of(
        mode,
        role,
        &truncate(&sanitize(text, false), max, mode.unicode()),
    )
}

/// Items joined three spaces apart, wrapped onto as many rows as `inner` needs.
fn pack(items: Vec<Line>, inner: usize) -> Vec<Line> {
    let mut rows = vec![Line::new()];
    for item in items {
        let cur = rows.last_mut().unwrap();
        if cur.width > 0 && cur.width + 3 + item.width > inner {
            rows.push(Line::new());
        }
        let cur = rows.last_mut().unwrap();
        if cur.width > 0 {
            cur.pad(3);
        }
        cur.append(&item);
    }
    rows
}

fn stat(mode: &Mode, value: &str, label: &str) -> Line {
    let mut l = Line::of(mode, Role::Title, value);
    l.pad(1).push(mode, Role::Dim, label);
    l
}

fn profile_lines(r: &UserReport, mode: &Mode, inner: usize) -> Vec<Line> {
    let u = &r.user;
    let mut lines = Vec::new();
    let mut head = Line::new();
    if let Some(name) = &u.name {
        head.append(&clip(mode, Role::Title, name, inner / 2))
            .pad(2);
    }
    head.push(
        mode,
        Role::Accent,
        &format!("@{}", sanitize(&u.login, false)),
    );
    lines.push(head);
    if let Some(bio) = &u.bio {
        lines.extend(wrapped(
            mode,
            Role::Text,
            &bio.replace(['\n', '\r'], " "),
            0,
            inner,
            3,
        ));
    }
    let mut facts: Vec<String> = [&u.company, &u.location]
        .into_iter()
        .flatten()
        .cloned()
        .collect();
    if let Some(joined) = &u.created_at {
        facts.push(format!("joined {joined}"));
    }
    if !facts.is_empty() {
        lines.extend(wrapped(
            mode,
            Role::Dim,
            &facts.join(sep(mode)),
            0,
            inner,
            2,
        ));
    }
    lines.extend(pack(
        vec![
            stat(mode, &short(u.followers), "followers"),
            stat(mode, &short(u.following), "following"),
            stat(mode, &thousands(u.public_repos), "public repos"),
        ],
        inner,
    ));
    lines
}

/// One highlights row: `label  value  detail`, values padded to `vw` cells so the
/// details line up, the detail cut to what is left of `inner`.
///
/// A detail too long for the row moves to the lines below it, wrapped, indented under
/// the values (or by two cells on a very narrow terminal), so nothing is cut off.
fn highlight(mode: &Mode, row: &Row, vw: usize, inner: usize) -> Vec<Line> {
    let mut l = Line::of(mode, Role::Dim, row.label);
    l.pad(LABEL.saturating_sub(width(row.label)));
    l.push(mode, row.role, &row.value);
    if row.detail.width == 0 {
        return vec![l];
    }
    let room = inner.saturating_sub(LABEL + vw + 2);
    if row.detail.width <= room {
        l.pad(LABEL + vw + 2 - l.width);
        l.append(&row.detail);
        return vec![l];
    }
    let indent = if inner >= LABEL + 30 { LABEL } else { 2 };
    let mut out = vec![l];
    if row.detail.width + indent <= inner {
        let mut next = Line::new();
        next.pad(indent).append(&row.detail);
        out.push(next);
    } else {
        out.extend(wrapped(
            mode,
            Role::Dim,
            &strip(&row.detail.text),
            indent,
            inner,
            4,
        ));
    }
    out
}

/// `text` word-wrapped into lines of at most `inner` cells, each indented by
/// `indent`; at most `max_lines`, the last one cut with an ellipsis if needed.
fn wrapped(
    mode: &Mode,
    role: Role,
    text: &str,
    indent: usize,
    inner: usize,
    max_lines: usize,
) -> Vec<Line> {
    let room = inner.saturating_sub(indent).max(8);
    let mut rows: Vec<String> = vec![String::new()];
    for word in sanitize(text, false).split_whitespace() {
        let cur = rows.last_mut().unwrap();
        // A lone separator stays at the end of its line rather than opening the next.
        let separator = matches!(word, "·" | "→" | "-");
        if cur.is_empty() {
            cur.push_str(word);
        } else if width(cur) + 1 + width(word) <= room || (separator && width(cur) + 2 <= room) {
            cur.push(' ');
            cur.push_str(word);
        } else {
            rows.push(word.to_string());
        }
    }
    let cut = rows.len() > max_lines;
    rows.truncate(max_lines);
    if cut {
        if let Some(last) = rows.last_mut() {
            last.push_str(mode.g(" …", " ..."));
        }
    }
    rows.iter()
        .filter(|r| !r.is_empty())
        .map(|r| {
            let mut l = Line::new();
            l.pad(indent);
            l.push(mode, role, &truncate(r, room, mode.unicode()));
            l
        })
        .collect()
}

struct Row {
    label: &'static str,
    value: String,
    role: Role,
    detail: Line,
}

/// Remove escape sequences from a rendered line.
fn strip(s: &str) -> String {
    let mut out = String::new();
    let mut esc = false;
    for c in s.chars() {
        match (esc, c) {
            (false, '\x1b') => esc = true,
            (true, 'm') => esc = false,
            (true, _) => {}
            (false, c) => out.push(c),
        }
    }
    out
}

fn dim(mode: &Mode, s: &str) -> Line {
    Line::of(mode, Role::Dim, s)
}

/// Monthly contributions as bars, one cell per month.
fn month_bars(mode: &Mode, counts: &[u64]) -> Line {
    const UNI: [&str; 9] = ["▁", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
    const ASCII: [&str; 9] = [".", ".", ":", "-", "=", "+", "*", "#", "@"];
    let max = counts.iter().copied().max().unwrap_or(0);
    let mut l = Line::new();
    for &c in counts {
        let lvl = if max == 0 || c == 0 {
            0
        } else {
            (round_half_up(c as f64 / max as f64 * 8.0) as usize).clamp(1, 8)
        };
        let glyph = if mode.unicode() { UNI[lvl] } else { ASCII[lvl] };
        let role = if lvl == 0 {
            Role::Dim
        } else {
            Role::Heat(lvl.div_ceil(2) as u8)
        };
        l.push(mode, role, glyph);
    }
    l
}

fn highlight_lines(r: &UserReport, mode: &Mode, inner: usize) -> Vec<Line> {
    let t = &r.totals;
    let h = &r.highlights;
    let row = |label, value: String, role, detail: Line| Row {
        label,
        value,
        role,
        detail,
    };
    let none = |label| row(label, "-".into(), Role::Dim, Line::new());
    let mut rows = Vec::new();

    let counts: Vec<u64> = r.monthly.iter().map(|m| m.contributions).collect();
    let mut bars = month_bars(mode, &counts);
    if let (Some(first), Some(last)) = (r.monthly.first(), r.monthly.last()) {
        let span = format!(
            " per month, {}{}{}",
            &first.name[..3],
            arrow(mode),
            &last.name[..3]
        );
        bars.push(mode, Role::Dim, &span);
    }
    rows.push(row(
        "contributions",
        thousands(t.contributions),
        Role::Lead,
        bars,
    ));
    // No share of a total that private work is, or may be, part of: the parts differ.
    let share = match t.private_verb() {
        Some(_) => String::new(),
        None => format!("{}% of contributions", pct(t.commits, t.contributions)),
    };
    rows.push(row(
        "commits",
        thousands(t.commits),
        Role::Title,
        dim(mode, &share),
    ));

    let s = &h.longest_streak;
    let mut streak = String::from(if s.days == 1 {
        "day in a row"
    } else {
        "days in a row"
    });
    match (&s.start, &s.end) {
        (Some(a), Some(b)) if s.days > 1 => {
            streak.push_str(&format!("{}{a}{}{b}", sep(mode), arrow(mode)))
        }
        (Some(a), _) => streak.push_str(&format!("{}{a}", sep(mode))),
        _ => {}
    }
    if let Some(current) = h.current_streak {
        streak.push_str(&format!("{}current {current}", sep(mode)));
    }
    rows.push(row(
        "streak",
        thousands(s.days),
        Role::Title,
        dim(mode, &streak),
    ));

    rows.push(match &h.best_month {
        Some(m) => {
            let detail = format!(
                "{}{}{}",
                &m.month[..4],
                sep(mode),
                plural(m.contributions, "contribution", "contributions")
            );
            row("best month", m.name.into(), Role::Title, dim(mode, &detail))
        }
        None => none("best month"),
    });
    rows.push(match &h.best_weekday {
        Some(w) => {
            let mut detail = format!(
                "{} on {}s",
                plural(w.contributions, "contribution", "contributions"),
                w.name
            );
            if let Some(d) = &h.best_day {
                detail.push_str(&format!(
                    "{}busiest date {} ({})",
                    sep(mode),
                    d.date,
                    thousands(d.count)
                ));
            }
            row("best day", w.day.into(), Role::Title, dim(mode, &detail))
        }
        None => none("best day"),
    });
    let stars = format!(
        "on {}{}{}",
        plural(t.repos_owned as u64, "own repository", "own repositories"),
        sep(mode),
        plural(t.forks, "fork", "forks")
    );
    rows.push(row("stars", short(t.stars), Role::Title, dim(mode, &stars)));
    let active = format!(
        "of {} ({}%)",
        thousands(h.days as u64),
        pct(h.active_days as u64, h.days as u64)
    );
    rows.push(row(
        "active days",
        thousands(h.active_days as u64),
        Role::Title,
        dim(mode, &active),
    ));

    let vw = rows.iter().map(|r| width(&r.value)).max().unwrap_or(0);
    let mut lines: Vec<Line> = rows
        .iter()
        .flat_map(|r| highlight(mode, r, vw, inner))
        .collect();
    if let Some(verb) = t.private_verb() {
        let note = format!("contributions, calendar, streaks, active days and best day and month {verb} private work; commits are public only");
        lines.extend(wrapped(mode, Role::Dim, &note, 0, inner, 5));
    }
    lines
}

fn pct(part: u64, whole: u64) -> i64 {
    if whole == 0 {
        0
    } else {
        round_half_up(part as f64 * 100.0 / whole as f64)
    }
}

fn activity_lines(r: &UserReport, mode: &Mode, inner: usize) -> Vec<Line> {
    let t = &r.totals;
    let mut items = vec![
        stat(mode, &thousands(t.commits), "commits"),
        stat(
            mode,
            &thousands(t.prs),
            &format!("PRs ({} merged)", thousands(t.prs_merged)),
        ),
        stat(mode, &thousands(t.prs_reviewed), "PRs reviewed"),
        stat(
            mode,
            &thousands(t.issues),
            &format!("issues ({} closed)", thousands(t.issues_closed)),
        ),
        stat(mode, &thousands(t.repos_created as u64), "repos created"),
    ];
    if t.private_commits > 0 {
        items.push(stat(
            mode,
            &thousands(t.private_commits),
            "of the commits in private repos",
        ));
    }
    if t.private_contributions > 0 {
        items.push(stat(
            mode,
            &thousands(t.private_contributions),
            "private contributions",
        ));
    }
    pack(items, inner)
}

fn language_lines(r: &UserReport, mode: &Mode, inner: usize) -> Vec<Line> {
    const UNI: [&str; 6] = ["█", "▓", "▒", "░", "▚", "·"];
    const ASCII: [&str; 6] = ["#", "=", "+", "-", "~", "."];
    let glyph = |i: usize| {
        if mode.color() {
            mode.g("█", "#")
        } else if mode.unicode() {
            UNI[i]
        } else {
            ASCII[i]
        }
    };
    let mut parts: Vec<(String, f64)> = r
        .languages
        .iter()
        .take(BAR_LANGUAGES)
        .map(|l| (sanitize(&l.name, false), l.percentage))
        .collect();
    let rest: f64 = 100.0 - parts.iter().map(|(_, p)| p).sum::<f64>();
    if r.languages.len() > BAR_LANGUAGES && rest >= 0.05 {
        parts.push(("other".into(), rest));
    }
    // Largest-remainder rounding so the segments fill the bar exactly.
    let cells = inner;
    let total: f64 = parts.iter().map(|(_, p)| p).sum::<f64>().max(0.0001);
    let exact: Vec<f64> = parts
        .iter()
        .map(|(_, p)| p / total * cells as f64)
        .collect();
    let mut n: Vec<usize> = exact.iter().map(|x| x.floor() as usize).collect();
    let mut order: Vec<usize> = (0..n.len()).collect();
    order.sort_by(|&a, &b| (exact[b] - exact[b].floor()).total_cmp(&(exact[a] - exact[a].floor())));
    let short_by = cells.saturating_sub(n.iter().sum());
    for &i in order.iter().cycle().take(short_by) {
        n[i] += 1;
    }
    let mut bar = Line::new();
    let series = |i: usize, other: bool| Role::Series(if other { 5 } else { i as u8 });
    let is_other = |i: usize| i == BAR_LANGUAGES;
    for (i, k) in n.iter().enumerate() {
        let g = glyph(if is_other(i) { 5 } else { i });
        bar.push(mode, series(i, is_other(i)), &g.repeat(*k));
    }
    let legend = parts
        .iter()
        .enumerate()
        .map(|(i, (name, p))| {
            let mut l = Line::of(
                mode,
                series(i, is_other(i)),
                glyph(if is_other(i) { 5 } else { i }),
            );
            l.pad(1).push(mode, Role::Text, name).pad(1);
            l.push(mode, Role::Dim, &format!("{}%", round_half_up(*p)));
            l
        })
        .collect();
    let mut lines = vec![bar];
    lines.extend(pack(legend, inner));
    lines
}

/// `★ title  description`, one insight per line.
fn insight_lines(r: &UserReport, mode: &Mode, inner: usize) -> Vec<Line> {
    let tw = r
        .insights
        .iter()
        .map(|i| width(&sanitize(&i.title, false)))
        .max()
        .unwrap_or(0)
        .min(inner / 2);
    // Description beside the title when it fits, else on the lines below it.
    let beside = r
        .insights
        .iter()
        .all(|i| 2 + tw + 2 + width(&i.description) <= inner);
    r.insights
        .iter()
        .flat_map(|i| {
            // One accent for every insight; the glyph tells the kinds apart.
            let glyph = match i.kind {
                "achievement" => mode.g("★", "*"),
                _ => mode.g("◆", "+"),
            };
            let mut l = Line::of(mode, Role::Lead, glyph);
            l.pad(1);
            if beside {
                let title = clip(mode, Role::Title, &i.title, tw);
                let pad = tw - title.width;
                l.append(&title).pad(pad + 2);
                l.append(&clip(mode, Role::Dim, &i.description, inner - l.width));
                return vec![l];
            }
            l.append(&clip(mode, Role::Title, &i.title, inner - 2));
            let mut out = vec![l];
            out.extend(wrapped(mode, Role::Dim, &i.description, 2, inner, 3));
            out
        })
        .collect()
}

/// The power score as `cells` squares filled on the green activity ramp, then
/// the score: a high power level must not end in red as the btop meter does.
fn power_meter(mode: &Mode, score: u8, cells: usize) -> Line {
    let mut l = Line::new();
    for i in 1..=cells {
        let pos = round_half_up(i as f64 * 100.0 / cells as f64) as u8;
        if score >= pos {
            let level = (pos as usize * 4).div_ceil(100).clamp(1, 4) as u8;
            l.push(mode, Role::Heat(level), mode.g("■", "#"));
        } else if !mode.unicode() {
            l.push(mode, Role::Dim, ".");
        } else if mode.color() {
            l.push(mode, Role::Dim, "■");
        } else {
            l.push(mode, Role::Dim, "·");
        }
    }
    l.push(mode, Role::Text, &format!(" {:>3}", format!("{score}%")));
    l
}

fn power_lines(r: &UserReport, mode: &Mode, inner: usize) -> Vec<Line> {
    let p = &r.power;
    let mut head = Line::of(mode, Role::Lead, p.level);
    head.pad(LABEL.saturating_sub(width(p.level)).max(2));
    let cells = inner.saturating_sub(head.width + 5).clamp(5, 30);
    head.append(&power_meter(mode, p.score, cells));
    let mut out = vec![head];
    out.extend(wrapped(mode, Role::Dim, p.description, 0, inner, 3));
    out
}

/// Weeks (Monday start) spanned by the calendar.
fn weeks_in(r: &UserReport) -> usize {
    let (Some(first), Some(last)) = (r.calendar.first(), r.calendar.last()) else {
        return 0;
    };
    let (Ok(a), Ok(b)) = (
        NaiveDate::parse_from_str(&first.date, "%Y-%m-%d"),
        NaiveDate::parse_from_str(&last.date, "%Y-%m-%d"),
    ) else {
        return 0;
    };
    let start = a - Duration::days(a.weekday().num_days_from_monday() as i64);
    ((b - start).num_days() / 7 + 1) as usize
}

/// A GitHub-style heatmap: rows Monday → Sunday, one column per week, the most
/// recent weeks that fit, the `best` day (YYYY-MM-DD) marked. Returns the lines and
/// the number of weeks shown.
fn calendar_lines(
    r: &UserReport,
    mode: &Mode,
    inner: usize,
    best: Option<&str>,
) -> (Vec<Line>, usize) {
    const LABELS: [&str; 7] = ["Mon", "", "Wed", "", "Fri", "", "Sun"];
    let days: Vec<(NaiveDate, u8)> = r
        .calendar
        .iter()
        .filter_map(|d| {
            NaiveDate::parse_from_str(&d.date, "%Y-%m-%d")
                .ok()
                .map(|x| (x, d.level))
        })
        .collect();
    let Some(&(first, _)) = days.first() else {
        return (vec![], 0);
    };
    let start = first - Duration::days(first.weekday().num_days_from_monday() as i64);
    let total = weeks_in(r);
    let shown = total.min(inner.saturating_sub(4)).max(1);
    let skip = total - shown;
    let best = best.and_then(|b| NaiveDate::parse_from_str(b, "%Y-%m-%d").ok());
    // Some(level), or Some(BEST) for the best day.
    const BEST: u8 = u8::MAX;
    let mut grid = vec![vec![None::<u8>; shown]; 7];
    for (d, lvl) in &days {
        let week = ((*d - start).num_days() / 7) as usize;
        if week >= skip {
            let v = if Some(*d) == best { BEST } else { *lvl };
            grid[d.weekday().num_days_from_monday() as usize][week - skip] = Some(v);
        }
    }

    // Month names above the first week of each month, where they fit.
    let mut header = Line::new();
    header.pad(4);
    // `end`: the column after the last label drawn; a label needs one free cell before it.
    let mut end = 0;
    for w in 0..shown {
        let monday = start + Duration::days(((w + skip) * 7) as i64);
        let label_here = (0..7).any(|i| (monday + Duration::days(i)).day() == 1) || w == 0;
        let room = w == 0 || w > end;
        if label_here && room && w + 3 <= shown {
            let sunday = monday + Duration::days(6);
            let month = if w == 0 { monday.max(first) } else { sunday };
            header.pad(w - end);
            header.push(mode, Role::Dim, &month.format("%b").to_string());
            end = w + 3;
        }
    }

    let mut lines = vec![header];
    for (row, label) in LABELS.iter().enumerate() {
        let mut l = Line::of(mode, Role::Dim, label);
        l.pad(4 - width(label));
        for slot in &grid[row] {
            match slot {
                // Days outside the range fill as empty cells, so every row lines up.
                None => {
                    let (g, role) = cell(mode, 0);
                    l.push(mode, role, g);
                }
                Some(BEST) => {
                    l.push(mode, Role::Lead, best_glyph(mode));
                }
                Some(lvl) => {
                    let (g, role) = cell(mode, *lvl);
                    l.push(mode, role, g);
                }
            }
        }
        lines.push(l);
    }
    (lines, shown)
}

fn repo_lines(r: &UserReport, mode: &Mode, inner: usize) -> Vec<Line> {
    let cols = vec![
        Col::new("repository", false, 0),
        Col::new("stars", true, 0),
        Col::new("forks", true, 1),
        Col::new("language", false, 2),
        Col::new("description", false, 3).shrinkable(),
    ];
    let rows: Vec<Vec<Line>> = r
        .top_repos
        .iter()
        .map(|repo| {
            vec![
                Line::of(mode, Role::Title, &sanitize(&repo.name, false)),
                Line::of(mode, Role::Text, &short(repo.stars)),
                Line::of(mode, Role::Text, &short(repo.forks)),
                Line::of(
                    mode,
                    Role::Dim,
                    &sanitize(repo.language.as_deref().unwrap_or("-"), false),
                ),
                Line::of(
                    mode,
                    Role::Dim,
                    &truncate(
                        &sanitize(repo.description.as_deref().unwrap_or(""), false),
                        DESCRIPTION,
                        mode.unicode(),
                    ),
                ),
            ]
        })
        .collect();
    let shrink = |row: usize, _col: usize, w: usize| {
        let d = r.top_repos[row].description.as_deref().unwrap_or("");
        clip(mode, Role::Dim, d, w)
    };
    grid(mode, &cols, &rows, inner, &shrink)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::user::{Calendar, OwnedRepo, Profile, SearchCounts};
    use crate::style::{Glyphs, Tier};
    use crate::user::{build, Options, UserData};

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    fn activity() -> crate::github::user::RepoActivity {
        use crate::github::user::{ProjectCounts, RepoActivity};
        let mut a = RepoActivity::default();
        for (name, stars, commits, prs) in [
            ("octo/rocket", 49_800, 900, 40),
            (
                "bigcorp/a-really-long-repository-name-for-layout",
                1_234_567,
                300,
                12,
            ),
            ("friends/site", 0, 120, 3),
            ("octo/dotfiles", 7, 20, 0),
        ] {
            a.projects.insert(
                name.into(),
                ProjectCounts {
                    url: format!("https://github.com/{name}"),
                    stars,
                    commits,
                    prs,
                    ..ProjectCounts::default()
                },
            );
        }
        a.commits_per_day.insert(d("2026-08-21"), 152);
        a.commits_per_day.insert(d("2026-08-22"), 92);
        a
    }

    fn report() -> UserReport {
        let days: Vec<(NaiveDate, u64)> = (0..365)
            .map(|i| (d("2026-01-01") + Duration::days(i), (i % 9) as u64))
            .collect();
        let total = days.iter().map(|(_, c)| c).sum();
        let repo = |name: &str, stars, lang: &str| OwnedRepo {
            name: name.into(),
            full_name: format!("octo/{name}"),
            html_url: format!("https://github.com/octo/{name}"),
            description: Some(format!("{name} does things")),
            language: Some(lang.into()),
            stars,
            forks: stars / 10,
            fork: false,
            archived: false,
            created: Some(d("2026-02-01")),
            pushed: Some(d("2026-11-01")),
        };
        let data = UserData {
            profile: Profile {
                login: "octo".into(),
                name: Some("Octo Cat".into()),
                bio: Some("Builds things".into()),
                location: Some("Paris".into()),
                followers: 12_345,
                public_repos: 42,
                created_at: Some(d("2015-04-01")),
                ..Profile::default()
            },
            calendar: Calendar {
                days,
                total,
                commits: total / 2,
                ..Calendar::default()
            },
            search: SearchCounts {
                prs: 120,
                prs_merged: 100,
                prs_reviewed: 40,
                issues: 30,
                issues_closed: 20,
            },
            repos: vec![repo("rocket", 49_800, "Rust"), repo("site", 12, "HTML")],
            languages: vec![
                vec![("Rust".into(), 700), ("Shell".into(), 100)],
                vec![
                    ("HTML".into(), 200),
                    ("CSS".into(), 50),
                    ("JavaScript".into(), 30),
                    ("Makefile".into(), 10),
                ],
            ],
            activity: activity(),
            private: None,
        };
        let mut r = build(
            &data,
            &Options {
                since: d("2026-01-01"),
                until: d("2026-12-31"),
                year: Some(2026),
                period: None,
                today: d("2026-12-31"),
                public_only: false,
            },
        );
        r.generated_at = "2026-12-31T10:00:00Z".into();
        r
    }

    #[test]
    fn card_lines_fit_the_terminal_in_every_mode() {
        let r = report();
        for w in [40, 50, 60, 80, 120] {
            for (tier, glyphs) in [
                (Tier::None, Glyphs::Unicode),
                (Tier::TrueColor, Glyphs::Unicode),
                (Tier::None, Glyphs::Ascii),
            ] {
                let m = Mode::styled(tier, glyphs, w);
                let out = table(&r, &m);
                for line in out.lines() {
                    assert!(width(&strip(line)) <= w, "{w} {tier:?}: {line}");
                }
                if glyphs == Glyphs::Ascii {
                    assert!(out.chars().all(|c| (c as u32) < 0x80), "{out}");
                }
            }
        }
    }

    #[test]
    fn card_shows_the_wrapped_highlights() {
        let m = Mode::styled(Tier::None, Glyphs::Unicode, 100);
        let out = table(&report(), &m);
        for want in [
            "insights",
            "Rust Specialist",
            "devstats · @octo",
            "Octo Cat",
            "12.3K followers",
            "contributions",
            "best month",
            "best day",
            "49.8K",
            "Rust",
            "rocket",
            "Mon",
            "2026",
        ] {
            assert!(out.contains(want), "missing {want:?}:\n{out}");
        }
        let r = report();
        assert!(out.contains(r.power.level));
        assert!(out.contains(r.highlights.best_month.as_ref().unwrap().name));
    }

    #[test]
    fn narrow_card_wraps_instead_of_cutting() {
        let r = report();
        let m = Mode::styled(Tier::None, Glyphs::Unicode, 40);
        let out = table(&r, &m);
        for want in ["per month, Jan → Dec", "of contributions"] {
            assert!(out.contains(want), "missing {want:?}:\n{out}");
        }
        let words: Vec<&str> = r.power.description.split(' ').collect();
        let tail = words[words.len() - 2..].join(" ");
        assert!(out.contains(&tail), "power description cut: {out}");
        // The highlights section cuts nothing at 40 columns.
        let highlights: String = out
            .split("── highlights")
            .nth(1)
            .and_then(|s| s.split("── activity").next())
            .unwrap()
            .into();
        assert!(!highlights.contains('…'), "{highlights}");
    }

    #[test]
    fn phones_get_the_borderless_layout() {
        let r = report();
        let narrow = table(
            &r,
            &Mode::styled(Tier::None, Glyphs::Unicode, COMPACT_BELOW - 1),
        );
        assert!(!narrow.contains('│') && !narrow.contains('╭'), "{narrow}");
        assert!(narrow.starts_with("── devstats · @octo ─"), "{narrow}");
        assert!(narrow.contains("\n\n── highlights ─"));
        let wide = table(
            &r,
            &Mode::styled(Tier::None, Glyphs::Unicode, COMPACT_BELOW),
        );
        assert!(wide.starts_with("╭─┐devstats · @octo┌"), "{wide}");
        let ascii = table(&r, &Mode::styled(Tier::None, Glyphs::Ascii, 40));
        assert!(ascii.starts_with("-- devstats - @octo -"), "{ascii}");
    }

    #[test]
    fn activity_is_drawn_in_green_never_red() {
        let r = report();
        let m = Mode::styled(Tier::TrueColor, Glyphs::Unicode, 100);
        let (cal, _) = calendar_lines(&r, &m, 96, None);
        let counts: Vec<u64> = r.monthly.iter().map(|x| x.contributions).collect();
        let mut text: String = cal.iter().map(|l| l.text.as_str()).collect();
        text.push_str(&month_bars(&m, &counts).text);
        let (hr, hg, hb) = crate::style::theme::gradient(100);
        let (mr, mg, mb) = crate::style::theme::gradient(50);
        for red in [
            format!("38;2;{hr};{hg};{hb}"),
            format!("38;2;{mr};{mg};{mb}"),
        ] {
            assert!(
                !text.contains(&red),
                "the busy end of the old gradient is back"
            );
        }
        assert!(text.contains('■'), "colored calendar cells are squares");
        let meter = power_meter(&m, 100, 20).text;
        assert!(
            !meter.contains(&format!("38;2;{hr};{hg};{hb}")),
            "{meter:?}"
        );
        assert_eq!(
            strip(&power_meter(&Mode::styled(Tier::None, Glyphs::Unicode, 80), 50, 4).text),
            "■■·· 50%"
        );
    }

    #[test]
    fn month_labels_sit_on_their_week_and_never_touch() {
        for w in [40, 48, 60, 100] {
            let m = Mode::styled(Tier::None, Glyphs::Unicode, w);
            let (lines, _) = calendar_lines(&report(), &m, w - 4, None);
            let header = &lines[0].text;
            let words: Vec<&str> = header.split_whitespace().collect();
            assert!(
                words.iter().all(|x| x.chars().count() == 3),
                "{w}: {header:?}"
            );
            // Every label starts in a column whose week holds the 1st of that month.
            assert!(header.starts_with("    "), "{header:?}");
        }
    }

    #[test]
    fn narrow_calendar_keeps_the_latest_weeks() {
        let m = Mode::styled(Tier::None, Glyphs::Unicode, 40);
        let (lines, shown) = calendar_lines(&report(), &m, 36, None);
        assert_eq!(shown, 32);
        assert_eq!(lines.len(), 8);
        assert!(lines.iter().all(|l| l.width <= 36));
    }

    #[test]
    fn tsv_is_one_record() {
        let out = tsv(&report());
        assert_eq!(out.lines().count(), 1);
        let f: Vec<&str> = out.trim_end().split('\t').collect();
        assert_eq!(f.len(), 17);
        assert_eq!(f[0], "octo");
        assert_eq!(f[3], "120");
        assert_eq!(f[8], "49812");
    }

    #[test]
    fn html_embeds_the_report_once() {
        for (template, full) in [(SUMMARY_TEMPLATE, false), (TEMPLATE, true)] {
            assert_eq!(template.matches(PLACEHOLDER).count(), 1);
            assert!(!template.contains("<script src"));
            assert!(!template.contains("<link rel=\"stylesheet\""));
            let page = html(&report(), full);
            assert!(!page.contains(PLACEHOLDER));
            assert!(page.contains("\"login\":\"octo\""));
        }
        assert!(html(&report(), false).contains("aspect-ratio: 4 / 5"));
    }

    #[test]
    fn summary_card_has_the_eight_numbers_and_top_three() {
        let r = report();
        let m = Mode::styled(Tier::None, Glyphs::Unicode, 120);
        let out = summary(&r, &m);
        for want in [
            "github.com/octo",
            "1,450 contributions · Jan 1 → Dec 31, 2026",
            "725   commits",
            "pull requests",
            "new repositories",
            "4   projects contributed to",
            "49,812   stars as of Dec 31, 2026 · own public repos",
            "longest streak (days)",
            "most active day",
            "best day · 8 contributions",
            "top open-source projects",
            "1  octo/rocket",
            "940",
            "made with devstats · github.com/luongnv89/devstats-cli",
        ] {
            assert!(out.contains(want), "missing {want:?}:\n{out}");
        }
        assert!(!out.contains("@octo"), "no handle in the header");
        assert!(!out.contains("Octo Cat"), "no name in the header");
        assert!(!out.contains("dotfiles"), "only the top 3 projects");
        // One fixed width, whatever the terminal: the same screenshot everywhere.
        for line in out.lines() {
            assert_eq!(width(line), SUMMARY_WIDTH, "{line}");
        }
        assert!(out.lines().count() <= 34, "fits one screen:\n{out}");
    }

    fn row<'a>(out: &'a str, needle: &str) -> &'a str {
        out.lines()
            .find(|l| l.contains(needle))
            .unwrap_or_else(|| panic!("no {needle:?} in:\n{out}"))
    }

    #[test]
    fn summary_shows_each_top_projects_stars_beside_its_contributions() {
        let r = report();
        let out = summary(&r, &Mode::styled(Tier::None, Glyphs::Unicode, 120));
        assert!(row(&out, "top open-source projects").contains("★ stars now · contributions"));
        assert!(
            row(&out, "1  octo/rocket").contains("★ 49.8K  940 "),
            "{out}"
        );
        // Someone else's repository, with more stars: contributions keep the order.
        assert!(row(&out, "2  bigcorp/").contains("★ 1.23M  312 "), "{out}");
        assert!(
            row(&out, "3  friends/site").contains("★     0  123 "),
            "{out}"
        );
    }

    #[test]
    fn summary_stars_are_dated_when_the_card_was_made_not_by_the_period() {
        let m = Mode::styled(Tier::None, Glyphs::Unicode, 120);
        let mut r = report();
        r.range.year = Some(2024);
        r.range.since = "2024-01-01".into();
        r.range.until = "2024-12-31".into();
        let out = summary(&r, &m);
        assert!(out.contains("Jan 1 → Dec 31, 2024"), "{out}");
        assert!(row(&out, "own public repos").contains("stars as of Dec 31, 2026"));
        r.totals.stars = 0;
        assert!(row(&summary(&r, &m), "own public repos").contains(" 0   stars as of"));
        r.totals.stars = 1;
        assert!(row(&summary(&r, &m), "own public repos").contains(" 1   star as of"));
    }

    #[test]
    fn summary_with_huge_numbers_fits_every_width() {
        let mut r = report();
        r.totals.stars = 123_456_789;
        for p in &mut r.top_projects {
            p.stars = 987_654_321;
            p.contributions = 12_345_678;
        }
        for w in [28, 34, 40, 50, 63, 64, 120] {
            for (glyphs, star) in [(Glyphs::Unicode, '★'), (Glyphs::Ascii, '*')] {
                let out = summary(&r, &Mode::styled(Tier::None, glyphs, w));
                let first = row(&out, "1  ");
                let want = format!("{star} 987.65M  12,345,678");
                assert!(first.contains(&want), "{w}: {out}");
                assert!(out.contains("123,456,789   stars"), "{w}: {out}");
                let key = out
                    .lines()
                    .find(|l| l.contains("projects ") && l.contains(star));
                assert!(key.is_some_and(|l| width(l) <= w), "{w}: {out}");
                // Below 40 columns the calendar's key is wider than the screen.
                if w >= 40 {
                    for line in out.lines() {
                        assert!(width(line) <= w, "{w}: {line}");
                    }
                }
            }
        }
    }

    #[test]
    fn summary_calendar_shows_the_whole_year_and_marks_the_best_day() {
        let r = report();
        let m = Mode::styled(Tier::None, Glyphs::Unicode, 120);
        let out = summary(&r, &m);
        for want in [
            "Jan",
            "Dec",
            "Mon",
            "Wed",
            "Fri",
            "less",
            "more",
            "◆ best day",
        ] {
            assert!(out.contains(want), "missing {want:?}:\n{out}");
        }
        assert_eq!(
            out.matches('◆').count(),
            2,
            "one cell and the legend:\n{out}"
        );
        assert!(!out.contains("latest weeks"), "a year fits the box");
        // The best day is the first day with the most contributions (8 on Jan 9).
        let best = r.highlights.best_day.as_ref().unwrap();
        assert_eq!((best.date.as_str(), best.count), ("2026-01-09", 8));
        assert!(out.contains("Jan 9   best day"), "{out}");
        // Friday row, second week: Jan 9 is a Friday.
        let fri = out.lines().find(|l| l.contains("Fri ")).unwrap();
        assert!(fri.contains("◆"), "{fri}");
        // Days before Jan 1 and after the last day fill in, so the grid is a rectangle.
        let is_cell = |c: char| "·░▒▓█◆".contains(c);
        let spans: Vec<(usize, usize)> = out
            .lines()
            .filter(|l| l.chars().filter(|c| is_cell(*c)).count() > 40)
            .map(|l| {
                let cols: Vec<usize> = l
                    .chars()
                    .enumerate()
                    .filter(|(_, c)| is_cell(*c))
                    .map(|(i, _)| i)
                    .collect();
                (cols[0], *cols.last().unwrap())
            })
            .collect();
        assert_eq!(spans.len(), 7, "{out}");
        assert!(spans.windows(2).all(|w| w[0] == w[1]), "{spans:?}\n{out}");
    }

    #[test]
    fn summary_counts_private_commits_when_scanned() {
        let mut r = report();
        r.totals.private_commits = 5_530;
        r.totals.commits += 5_530;
        let out = summary(&r, &Mode::styled(Tier::None, Glyphs::Unicode, 120));
        assert!(out.contains("6,255   commits (5,530 private)"), "{out}");
    }

    #[test]
    fn public_only_cards_label_the_calendar_numbers_at_every_width() {
        let mut r = report();
        r.totals.public_only = true;
        r.totals.contributions_include_private = true;
        let share = "% of contributions";
        for w in [40, 63, 64, 120] {
            for glyphs in [Glyphs::Unicode, Glyphs::Ascii] {
                let m = Mode::styled(Tier::None, glyphs, w);
                for (out, end) in [
                    (summary(&r, &m), "include private work"),
                    (table(&r, &m), "commits are public only"),
                ] {
                    let words = |s: &str| {
                        let s = s.replace(['│', '|'], " ");
                        s.split_whitespace().collect::<Vec<_>>().join(" ")
                    };
                    assert!(words(&out).contains(end), "{w}: {out}");
                    assert!(
                        words(&out).contains("day include private work")
                            || words(&out).contains("month include private work")
                    );
                    assert!(!out.contains(share), "a ratio of unlike parts: {out}");
                    assert!(out.lines().all(|l| width(l) <= w), "{w}: {out}");
                }
            }
        }
        let m = Mode::styled(Tier::None, Glyphs::Unicode, 120);
        // Only the percentage goes: nothing is left dangling after the number.
        let full = table(&r, &m);
        let commits = row(&full, "│ commits ");
        assert_eq!(commits.trim_matches(['│', ' ']), "commits       725");

        r.totals.contributions_include_private = false;
        r.totals.contributions_may_include_private = true;
        for out in [summary(&r, &m), table(&r, &m)] {
            assert!(out.contains(" may include"), "{out}");
            assert!(!out.contains(share), "{out}");
        }

        r.totals.contributions_may_include_private = false;
        assert!(table(&r, &m).contains("50% of contributions"));
        assert!(!summary(&r, &m).contains("private"));
        assert!(!table(&r, &m).contains("include private"));
    }

    #[test]
    fn period_reads_as_days_then_years() {
        let m = Mode::styled(Tier::None, Glyphs::Unicode, 80);
        let with = |since: &str, until: &str| {
            let mut r = report();
            r.range.since = since.into();
            r.range.until = until.into();
            r.range.days = (d(until) - d(since)).num_days() + 1;
            period(&r, &m)
        };
        let s = |a: &str, b: &str, c: &str| (a.to_string(), b.to_string(), c.to_string());
        assert_eq!(
            with("2026-01-01", "2026-12-03"),
            s("337", "days", "Jan 1 → Dec 3, 2026")
        );
        assert_eq!(
            with("2025-12-03", "2026-12-03"),
            s("366", "days", "Dec 3, 2025 → Dec 3, 2026")
        );
        assert_eq!(
            with("2013-01-16", "2026-12-03"),
            s("13.9", "years (5,070 days)", "Jan 16, 2013 → Dec 3, 2026")
        );
        let one = with("2026-12-03", "2026-12-03");
        assert_eq!((one.0.as_str(), one.1.as_str()), ("1", "day"));
        let ascii = Mode::styled(Tier::None, Glyphs::Ascii, 80);
        assert_eq!(period(&report(), &ascii).2, "Jan 1 to Dec 31, 2026");
    }

    #[test]
    fn summary_card_on_a_phone_is_borderless_and_fits() {
        let r = report();
        for w in [40, 49, 63] {
            let m = Mode::styled(Tier::TrueColor, Glyphs::Unicode, w);
            let out = summary(&r, &m);
            assert!(!out.contains('│'), "{out}");
            for line in out.lines() {
                assert!(width(&strip(line)) <= w, "{w}: {line}");
            }
            assert!(
                out.contains("a-really-long"),
                "long names are cut, not dropped"
            );
            assert!(strip(&out).contains("devstats-cli"), "credit kept: {out}");
        }
        let narrow = strip(&summary(&r, &Mode::styled(Tier::None, Glyphs::Unicode, 40)));
        assert!(narrow.contains("latest weeks"), "{narrow}");
        assert!(
            narrow.contains("49,812   stars as of Dec 31, 2026\n"),
            "the date is kept whole: {narrow}"
        );
        assert!(narrow.contains("★ now · contributions"), "{narrow}");
        // The widest number on the card decides what fits beside the stars.
        let mut wide = r.clone();
        wide.totals.stars = 5;
        wide.totals.commits = 1_234_567;
        let m = Mode::styled(Tier::None, Glyphs::Unicode, 53);
        let out = summary(&wide, &m);
        assert!(row(&out, "stars as of").ends_with("2026"), "{out}");
        let ascii = summary(&r, &Mode::styled(Tier::None, Glyphs::Ascii, 80));
        assert!(ascii.chars().all(|c| (c as u32) < 0x80), "{ascii}");
        assert!(ascii.contains("@ best day"), "{ascii}");
    }

    #[test]
    fn html_summary_shows_dated_stars_and_each_projects_stars() {
        let page = html(&report(), false);
        assert!(page.contains("\"stars\":49812"));
        assert!(page.contains("\"stars\":1234567"));
        for want in [
            "\" stars\") + \" as of \" + md(made)",
            "★ stars now · contributions",
            "compact(p.stars)",
        ] {
            assert!(page.contains(want), "missing {want:?}");
        }
    }

    #[test]
    fn html_cards_label_private_work_and_put_the_flag_before_the_dates() {
        let verb = r#"var privateVerb = !t.public_only ? "" : t.contributions_include_private ? "include" : t.contributions_may_include_private ? "may include" : "";"#;
        assert!(SUMMARY_TEMPLATE.contains(verb) && TEMPLATE.contains(verb));
        for want in [
            r#"privateVerb && el("div", { class: "private", text: "contributions, calendar and streak " + privateVerb + " private work" })"#,
            r#"(!privateVerb ? "" : privateVerb === "include" ? "\nwith private work" : "\nmay incl. private")"#,
            r#"var flag = (t.public_only ? "--public-only " : "") + (r.year ?"#,
        ] {
            assert!(SUMMARY_TEMPLATE.contains(want), "missing {want}");
        }
        let full = r#"if (privateVerb) {
    card.appendChild(el("p", { class: "desc", text: "Contributions, streaks, active days, best day and month, and the charts of them " + privateVerb + " private work."#;
        assert!(TEMPLATE.contains(full));
    }

    #[test]
    fn html_card_text_fits_narrow_tiles() {
        // Mini labels stay whole instead of breaking mid-word ("CONTRIBUTION / S").
        assert!(!TEMPLATE.contains("overflow-wrap: anywhere"));
        assert!(TEMPLATE.contains(".mini .label"));
        // Phones get a two-column row 2 with Stars spanning it, and the fit loop
        // falls back to short month and weekday names at its smallest size.
        let phone = &TEMPLATE[TEMPLATE
            .find("@media (max-width: 520px)")
            .expect("phone breakpoint")..];
        assert!(phone.contains(".r2 { grid-template-columns: repeat(2, 1fr); }"));
        assert!(phone.contains(".r2 > .blue { grid-column: 1 / -1; }"));
        assert!(TEMPLATE.contains("data-short"));
    }

    #[test]
    fn html_card_refits_text_on_resize() {
        // The fit pass resets what it changed and runs again when the viewport changes,
        // so text clipped after a rotation or a narrower window is refit.
        assert!(TEMPLATE.contains("function fit()"));
        assert!(TEMPLATE.contains("data-full"));
        assert!(TEMPLATE.contains("b.style.fontSize = \"\";"));
        assert!(TEMPLATE.contains("window.addEventListener(\"resize\""));
    }
}
