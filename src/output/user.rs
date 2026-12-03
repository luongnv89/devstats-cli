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
use crate::style::components::{boxed, meter, table as grid, Col, Line};
use crate::style::theme::Role;
use crate::style::{round_half_up, sanitize, truncate, width, Mode};
use crate::user::UserReport;

const TEMPLATE: &str = include_str!("../../assets/user.html");
const PLACEHOLDER: &str = "__DEVSTATS_DATA__";
/// Languages drawn in the bar and legend; the rest are merged into "other".
const BAR_LANGUAGES: usize = 5;
/// Width of the label column in the highlights box.
const LABEL: usize = 14;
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

pub fn html(r: &UserReport) -> String {
    TEMPLATE.replacen(PLACEHOLDER, &embed_json(r), 1)
}

pub fn write_html(r: &UserReport, path: &Path) -> Result<()> {
    std::fs::write(path, html(r)).map_err(|e| {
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

/// The styled card: one box per section, all the same width.
pub fn table(r: &UserReport, mode: &Mode) -> String {
    let inner = mode.width.saturating_sub(4).max(20);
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
        let (lines, shown) = calendar_lines(r, mode, inner);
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
        .enumerate()
        .map(|(i, (title, lines, footer))| boxed(mode, &title, &lines, &footer, bw, (i % 4) as u8))
        .collect()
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
            Role::Grad((c as f64 / max as f64 * 100.0) as u8)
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
    let share = format!("{}% of contributions", pct(t.commits, t.contributions));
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
    rows.iter()
        .flat_map(|r| highlight(mode, r, vw, inner))
        .collect()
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
            let role = if i.kind == "achievement" {
                Role::Lead
            } else {
                Role::Accent
            };
            let mut l = Line::of(mode, role, mode.g("★", "*"));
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

fn power_lines(r: &UserReport, mode: &Mode, inner: usize) -> Vec<Line> {
    let p = &r.power;
    let mut head = Line::of(mode, Role::Lead, p.level);
    head.pad(LABEL.saturating_sub(width(p.level)).max(2));
    let cells = inner.saturating_sub(head.width + 5).clamp(5, 30);
    head.append(&meter(mode, p.score as f64, cells));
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
/// recent weeks that fit. Returns the lines and the number of weeks shown.
fn calendar_lines(r: &UserReport, mode: &Mode, inner: usize) -> (Vec<Line>, usize) {
    const UNI: [&str; 5] = ["·", "░", "▒", "▓", "█"];
    const ASCII: [&str; 5] = [".", ":", "+", "*", "#"];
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
    let mut grid = vec![vec![None::<u8>; shown]; 7];
    for (d, lvl) in &days {
        let week = ((*d - start).num_days() / 7) as usize;
        if week >= skip {
            grid[d.weekday().num_days_from_monday() as usize][week - skip] = Some(*lvl);
        }
    }

    // Month names above the first week of each month, where they fit.
    let mut header = Line::new();
    header.pad(4);
    let mut col = 0;
    for w in 0..shown {
        let monday = start + Duration::days(((w + skip) * 7) as i64);
        let label_here = (0..7).any(|i| (monday + Duration::days(i)).day() == 1) || w == 0;
        if label_here && col <= w && w + 3 <= shown {
            let sunday = monday + Duration::days(6);
            let month = if w == 0 { monday.max(first) } else { sunday };
            header.pad(w - col);
            header.push(mode, Role::Dim, &month.format("%b").to_string());
            col = w + 3;
        }
    }

    let mut lines = vec![header];
    for (row, label) in LABELS.iter().enumerate() {
        let mut l = Line::of(mode, Role::Dim, label);
        l.pad(4 - width(label));
        for cell in &grid[row] {
            match cell {
                None => {
                    l.pad(1);
                }
                Some(lvl) => {
                    let lvl = (*lvl).min(4) as usize;
                    let g = if mode.unicode() { UNI[lvl] } else { ASCII[lvl] };
                    let role = if lvl == 0 {
                        Role::Dim
                    } else {
                        Role::Grad((lvl as u8 - 1) * 33)
                    };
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
        };
        let mut r = build(
            &data,
            &Options {
                since: d("2026-01-01"),
                until: d("2026-12-31"),
                year: Some(2026),
                period: None,
                today: d("2026-12-31"),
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
        // The highlights box cuts nothing at 40 columns.
        let highlights: String = out
            .split("highlights")
            .nth(1)
            .and_then(|s| s.split("╰").next())
            .unwrap()
            .into();
        assert!(!highlights.contains('…'), "{highlights}");
    }

    #[test]
    fn narrow_calendar_keeps_the_latest_weeks() {
        let m = Mode::styled(Tier::None, Glyphs::Unicode, 40);
        let (lines, shown) = calendar_lines(&report(), &m, 36);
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
        assert_eq!(TEMPLATE.matches(PLACEHOLDER).count(), 1);
        assert!(!TEMPLATE.contains("<script src"));
        let page = html(&report());
        assert!(!page.contains(PLACEHOLDER));
        assert!(page.contains("\"login\":\"octo\""));
    }
}
