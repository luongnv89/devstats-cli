//! `--user`: one GitHub user's profile report (the "wrapped" view).
//!
//! The fetchers live in [`crate::github::user`]; this module turns their results into
//! the report every output format renders, including the derived highlights:
//! streaks, busiest month and weekday, calendar intensity, languages and power level.

use std::collections::BTreeMap;

use chrono::{Datelike, Duration, NaiveDate, Utc};
use serde::Serialize;

use crate::cli::Period;
use crate::github::user::{
    Calendar, OwnedRepo, PrivateCommits, Profile, RepoActivity, SearchCounts,
};

/// Repositories whose languages are read (the most recently pushed ones).
pub const LANGUAGE_REPOS: usize = 20;
/// Languages listed in the report.
const TOP_LANGUAGES: usize = 10;
/// Repositories listed in the report.
const TOP_REPOS: usize = 5;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct UserReport {
    pub tool: &'static str,
    pub version: &'static str,
    pub generated_at: String,
    pub range: UserRange,
    pub user: UserProfile,
    pub totals: UserTotals,
    pub highlights: Highlights,
    /// Contributions per calendar month in the range, oldest first.
    pub monthly: Vec<MonthCount>,
    /// Contributions per day in the range, oldest first.
    pub calendar: Vec<Day>,
    pub languages: Vec<Language>,
    pub top_repos: Vec<RepoSummary>,
    /// Short achievements and observations, devstats.info's insight rules.
    pub insights: Vec<Insight>,
    /// Public repositories the user contributed to (any owner), most contributions first.
    pub top_projects: Vec<Project>,
    pub power: Power,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct UserRange {
    /// The calendar year given with --year, or null.
    pub year: Option<i32>,
    /// The preset period, or null for --year or --since/--until.
    pub period: Option<Period>,
    pub period_label: Option<&'static str>,
    /// First day counted (the account's creation day for all time).
    pub since: String,
    /// Last day counted.
    pub until: String,
    /// Days counted, `since` and `until` included.
    pub days: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct UserProfile {
    pub login: String,
    pub name: Option<String>,
    pub avatar_url: String,
    pub html_url: String,
    pub bio: Option<String>,
    pub company: Option<String>,
    pub location: Option<String>,
    pub blog: Option<String>,
    pub twitter: Option<String>,
    pub followers: u64,
    pub following: u64,
    pub public_repos: u64,
    /// Account creation date, YYYY-MM-DD.
    pub created_at: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct UserTotals {
    /// Everything on the profile's contribution calendar in the range.
    pub contributions: u64,
    /// True when `contributions`, and so the calendar, streaks and best days, certainly
    /// include private work: GitHub named a private repository, or counted restricted
    /// contributions. Its calendar can't be filtered, not even by --public-only.
    pub contributions_include_private: bool,
    /// True when they may include private work but nothing proves it: a list was cut off,
    /// or GitHub counted contributions it lists nowhere. Never true together with
    /// `contributions_include_private`; when both are false,
    /// GitHub's own counts leave no room for any.
    pub contributions_may_include_private: bool,
    /// Contributions to private repositories the token cannot read, which GitHub gives
    /// only as a number (included in `contributions`). 0 when it can read them all.
    pub private_contributions: u64,
    /// --public-only: every count below leaves private repositories out.
    pub public_only: bool,
    /// `public_commits` + `private_commits`.
    pub commits: u64,
    /// Commits in public repositories.
    pub public_commits: u64,
    /// Commits in the private repositories the token can read: those the calendar names,
    /// plus those found by scanning (see `private_scanned`). 0 with --public-only.
    pub private_commits: u64,
    /// Whether private repositories were scanned: only with the user's own token,
    /// and not with --public-only.
    pub private_scanned: bool,
    /// Private repositories scanned for commits.
    pub private_repos_scanned: usize,
    /// Pull requests opened (Search API).
    pub prs: u64,
    /// Pull requests merged in the range.
    pub prs_merged: u64,
    /// Pull requests opened in the range that the user reviewed.
    pub prs_reviewed: u64,
    /// Review contributions on the calendar (in public repositories with --public-only).
    pub reviews: u64,
    /// Issues opened (Search API).
    pub issues: u64,
    /// The user's issues closed in the range.
    pub issues_closed: u64,
    /// Stars on the user's own repositories (all of them, not only those active in the range).
    pub stars: u64,
    pub forks: u64,
    /// Own repositories counted for stars and forks.
    pub repos_owned: usize,
    /// Own repositories created in the range (private ones too, when scanned).
    pub repos_created: usize,
    /// Repositories (any owner) with at least one commit, PR, issue or review by the
    /// user, private ones included unless --public-only.
    pub projects: usize,
}

impl UserTotals {
    /// How a --public-only report must qualify its calendar numbers: they "include" or
    /// "may include" private work. `None` when there is nothing to say. The HTML cards
    /// make the same choice from the same fields.
    pub fn private_verb(&self) -> Option<&'static str> {
        if !self.public_only {
            None
        } else if self.contributions_include_private {
            Some("include")
        } else if self.contributions_may_include_private {
            Some("may include")
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct Highlights {
    pub days: usize,
    pub active_days: usize,
    pub longest_streak: Streak,
    /// Consecutive active days up to today (or yesterday, while today is still empty);
    /// null when the range ends before today.
    pub current_streak: Option<u64>,
    pub best_day: Option<DayCount>,
    pub best_month: Option<MonthCount>,
    pub best_weekday: Option<WeekdayCount>,
    /// Contributions per weekday, Monday first.
    pub weekdays: Vec<WeekdayCount>,
    /// The day with the most commits (all repositories together).
    pub most_commits_day: Option<DayCount>,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct Streak {
    pub days: u64,
    pub start: Option<String>,
    pub end: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct DayCount {
    pub date: String,
    pub count: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct MonthCount {
    /// YYYY-MM.
    pub month: String,
    /// English month name, e.g. "September".
    pub name: &'static str,
    pub contributions: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct WeekdayCount {
    /// Mon … Sun.
    pub day: &'static str,
    pub name: &'static str,
    pub contributions: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Day {
    pub date: String,
    pub count: u64,
    /// Intensity 0-4: 0 = none, 1-4 = the quarter of active days it falls in.
    pub level: u8,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Language {
    pub name: String,
    pub bytes: u64,
    /// Share of all bytes, in percent (one decimal).
    pub percentage: f64,
    /// Repositories that use it.
    pub repos: usize,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct RepoSummary {
    pub name: String,
    pub full_name: String,
    pub html_url: String,
    pub description: Option<String>,
    pub language: Option<String>,
    pub stars: u64,
    pub forks: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Project {
    /// `owner/name`.
    pub name: String,
    pub html_url: String,
    /// Stars on the repository today, not gained in the range.
    pub stars: u64,
    pub commits: u64,
    pub prs: u64,
    pub issues: u64,
    pub reviews: u64,
    /// commits + prs + issues + reviews.
    pub contributions: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Insight {
    /// "achievement" or "notable".
    pub kind: &'static str,
    pub title: String,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Power {
    /// 0-100.
    pub score: u8,
    pub level: &'static str,
    pub description: &'static str,
}

/// Everything fetched for one user, before the report is built.
#[derive(Debug, Clone)]
pub struct UserData {
    pub profile: Profile,
    pub calendar: Calendar,
    pub search: SearchCounts,
    /// Own repositories after the fork/archived filters.
    pub repos: Vec<OwnedRepo>,
    /// Bytes per language for each repository in `language_repos`.
    pub languages: Vec<Vec<(String, u64)>>,
    pub activity: RepoActivity,
    /// Commits in private repositories, when the token is the user's own.
    pub private: Option<PrivateCommits>,
}

pub struct Options {
    pub since: NaiveDate,
    pub until: NaiveDate,
    pub year: Option<i32>,
    pub period: Option<Period>,
    pub today: NaiveDate,
    /// Count public repositories only; `UserData` was fetched that way.
    pub public_only: bool,
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const WEEKDAYS: [(&str, &str); 7] = [
    ("Mon", "Monday"),
    ("Tue", "Tuesday"),
    ("Wed", "Wednesday"),
    ("Thu", "Thursday"),
    ("Fri", "Friday"),
    ("Sat", "Saturday"),
    ("Sun", "Sunday"),
];

/// The repositories whose languages are read: those pushed inside the range, most
/// recently pushed first, at most [`LANGUAGE_REPOS`].
pub fn language_repos(repos: &[OwnedRepo], since: NaiveDate, until: NaiveDate) -> Vec<&OwnedRepo> {
    let mut active: Vec<&OwnedRepo> = repos
        .iter()
        .filter(|r| r.pushed.is_some_and(|p| p >= since))
        .filter(|r| r.created.is_none_or(|c| c <= until))
        .collect();
    active.sort_by(|a, b| b.pushed.cmp(&a.pushed).then_with(|| a.name.cmp(&b.name)));
    active.truncate(LANGUAGE_REPOS);
    active
}

pub fn build(data: &UserData, o: &Options) -> UserReport {
    let p = &data.profile;
    let cal = &data.calendar;
    let days = calendar_days(&cal.days);
    // Private repositories the calendar already counted (GitHub named them) are not
    // counted twice.
    let private: Vec<(&String, u64)> = data
        .private
        .iter()
        .flat_map(|p| p.by_repo.iter())
        .filter(|(name, _)| {
            data.activity
                .projects
                .get(*name)
                .is_none_or(|p| p.commits == 0)
        })
        .map(|(name, n)| (name, *n))
        .collect();
    let scanned: u64 = private.iter().map(|(_, n)| n).sum();
    let commits_in = |private: bool| -> u64 {
        let projects = data.activity.projects.values();
        projects
            .filter(|p| p.private == private)
            .map(|p| p.commits)
            .sum()
    };
    let (public_commits, private_commits) = if o.public_only {
        (commits_in(false), 0)
    } else {
        // The calendar's total covers every repository the token can read, private ones
        // too. Past GitHub's list limit it also covers repositories no list names, so a
        // scanned one may be among them: move its commits over instead of adding them.
        let named = commits_in(true);
        let rest = cal.commits.saturating_sub(named);
        let unlisted = rest.saturating_sub(commits_in(false));
        let counted = if data.activity.truncated {
            scanned.min(unlisted)
        } else {
            0
        };
        (rest - counted, named + scanned)
    };
    let private_projects = private
        .iter()
        .filter(|(name, _)| !data.activity.projects.contains_key(*name))
        .count();
    let certain = cal.restricted > 0 || data.activity.private_seen;
    let totals = UserTotals {
        contributions: cal.total,
        contributions_include_private: certain,
        contributions_may_include_private: !certain
            && (data.activity.truncated || cal.unlisted > 0),
        private_contributions: cal.restricted,
        public_only: o.public_only,
        commits: public_commits + private_commits,
        public_commits,
        private_commits,
        private_scanned: data.private.is_some(),
        private_repos_scanned: data.private.as_ref().map_or(0, |p| p.repos_scanned),
        prs: data.search.prs,
        prs_merged: data.search.prs_merged,
        prs_reviewed: data.search.prs_reviewed,
        reviews: if o.public_only {
            data.activity.projects.values().map(|p| p.reviews).sum()
        } else {
            cal.reviews
        },
        issues: data.search.issues,
        issues_closed: data.search.issues_closed,
        stars: data.repos.iter().map(|r| r.stars).sum(),
        forks: data.repos.iter().map(|r| r.forks).sum(),
        repos_owned: data.repos.len(),
        repos_created: data
            .repos
            .iter()
            .filter(|r| r.created.is_some_and(|c| c >= o.since && c <= o.until))
            .count()
            + data.private.as_ref().map_or(0, |p| p.repos_created),
        projects: data.activity.projects.len() + private_projects,
    };
    let monthly = monthly(&cal.days, o.since, o.until);
    let mut highlights = highlights(&cal.days, &monthly, o);
    highlights.most_commits_day = most_commits_day(&data.activity);
    let top_projects = top_projects(&data.activity);
    let mut top: Vec<&OwnedRepo> = data.repos.iter().collect();
    top.sort_by(|a, b| b.stars.cmp(&a.stars).then_with(|| a.name.cmp(&b.name)));
    let top_repos = top
        .into_iter()
        .take(TOP_REPOS)
        .filter(|r| r.stars > 0 || r.forks > 0)
        .map(|r| RepoSummary {
            name: r.name.clone(),
            full_name: r.full_name.clone(),
            html_url: r.html_url.clone(),
            description: r.description.clone(),
            language: r.language.clone(),
            stars: r.stars,
            forks: r.forks,
        })
        .collect();
    let langs = languages(&data.languages);
    let insights = insights(&totals, langs.first(), (o.until - o.since).num_days() + 1);
    let power = power(
        totals.commits,
        totals.prs,
        totals.issues,
        totals.repos_created as u64,
    );
    let mut notes = vec![
        "Contributions are the ones GitHub's profile calendar counts: commits to default branches, pull requests, issues and reviews.".to_string(),
        "Stars, forks and languages cover the public repositories the user owns; languages come from those pushed in the range.".into(),
        "Power level uses devstats.info's formula: commits + 5 x PRs + 2 x issues + 10 x repositories created, on a log scale to 100.".into(),
    ];
    if data.activity.truncated {
        notes.push(
            if o.public_only {
                "A week had 100 or more repositories with contributions; GitHub lists only 100, so commits, reviews, projects and commits per day may be low."
            } else {
                "A week had 100 or more repositories with contributions; GitHub lists only 100, so projects and commits per day may be low. Commits in the repositories left out count as public, so the public/private split and the commit total may be off."
            }
            .into(),
        );
    }
    let n = crate::output::table::thousands;
    if o.public_only {
        notes.push("--public-only: commits, pull requests, issues, reviews, projects, new repositories and the power level count public repositories only.".into());
        notes.push(format!(
            "GitHub's contribution calendar can't be filtered by visibility. {}",
            match totals.private_verb() {
                Some(verb) => format!("Contributions, the calendar, streaks, active days and the best day, weekday and month {verb} private contributions."),
                None => "None of the contributions in this range are private.".into(),
            }
        ));
    } else {
        if private_commits > 0 {
            notes.push(format!(
                "Commits include {} in private repositories this token can read.",
                n(private_commits)
            ));
        }
        if let Some(p) = &data.private {
            notes.push(format!(
                "devstats scanned the {} private repositories this token can read that were pushed in the range, for commits on the default branch that GitHub's calendar did not list. Repositories the token cannot read are missing.",
                n(p.repos_scanned as u64)
            ));
        } else if cal.restricted > 0 {
            notes.push(format!(
                "{} of the contributions were to private repositories this token cannot read; GitHub shows them only as a count, so commits leave them out. Run with the user's own token to count private commits too.",
                n(cal.restricted)
            ));
        }
    }
    notes.push("Top projects are public repositories, so the card names no private ones.".into());
    UserReport {
        tool: "devstats",
        version: env!("CARGO_PKG_VERSION"),
        generated_at: Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        range: UserRange {
            year: o.year,
            period: o.period,
            period_label: o.period.map(|p| p.label()),
            since: o.since.to_string(),
            until: o.until.to_string(),
            days: (o.until - o.since).num_days() + 1,
        },
        user: UserProfile {
            login: p.login.clone(),
            name: p.name.clone(),
            avatar_url: p.avatar_url.clone(),
            html_url: p.html_url.clone(),
            bio: p.bio.clone(),
            company: p.company.clone(),
            location: p.location.clone(),
            blog: p.blog.clone(),
            twitter: p.twitter.clone(),
            followers: p.followers,
            following: p.following,
            public_repos: p.public_repos,
            created_at: p.created_at.map(|d| d.to_string()),
        },
        totals,
        highlights,
        monthly,
        calendar: days,
        languages: langs,
        top_repos,
        insights,
        top_projects,
        power,
        notes,
    }
}

/// Intensity 0-4 of `count`: 0 for none, else 1 + the number of `quartiles` it exceeds.
pub fn level(count: u64, quartiles: [u64; 3]) -> u8 {
    if count == 0 {
        return 0;
    }
    1 + quartiles.iter().filter(|&&q| count > q).count() as u8
}

/// The 25th, 50th and 75th percentile of the active days' counts. Like GitHub's own
/// calendar, levels split the active days into quarters, so one huge day does not
/// wash every other day out to the lowest level.
pub fn quartiles(days: &[(NaiveDate, u64)]) -> [u64; 3] {
    let mut active: Vec<u64> = days.iter().map(|(_, c)| *c).filter(|c| *c > 0).collect();
    if active.is_empty() {
        return [0; 3];
    }
    active.sort_unstable();
    let at = |p: usize| active[(active.len() - 1) * p / 4];
    [at(1), at(2), at(3)]
}

fn calendar_days(days: &[(NaiveDate, u64)]) -> Vec<Day> {
    let q = quartiles(days);
    days.iter()
        .map(|&(d, c)| Day {
            date: d.to_string(),
            count: c,
            level: level(c, q),
        })
        .collect()
}

/// One bucket per calendar month touched by `since..=until`, even empty ones.
pub fn monthly(days: &[(NaiveDate, u64)], since: NaiveDate, until: NaiveDate) -> Vec<MonthCount> {
    let mut buckets: BTreeMap<(i32, u32), u64> = BTreeMap::new();
    let (mut y, mut m) = (since.year(), since.month());
    while (y, m) <= (until.year(), until.month()) {
        buckets.insert((y, m), 0);
        (y, m) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    }
    for (d, c) in days {
        if let Some(b) = buckets.get_mut(&(d.year(), d.month())) {
            *b += c;
        }
    }
    buckets
        .into_iter()
        .map(|((y, m), c)| MonthCount {
            month: format!("{y}-{m:02}"),
            name: MONTHS[m as usize - 1],
            contributions: c,
        })
        .collect()
}

pub fn highlights(days: &[(NaiveDate, u64)], monthly: &[MonthCount], o: &Options) -> Highlights {
    let mut h = Highlights {
        days: days.len(),
        active_days: days.iter().filter(|(_, c)| *c > 0).count(),
        ..Highlights::default()
    };

    // Longest run of consecutive active days (the first one wins a tie).
    let mut run = 0u64;
    let mut run_start = None;
    let mut prev: Option<NaiveDate> = None;
    for &(d, c) in days {
        if c == 0 {
            run = 0;
        } else {
            if run > 0 && prev.is_some_and(|p| p + Duration::days(1) == d) {
                run += 1;
            } else {
                run = 1;
                run_start = Some(d);
            }
            if run > h.longest_streak.days {
                h.longest_streak = Streak {
                    days: run,
                    start: run_start.map(|s| s.to_string()),
                    end: Some(d.to_string()),
                };
            }
        }
        prev = Some(d);
    }

    // Current streak: only meaningful when the range reaches today.
    if o.until >= o.today {
        let counts: BTreeMap<NaiveDate, u64> = days.iter().copied().collect();
        let active = |d: &NaiveDate| counts.get(d).copied().unwrap_or(0) > 0;
        let mut day = o.today;
        if !active(&day) {
            day -= Duration::days(1);
        }
        let mut n = 0;
        while active(&day) {
            n += 1;
            day -= Duration::days(1);
        }
        h.current_streak = Some(n);
    }

    h.best_day = days
        .iter()
        .filter(|(_, c)| *c > 0)
        .fold(None::<(NaiveDate, u64)>, |best, &(d, c)| match best {
            Some((_, b)) if b >= c => best,
            _ => Some((d, c)),
        })
        .map(|(d, c)| DayCount {
            date: d.to_string(),
            count: c,
        });

    h.best_month = monthly
        .iter()
        .filter(|m| m.contributions > 0)
        .fold(None::<&MonthCount>, |best, m| match best {
            Some(b) if b.contributions >= m.contributions => best,
            _ => Some(m),
        })
        .cloned();

    let mut per_weekday = [0u64; 7];
    for (d, c) in days {
        per_weekday[d.weekday().num_days_from_monday() as usize] += c;
    }
    h.weekdays = WEEKDAYS
        .iter()
        .zip(per_weekday)
        .map(|(&(day, name), contributions)| WeekdayCount {
            day,
            name,
            contributions,
        })
        .collect();
    h.best_weekday = h
        .weekdays
        .iter()
        .filter(|w| w.contributions > 0)
        .fold(None::<&WeekdayCount>, |best, w| match best {
            Some(b) if b.contributions >= w.contributions => best,
            _ => Some(w),
        })
        .cloned();
    h
}

/// Bytes per language summed over repositories, biggest first, top [`TOP_LANGUAGES`].
pub fn languages(per_repo: &[Vec<(String, u64)>]) -> Vec<Language> {
    let mut map: BTreeMap<&str, (u64, usize)> = BTreeMap::new();
    for repo in per_repo {
        for (lang, bytes) in repo {
            let e = map.entry(lang.as_str()).or_default();
            e.0 += bytes;
            e.1 += 1;
        }
    }
    let total: u64 = map.values().map(|(b, _)| b).sum();
    let mut out: Vec<Language> = map
        .into_iter()
        .map(|(name, (bytes, repos))| Language {
            name: name.to_string(),
            bytes,
            percentage: if total == 0 {
                0.0
            } else {
                (bytes as f64 / total as f64 * 1000.0).round() / 10.0
            },
            repos,
        })
        .collect();
    out.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
    out.truncate(TOP_LANGUAGES);
    out
}

/// Projects kept in the report.
const TOP_PROJECTS: usize = 10;

/// Public repositories by contributions (commits, PRs, issues, reviews), then by name.
pub fn top_projects(a: &RepoActivity) -> Vec<Project> {
    let mut out: Vec<Project> = a
        .projects
        .iter()
        .filter(|(_, p)| !p.private)
        .map(|(name, p)| Project {
            name: name.clone(),
            html_url: if p.url.is_empty() {
                format!("https://github.com/{name}")
            } else {
                p.url.clone()
            },
            stars: p.stars,
            commits: p.commits,
            prs: p.prs,
            issues: p.issues,
            reviews: p.reviews,
            contributions: p.total(),
        })
        .collect();
    out.sort_by(|a, b| {
        b.contributions
            .cmp(&a.contributions)
            .then_with(|| a.name.cmp(&b.name))
    });
    out.truncate(TOP_PROJECTS);
    out
}

/// The day with the most commits; the earliest wins a tie.
pub fn most_commits_day(a: &RepoActivity) -> Option<DayCount> {
    a.commits_per_day
        .iter()
        .filter(|(_, c)| **c > 0)
        .fold(None::<(&NaiveDate, &u64)>, |best, cur| match best {
            Some((_, b)) if b >= cur.1 => best,
            _ => Some(cur),
        })
        .map(|(d, c)| DayCount {
            date: d.to_string(),
            count: *c,
        })
}

/// devstats.info's insights: a commit-rate tier (over 100 or over 30 commits a month),
/// a merge rate above 80%, and the top language.
pub fn insights(t: &UserTotals, top: Option<&Language>, days: i64) -> Vec<Insight> {
    let mut out = Vec::new();
    let months = (days.max(1) as f64 / (365.25 / 12.0)).max(1.0);
    let per_month = (t.commits as f64 / months).round() as u64;
    if per_month > 100 {
        out.push(Insight {
            kind: "achievement",
            title: "Prolific Committer".into(),
            description: format!(
                "Averaging {per_month} commits per month - that's serious dedication!"
            ),
        });
    } else if per_month > 30 {
        out.push(Insight {
            kind: "achievement",
            title: "Consistent Contributor".into(),
            description: format!("Solid {per_month} commits per month average."),
        });
    }
    if t.prs > 0 {
        // Merged counts PRs merged in the range, which can include older ones.
        let rate = (t.prs_merged as f64 / t.prs as f64 * 100.0).min(100.0);
        if rate > 80.0 {
            out.push(Insight {
                kind: "achievement",
                title: "High Merge Rate".into(),
                description: format!("{}% of PRs merged - quality contributions!", rate.round()),
            });
        }
    }
    if let Some(l) = top {
        out.push(Insight {
            kind: "notable",
            title: format!("{} Specialist", l.name),
            description: format!(
                "{}% of code is {} across {} repos.",
                l.percentage, l.name, l.repos
            ),
        });
    }
    out
}

const LEVELS: [(u8, &str, &str); 10] = [
    (
        95,
        "Code Deity",
        "You code therefore you are. The matrix bends to your will.",
    ),
    (
        88,
        "Git Wizard",
        "You cast merge spells and resolve conflicts with a wave of your wand.",
    ),
    (
        78,
        "Commit Commander",
        "Leading the charge, one commit at a time. Your git log is legendary.",
    ),
    (
        68,
        "PR Ninja",
        "Silently reviewing code, merging PRs before anyone notices.",
    ),
    (
        55,
        "Bug Hunter",
        "Bugs fear you. Your debugging skills are unmatched.",
    ),
    (
        42,
        "Code Apprentice",
        "Growing stronger with each commit. The force is awakening in you.",
    ),
    (
        28,
        "Keyboard Warrior",
        "Started the journey. Every git push counts!",
    ),
    (
        15,
        "Script Kiddie",
        "Copy-paste warrior. Learning to write your own spells.",
    ),
    (
        5,
        "First Commit",
        "The journey of a thousand commits begins with a single push.",
    ),
    (
        0,
        "Ghost Developer",
        "So quiet even git log cannot find you. Time to make some noise!",
    ),
];

/// devstats.info's power level without community benchmarks: a weighted score
/// (commits + 5 PRs + 2 issues + 10 repositories created) mapped onto 0-100 with
/// `(ln(score + 1) / ln(10001))^0.6`, then named by tier.
pub fn power(commits: u64, prs: u64, issues: u64, repos_created: u64) -> Power {
    let score = commits + 5 * prs + 2 * issues + 10 * repos_created;
    let value = if score == 0 {
        0
    } else {
        let x = ((score + 1) as f64).ln() / 10001f64.ln();
        (x.powf(0.6) * 100.0).round().min(100.0) as u8
    };
    let (_, level, description) = LEVELS
        .iter()
        .find(|(min, _, _)| value >= *min)
        .copied()
        .unwrap_or(LEVELS[LEVELS.len() - 1]);
    Power {
        score: value,
        level,
        description,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    fn opts(since: &str, until: &str, today: &str) -> Options {
        Options {
            since: d(since),
            until: d(until),
            year: None,
            period: None,
            today: d(today),
            public_only: false,
        }
    }

    fn series(start: &str, counts: &[u64]) -> Vec<(NaiveDate, u64)> {
        counts
            .iter()
            .enumerate()
            .map(|(i, &c)| (d(start) + Duration::days(i as i64), c))
            .collect()
    }

    #[test]
    fn longest_and_current_streaks() {
        // 2026-03-01 is a Sunday.
        let days = series("2026-03-01", &[1, 2, 0, 3, 3, 3, 0, 5, 1]);
        let o = opts("2026-03-01", "2026-03-09", "2026-03-09");
        let h = highlights(&days, &monthly(&days, o.since, o.until), &o);
        assert_eq!(h.longest_streak.days, 3);
        assert_eq!(h.longest_streak.start.as_deref(), Some("2026-03-04"));
        assert_eq!(h.longest_streak.end.as_deref(), Some("2026-03-06"));
        assert_eq!(h.current_streak, Some(2));
        assert_eq!(h.active_days, 7);
        assert_eq!(h.best_day.as_ref().unwrap().date, "2026-03-08");
    }

    #[test]
    fn current_streak_skips_an_empty_today_and_needs_the_range_to_reach_today() {
        let days = series("2026-03-01", &[1, 1, 1, 0]);
        let o = opts("2026-03-01", "2026-03-04", "2026-03-04");
        let h = highlights(&days, &[], &o);
        assert_eq!(h.current_streak, Some(3), "today has nothing yet");
        let past = opts("2026-03-01", "2026-03-04", "2026-06-01");
        assert_eq!(highlights(&days, &[], &past).current_streak, None);
    }

    #[test]
    fn best_month_and_weekday() {
        let mut days = series("2026-01-01", &[0; 31]);
        days.extend(series("2026-02-01", &[0; 28]));
        days[3].1 = 4; // Sun 2026-01-04
        days[40].1 = 3; // Tue 2026-02-10
        days[41].1 = 3; // Wed 2026-02-11
        let o = opts("2026-01-01", "2026-02-28", "2026-12-01");
        let m = monthly(&days, o.since, o.until);
        assert_eq!(m.len(), 2);
        let h = highlights(&days, &m, &o);
        let best = h.best_month.unwrap();
        assert_eq!(
            (best.month.as_str(), best.name, best.contributions),
            ("2026-02", "February", 6)
        );
        assert_eq!(h.best_weekday.unwrap().day, "Sun");
        assert_eq!(h.weekdays.len(), 7);
        assert_eq!(h.weekdays[0].day, "Mon");
    }

    #[test]
    fn monthly_has_a_bucket_for_every_month_in_range() {
        let m = monthly(&[], d("2025-12-03"), d("2026-12-03"));
        assert_eq!(m.len(), 13);
        assert_eq!(m[0].month, "2025-12");
        assert_eq!(m[12].month, "2026-12");
        assert!(m.iter().all(|x| x.contributions == 0));
    }

    #[test]
    fn empty_calendar_has_no_highlights() {
        let o = opts("2026-01-01", "2026-12-31", "2026-12-01");
        let h = highlights(&[], &[], &o);
        assert_eq!(h.longest_streak, Streak::default());
        assert!(h.best_day.is_none() && h.best_month.is_none() && h.best_weekday.is_none());
    }

    #[test]
    fn levels_are_quartiles_of_the_active_days() {
        let days = series("2026-01-01", &[0, 1, 2, 3, 4, 5, 6, 7, 8, 900]);
        let q = quartiles(&days);
        assert_eq!(q, [3, 5, 7]);
        assert_eq!(
            [0, 1, 3, 4, 5, 6, 7, 8, 900].map(|c| level(c, q)),
            [0, 1, 1, 2, 2, 3, 3, 4, 4],
            "the 900 day does not flatten the others"
        );
        assert_eq!(quartiles(&series("2026-01-01", &[0, 0])), [0; 3]);
        let one = series("2026-01-01", &[5]);
        assert_eq!(level(5, quartiles(&one)), 1);
    }

    #[test]
    fn languages_merge_and_rank_by_bytes() {
        let l = languages(&[
            vec![("Rust".into(), 600), ("Shell".into(), 100)],
            vec![("Python".into(), 300)],
            vec![("Shell".into(), 0)],
        ]);
        let names: Vec<_> = l.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["Rust", "Python", "Shell"]);
        assert_eq!(l[0].percentage, 60.0);
        assert_eq!(l[2].repos, 2);
        assert!(languages(&[]).is_empty());
    }

    #[test]
    fn insights_follow_devstats_rules() {
        let lang = Language {
            name: "Rust".into(),
            bytes: 10,
            percentage: 62.5,
            repos: 3,
        };
        let t = |commits, prs, merged| UserTotals {
            commits,
            prs,
            prs_merged: merged,
            ..UserTotals::default()
        };
        let titles = |v: Vec<Insight>| v.into_iter().map(|i| i.title).collect::<Vec<_>>();
        assert_eq!(
            titles(insights(&t(1500, 10, 9), Some(&lang), 365)),
            ["Prolific Committer", "High Merge Rate", "Rust Specialist"]
        );
        assert_eq!(
            titles(insights(&t(400, 10, 8), None, 365)),
            ["Consistent Contributor"],
            "80% is not above 80%"
        );
        assert!(insights(&t(10, 0, 0), None, 365).is_empty());
        let one = insights(&t(0, 0, 0), Some(&lang), 30);
        assert_eq!(one[0].description, "62.5% of code is Rust across 3 repos.");
        let capped = insights(&t(0, 2, 5), None, 30);
        assert_eq!(
            capped[0].description,
            "100% of PRs merged - quality contributions!"
        );
    }

    #[test]
    fn top_projects_and_most_commits_day() {
        use crate::github::user::ProjectCounts;
        let mut a = RepoActivity::default();
        let counts = |commits, prs| ProjectCounts {
            commits,
            prs,
            ..ProjectCounts::default()
        };
        a.projects.insert("me/big".into(), counts(50, 1));
        a.projects.insert("org/prs".into(), counts(0, 60));
        a.projects.insert("me/tiny".into(), counts(1, 0));
        a.projects.insert(
            "me/secret".into(),
            ProjectCounts {
                private: true,
                ..counts(500, 0)
            },
        );
        a.commits_per_day.insert(d("2026-03-01"), 9);
        a.commits_per_day.insert(d("2026-03-05"), 12);
        a.commits_per_day.insert(d("2026-03-09"), 12);
        let top = top_projects(&a);
        let names: Vec<_> = top.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["org/prs", "me/big", "me/tiny"], "no private repos");
        assert_eq!(top[1].contributions, 51);
        assert_eq!(top[0].html_url, "https://github.com/org/prs");
        let best = most_commits_day(&a).unwrap();
        assert_eq!((best.date.as_str(), best.count), ("2026-03-05", 12));
        assert!(most_commits_day(&RepoActivity::default()).is_none());
    }

    #[test]
    fn private_commits_add_up_without_counting_a_repository_twice() {
        use crate::github::user::ProjectCounts;
        let mut activity = RepoActivity::default();
        // GitHub named this private repository, so the calendar already counts it.
        activity.projects.insert(
            "me/known".into(),
            ProjectCounts {
                private: true,
                commits: 4,
                ..ProjectCounts::default()
            },
        );
        let private = PrivateCommits {
            repos_scanned: 3,
            by_repo: [("me/known".to_string(), 4), ("me/hidden".to_string(), 6)].into(),
            repos_created: 2,
        };
        let data = |private: Option<PrivateCommits>| UserData {
            profile: Profile::default(),
            calendar: Calendar {
                commits: 10,
                ..Calendar::default()
            },
            search: SearchCounts::default(),
            repos: vec![],
            languages: vec![],
            activity: activity.clone(),
            private,
        };
        let o = opts("2026-01-01", "2026-12-31", "2026-12-31");
        let t = build(&data(Some(private)), &o).totals;
        assert_eq!(
            (t.commits, t.public_commits, t.private_commits),
            (16, 6, 10)
        );
        assert_eq!((t.projects, t.repos_created), (2, 2));
        assert!(t.private_scanned);
        let t = build(&data(None), &o).totals;
        assert_eq!((t.commits, t.private_commits, t.projects), (10, 4, 1));
        assert!(!t.private_scanned);
    }

    #[test]
    fn power_matches_devstats_tiers() {
        let p = power(0, 0, 0, 0);
        assert_eq!((p.score, p.level), (0, "Ghost Developer"));
        // score 10,000 → 100.
        assert_eq!(power(10_000, 0, 0, 0).score, 100);
        assert_eq!(power(10_000, 0, 0, 0).level, "Code Deity");
        // 100 commits + 5 x 10 PRs + 2 x 5 issues + 10 x 2 repos = 180.
        let p = power(100, 10, 5, 2);
        let want = ((181f64.ln() / 10001f64.ln()).powf(0.6) * 100.0).round() as u8;
        assert_eq!(p.score, want);
        assert_eq!((p.score, p.level), (71, "PR Ninja"));
    }

    #[test]
    fn language_repos_are_the_recently_pushed_ones() {
        let repo = |name: &str, pushed: &str| OwnedRepo {
            name: name.into(),
            full_name: format!("u/{name}"),
            html_url: String::new(),
            description: None,
            language: None,
            stars: 0,
            forks: 0,
            fork: false,
            archived: false,
            created: Some(d("2020-01-01")),
            pushed: Some(d(pushed)),
        };
        let repos = [
            repo("old", "2024-01-01"),
            repo("a", "2026-05-01"),
            repo("b", "2026-06-01"),
        ];
        let picked: Vec<_> = language_repos(&repos, d("2026-01-01"), d("2026-12-31"))
            .iter()
            .map(|r| r.name.as_str())
            .collect();
        assert_eq!(picked, ["b", "a"]);
    }
}
