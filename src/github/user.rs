//! One GitHub user's activity, the way devstats.info collects it: the profile, the
//! contribution calendar (GraphQL), pull request / review / issue counts (Search API),
//! and the user's own repositories with their stars, forks and languages.

use chrono::{Duration, NaiveDate};
use serde_json::{json, Value};

use super::{encode_query, stats::par_map, unexpected, Client, Pages, Resp};
use crate::error::{AppError, Result};

#[derive(Debug, Clone, Default)]
pub struct Profile {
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
    pub created_at: Option<NaiveDate>,
}

/// The contribution calendar and its per-type totals for a date range.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Calendar {
    /// Contributions per day inside the range, oldest first.
    pub days: Vec<(NaiveDate, u64)>,
    pub total: u64,
    pub commits: u64,
    pub issues: u64,
    pub prs: u64,
    pub reviews: u64,
    /// Contributions to private repositories this token cannot read: only a number, and
    /// included in `total` but not in the per-type counts.
    pub restricted: u64,
    /// Contributions in `total` that are in no per-type count (discussions, for example):
    /// GitHub does not say where they are, so they may be in private repositories.
    pub unlisted: u64,
}

/// Counts from the Search API (each query is one request with `per_page=1`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SearchCounts {
    pub prs: u64,
    pub prs_merged: u64,
    pub prs_reviewed: u64,
    pub issues: u64,
    pub issues_closed: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OwnedRepo {
    pub name: String,
    pub full_name: String,
    pub html_url: String,
    pub description: Option<String>,
    pub language: Option<String>,
    pub stars: u64,
    pub forks: u64,
    pub fork: bool,
    pub archived: bool,
    pub created: Option<NaiveDate>,
    pub pushed: Option<NaiveDate>,
}

fn date(v: &Value) -> Option<NaiveDate> {
    v.as_str()
        .and_then(|s| s.get(..10))
        .and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
}

fn text(v: &Value) -> Option<String> {
    v.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Look up a user. `Ok(None)` when GitHub has no such account; an organization is
/// an input error that points at the organization scan instead.
pub fn profile(client: &Client, login: &str) -> Result<Option<Profile>> {
    let path = format!("/users/{login}");
    let r = client.get(&path)?;
    if r.status == 404 {
        return Ok(None);
    }
    if r.status != 200 {
        return Err(unexpected(&client.url(&path), &r));
    }
    let b = &r.body;
    if b["type"].as_str() == Some("Organization") {
        return Err(
            AppError::input(format!("'{login}' is an organization, not a user")).hint(format!(
                "drop --user to rank its contributors: devstats {login}"
            )),
        );
    }
    let login = b["login"].as_str().unwrap_or(login).to_string();
    Ok(Some(Profile {
        name: text(&b["name"]),
        avatar_url: b["avatar_url"].as_str().unwrap_or_default().to_string(),
        html_url: b["html_url"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| format!("https://github.com/{login}")),
        bio: text(&b["bio"]),
        company: text(&b["company"]),
        location: text(&b["location"]),
        blog: text(&b["blog"]),
        twitter: text(&b["twitter_username"]),
        followers: b["followers"].as_u64().unwrap_or(0),
        following: b["following"].as_u64().unwrap_or(0),
        public_repos: b["public_repos"].as_u64().unwrap_or(0),
        created_at: date(&b["created_at"]),
        login,
    }))
}

const CALENDAR_QUERY: &str = "query($login: String!, $from: DateTime!, $to: DateTime!) {
  user(login: $login) {
    contributionsCollection(from: $from, to: $to) {
      contributionCalendar { totalContributions weeks { contributionDays { date contributionCount } } }
      totalCommitContributions
      totalIssueContributions
      totalPullRequestContributions
      totalPullRequestReviewContributions
      totalRepositoryContributions
      restrictedContributionsCount
    }
  }
}";

/// Date windows of at most one year covering `from..=to` (GitHub's limit per query).
pub fn year_windows(from: NaiveDate, to: NaiveDate) -> Vec<(NaiveDate, NaiveDate)> {
    let mut out = Vec::new();
    let mut start = from;
    while start <= to {
        let end = (start + Duration::days(364)).min(to);
        out.push((start, end));
        start = end + Duration::days(1);
    }
    out
}

/// Shortest window a contributions query is split down to.
const MIN_SPLIT_DAYS: i64 = 7;

/// Whether GitHub gave up on a contributions query because it was too heavy to
/// finish: a 502/503/504, or a 200 carrying GitHub's generic "Something went wrong"
/// (or a timeout) error, or a 200 with no collection and no error. Very active
/// accounts (hundreds of thousands of contributions a year) hit this; a shorter
/// window goes through.
pub fn timed_out(r: &Resp) -> bool {
    if matches!(r.status, 502..=504) {
        return true;
    }
    if r.status != 200 {
        return false;
    }
    if let Some(msg) = r.body["errors"][0]["message"].as_str() {
        let m = msg.to_lowercase();
        return m.contains("something went wrong")
            || m.contains("timeout")
            || m.contains("timed out");
    }
    r.body["data"]["user"]["contributionsCollection"].is_null()
}

/// Run a contributions `query` for `start..=end` and return each window's
/// `contributionsCollection`. While GitHub times out, the window is split in
/// halves (down to MIN_SPLIT_DAYS), so a heavy year becomes several lighter queries.
fn collections(
    client: &Client,
    query: &str,
    login: &str,
    start: NaiveDate,
    end: NaiveDate,
) -> Result<Vec<(Value, NaiveDate, NaiveDate)>> {
    let vars = json!({
        "login": login,
        "from": format!("{start}T00:00:00Z"),
        "to": format!("{end}T23:59:59Z"),
    });
    let r = client.graphql(query, vars)?;
    if timed_out(&r) {
        let days = (end - start).num_days() + 1;
        if days <= MIN_SPLIT_DAYS {
            return Err(AppError::runtime(format!(
                "GitHub timed out counting {login}'s contributions for {start} → {end}"
            ))
            .hint("GitHub's API struggles with very active accounts; run again in a few minutes, or pick a shorter range with --since/--until"));
        }
        let mid = start + Duration::days(days / 2 - 1);
        client.ui.debug(&format!(
            "GitHub timed out on {start} → {end}; splitting it at {mid}"
        ));
        let mut out = collections(client, query, login, start, mid)?;
        out.extend(collections(
            client,
            query,
            login,
            mid + Duration::days(1),
            end,
        )?);
        return Ok(out);
    }
    if r.status != 200 {
        return Err(unexpected("the GraphQL API", &r));
    }
    if let Some(msg) = r.body["errors"][0]["message"].as_str() {
        return Err(AppError::runtime(format!("GitHub GraphQL error: {msg}")));
    }
    Ok(vec![(
        r.body["data"]["user"]["contributionsCollection"].clone(),
        start,
        end,
    )])
}

/// The contribution calendar for `from..=to`, one GraphQL query per year (more
/// when GitHub times out on a very active account).
pub fn calendar(client: &Client, login: &str, from: NaiveDate, to: NaiveDate) -> Result<Calendar> {
    let mut cal = Calendar::default();
    for (start, end) in year_windows(from, to) {
        for (c, s, e) in collections(client, CALENDAR_QUERY, login, start, end)? {
            merge_window(&mut cal, &c, s, e);
        }
    }
    Ok(cal)
}

/// Add one window's collection to `cal`, keeping only days inside `start..=end`
/// (the calendar's first and last weeks spill over the window).
fn merge_window(cal: &mut Calendar, c: &Value, start: NaiveDate, end: NaiveDate) {
    let n = |k: &str| c[k].as_u64().unwrap_or(0);
    cal.commits += n("totalCommitContributions");
    cal.issues += n("totalIssueContributions");
    cal.prs += n("totalPullRequestContributions");
    cal.reviews += n("totalPullRequestReviewContributions");
    cal.restricted += n("restrictedContributionsCount");
    let typed = n("totalCommitContributions")
        + n("totalIssueContributions")
        + n("totalPullRequestContributions")
        + n("totalPullRequestReviewContributions")
        + n("totalRepositoryContributions")
        + n("restrictedContributionsCount");
    let mut total = 0;
    let weeks = c["contributionCalendar"]["weeks"].as_array();
    for day in weeks.into_iter().flatten().flat_map(|w| {
        w["contributionDays"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
    }) {
        let Some(d) = date(&day["date"]) else {
            continue;
        };
        if d < start || d > end {
            continue;
        }
        let count = day["contributionCount"].as_u64().unwrap_or(0);
        total += count;
        cal.days.push((d, count));
    }
    cal.total += total;
    cal.unlisted += total.saturating_sub(typed);
    cal.days.sort_by_key(|(d, _)| *d);
    cal.days.dedup_by_key(|(d, _)| *d);
}

/// What one user did in each repository they contributed to.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProjectCounts {
    pub url: String,
    /// A private repository (GitHub names one only to a token that can read it).
    pub private: bool,
    /// Stars on the repository when it was read, not gained in the range.
    pub stars: u64,
    pub commits: u64,
    pub prs: u64,
    pub issues: u64,
    pub reviews: u64,
}

impl ProjectCounts {
    pub fn total(&self) -> u64 {
        self.commits + self.prs + self.issues + self.reviews
    }
}

/// Contributions per repository and commits per day, from GitHub's
/// `*ContributionsByRepository` lists.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RepoActivity {
    /// Keyed by `owner/name`.
    pub projects: std::collections::BTreeMap<String, ProjectCounts>,
    pub commits_per_day: std::collections::BTreeMap<NaiveDate, u64>,
    /// A window of [`MIN_SPLIT_DAYS`] or less still hit GitHub's 100-entry list limit, so
    /// counts may be low.
    pub truncated: bool,
    /// The lists named a private repository: the calendar's numbers include private work.
    pub private_seen: bool,
}

const ACTIVITY_QUERY: &str = "query($login: String!, $from: DateTime!, $to: DateTime!) {
  user(login: $login) {
    contributionsCollection(from: $from, to: $to) {
      commitContributionsByRepository(maxRepositories: 100) {
        repository { nameWithOwner url isPrivate stargazerCount }
        contributions(first: 100) { totalCount pageInfo { hasNextPage } nodes { occurredAt commitCount } }
      }
      pullRequestContributionsByRepository(maxRepositories: 100) {
        repository { nameWithOwner url isPrivate stargazerCount } contributions(first: 1) { totalCount }
      }
      issueContributionsByRepository(maxRepositories: 100) {
        repository { nameWithOwner url isPrivate stargazerCount } contributions(first: 1) { totalCount }
      }
      pullRequestReviewContributionsByRepository(maxRepositories: 100) {
        repository { nameWithOwner url isPrivate stargazerCount } contributions(first: 1) { totalCount }
      }
      repositoryContributions(first: 100) { nodes { repository { isPrivate } } }
    }
  }
}";

const ACTIVITY_LISTS: [&str; 4] = [
    "commitContributionsByRepository",
    "pullRequestContributionsByRepository",
    "issueContributionsByRepository",
    "pullRequestReviewContributionsByRepository",
];

/// Whether one of the lists reached GitHub's limit of 100 repositories, so others may be
/// missing from it.
fn lists_full(c: &Value) -> bool {
    let full = |l: &Value| l.as_array().is_some_and(|l| l.len() >= 100);
    ACTIVITY_LISTS.iter().any(|key| full(&c[key])) || full(&c["repositoryContributions"]["nodes"])
}

/// The activity lists for `start..=end`, in halves (down to [`MIN_SPLIT_DAYS`]) while a
/// list is full, so a month with 100 or more repositories is still counted exactly.
fn activity_windows(
    client: &Client,
    login: &str,
    start: NaiveDate,
    end: NaiveDate,
) -> Result<Vec<(Value, NaiveDate, NaiveDate)>> {
    let mut out = Vec::new();
    for (c, s, e) in collections(client, ACTIVITY_QUERY, login, start, end)? {
        let days = (e - s).num_days() + 1;
        if days <= MIN_SPLIT_DAYS || !lists_full(&c) {
            out.push((c, s, e));
            continue;
        }
        let mid = s + Duration::days(days / 2 - 1);
        client.ui.debug(&format!(
            "100 or more repositories in {s} → {e}; splitting it at {mid}"
        ));
        out.extend(activity_windows(client, login, s, mid)?);
        out.extend(activity_windows(client, login, mid + Duration::days(1), e)?);
    }
    Ok(out)
}

/// Calendar-month windows covering `from..=to` (the first and last are partial).
pub fn month_windows(from: NaiveDate, to: NaiveDate) -> Vec<(NaiveDate, NaiveDate)> {
    use chrono::Datelike;
    let mut out = Vec::new();
    let mut start = from;
    while start <= to {
        let next = if start.month() == 12 {
            NaiveDate::from_ymd_opt(start.year() + 1, 1, 1)
        } else {
            NaiveDate::from_ymd_opt(start.year(), start.month() + 1, 1)
        };
        let Some(next) = next else { break };
        let end = (next - Duration::days(1)).min(to);
        out.push((start, end));
        start = next;
    }
    out
}

/// The local calendar day of a contribution. GitHub stamps it at midnight in the
/// user's time zone, written in UTC (`2026-08-31T07:00:00Z` is Aug 31 at UTC-7;
/// `2026-08-30T22:00:00Z` is Aug 31 at UTC+2), so a time past noon is the next day.
pub fn local_day(occurred_at: &str) -> Option<NaiveDate> {
    let day = NaiveDate::parse_from_str(occurred_at.get(..10)?, "%Y-%m-%d").ok()?;
    let hour: u32 = occurred_at
        .get(11..13)
        .and_then(|h| h.parse().ok())
        .unwrap_or(0);
    Some(if hour >= 12 {
        day + Duration::days(1)
    } else {
        day
    })
}

/// Per-repository contributions and commits per day for `from..=to`, one GraphQL
/// query per calendar month so lists stay under GitHub's limit of 100 entries (more
/// when a month outgrows it, or GitHub times out on a very active account).
/// `public_only` leaves private repositories out.
pub fn repo_activity(
    client: &Client,
    login: &str,
    from: NaiveDate,
    to: NaiveDate,
    jobs: usize,
    public_only: bool,
) -> Result<RepoActivity> {
    let months = month_windows(from, to);
    let windows = par_map(&months, jobs, |&(start, end)| {
        activity_windows(client, login, start, end)
    })?;
    let mut out = RepoActivity::default();
    for (body, start, end) in windows.iter().flatten() {
        merge_activity(&mut out, body, *start, *end, public_only);
    }
    Ok(out)
}

/// Add one window's `*ContributionsByRepository` lists to `out`, only the public
/// repositories with `public_only`. Private ones are noted in `private_seen` either way.
pub fn merge_activity(
    out: &mut RepoActivity,
    c: &Value,
    start: NaiveDate,
    end: NaiveDate,
    public_only: bool,
) {
    let is_private = |e: &Value| e["repository"]["isPrivate"].as_bool() == Some(true);
    // Creating a repository is a contribution too; it is in no list below.
    let created = c["repositoryContributions"]["nodes"].as_array();
    out.private_seen |= created.into_iter().flatten().any(is_private);
    out.truncated |= lists_full(c);
    for (kind, key) in ACTIVITY_LISTS.iter().enumerate() {
        let entries = c[key].as_array().map(Vec::as_slice).unwrap_or_default();
        for e in entries {
            let Some(name) = e["repository"]["nameWithOwner"].as_str() else {
                continue;
            };
            let private = is_private(e);
            out.private_seen |= private;
            if private && public_only {
                continue;
            }
            let p = out.projects.entry(name.to_string()).or_default();
            if p.url.is_empty() {
                p.url = e["repository"]["url"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
            }
            p.private |= private;
            // Every month repeats the count, and a cached month can be older.
            p.stars = p
                .stars
                .max(e["repository"]["stargazerCount"].as_u64().unwrap_or(0));
            let n = e["contributions"]["totalCount"].as_u64().unwrap_or(0);
            match kind {
                0 => p.commits += n,
                1 => p.prs += n,
                2 => p.issues += n,
                _ => p.reviews += n,
            }
            if kind != 0 {
                continue;
            }
            out.truncated |= e["contributions"]["pageInfo"]["hasNextPage"].as_bool() == Some(true);
            for node in e["contributions"]["nodes"].as_array().into_iter().flatten() {
                let Some(day) = node["occurredAt"].as_str().and_then(local_day) else {
                    continue;
                };
                // A local day can spill one day past the UTC window; keep it in range.
                let day = day.clamp(start, end);
                *out.commits_per_day.entry(day).or_default() +=
                    node["commitCount"].as_u64().unwrap_or(0);
            }
        }
    }
}

/// The user's commits in private repositories, counted one repository at a time.
///
/// For a token that can read a private repository, GitHub's contribution calendar counts
/// the commits there like any other and names the repository in the per-repository lists.
/// What the token cannot read is only a number (`restrictedContributionsCount`). When the
/// token belongs to the user, devstats also lists the private repositories it can read
/// and counts the user's commits on each one's default branch, so a repository the
/// calendar did not name is not missed; `user::build` skips the ones it did name.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PrivateCommits {
    /// Private repositories (forks left out) pushed in the range and scanned.
    pub repos_scanned: usize,
    /// Commits per private repository (`owner/name`), only those with at least one.
    pub by_repo: std::collections::BTreeMap<String, u64>,
    /// Private repositories the user owns and created in the range (forks left out).
    pub repos_created: usize,
}

/// Count the user's commits in the private repositories the token can read.
/// `Ok(None)` when the token is not the user's own (GitHub would show another
/// user's private work only as a count) or cannot list private repositories.
pub fn private_commits(
    client: &Client,
    login: &str,
    from: NaiveDate,
    to: NaiveDate,
    jobs: usize,
) -> Result<Option<PrivateCommits>> {
    if !client.has_token() {
        return Ok(None);
    }
    let me = client.get("/user")?;
    let viewer = me.body["login"].as_str().unwrap_or_default();
    if me.status != 200 || !viewer.eq_ignore_ascii_case(login) {
        client.ui.debug(&format!(
            "private repositories: the token is not {login}'s own ({}); skipped",
            me.status
        ));
        return Ok(None);
    }
    let path = "/user/repos?visibility=private&affiliation=owner,collaborator,organization_member&per_page=100";
    let items = match client.get_all(path)? {
        Pages::All(items) => items,
        Pages::Stopped { url, resp } => {
            client.ui.debug(&format!(
                "private repositories: {url} returned {}; skipped",
                resp.status
            ));
            return Ok(None);
        }
    };
    let mut out = PrivateCommits::default();
    let mut scan: Vec<String> = Vec::new();
    for v in &items {
        let Some(full) = v["full_name"].as_str() else {
            continue;
        };
        if v["fork"].as_bool() == Some(true) || v["private"].as_bool() == Some(false) {
            continue;
        }
        let created = date(&v["created_at"]);
        let owned = v["owner"]["login"]
            .as_str()
            .is_some_and(|o| o.eq_ignore_ascii_case(login));
        if owned && created.is_some_and(|c| c >= from && c <= to) {
            out.repos_created += 1;
        }
        let pushed = date(&v["pushed_at"]);
        if pushed.is_some_and(|p| p >= from) && created.is_none_or(|c| c <= to) {
            scan.push(full.to_string());
        }
    }
    scan.sort();
    out.repos_scanned = scan.len();
    let counts = par_map(&scan, jobs, |full| {
        repo_commits(client, full, login, from, to)
    })?;
    for (full, n) in scan.into_iter().zip(counts) {
        if n > 0 {
            out.by_repo.insert(full, n);
        }
    }
    Ok(Some(out))
}

/// The user's commits on one repository's default branch in `from..=to`: one request
/// with `per_page=1`, read from the `rel="last"` page number. A repository that
/// cannot be read (empty, blocked, gone) counts 0.
fn repo_commits(
    client: &Client,
    full: &str,
    login: &str,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<u64> {
    let query = format!("author={login}&since={from}T00:00:00Z&until={to}T23:59:59Z");
    let r = client.get_private(&format!("/repos/{full}/commits?{query}&per_page=1"))?;
    if r.status != 200 {
        client
            .ui
            .debug(&format!("no commits read from it ({})", r.status));
        return Ok(0);
    }
    let first = r.body.as_array().map_or(0, |a| a.len() as u64);
    match (r.last, &r.next) {
        (Some(n), _) => Ok(n),
        (None, None) => Ok(first),
        // A next page without a last one: walk the list instead.
        (None, Some(_)) => {
            let mut next = Some(format!("/repos/{full}/commits?{query}&per_page=100"));
            let mut n = 0;
            while let Some(url) = next {
                let r = client.get_private(&url)?;
                match r.body.as_array() {
                    Some(items) if r.status == 200 => n += items.len() as u64,
                    _ => return Ok(first),
                }
                next = r.next;
            }
            Ok(n)
        }
    }
}

/// `total_count` of one issue search; 0 when GitHub answers 422 (nothing searchable).
fn search_count(client: &Client, q: &str) -> Result<u64> {
    let path = format!("/search/issues?q={}&per_page=1", encode_query(q));
    let r = client.get(&path)?;
    match r.status {
        200 => Ok(r.body["total_count"].as_u64().unwrap_or(0)),
        422 => Ok(0),
        _ => Err(unexpected(&client.url(&path), &r)),
    }
}

/// Pull requests opened, merged and reviewed, and issues opened and closed, in the
/// range (the same five queries devstats.info runs). Search covers every repository the
/// token can read; `public_only` adds `is:public`, which leaves private ones out.
pub fn search_counts(
    client: &Client,
    login: &str,
    from: NaiveDate,
    to: NaiveDate,
    public_only: bool,
) -> Result<SearchCounts> {
    let mut span = format!("{from}..{to}");
    if public_only {
        span.push_str(" is:public");
    }
    Ok(SearchCounts {
        prs: search_count(client, &format!("author:{login} type:pr created:{span}"))?,
        prs_merged: search_count(
            client,
            &format!("author:{login} type:pr is:merged merged:{span}"),
        )?,
        prs_reviewed: search_count(
            client,
            &format!("reviewed-by:{login} type:pr created:{span}"),
        )?,
        issues: search_count(client, &format!("author:{login} type:issue created:{span}"))?,
        issues_closed: search_count(
            client,
            &format!("author:{login} type:issue is:closed closed:{span}"),
        )?,
    })
}

/// Every public repository the user owns (GitHub lists no private ones here, even to
/// the user's own token).
pub fn owned_repos(client: &Client, login: &str) -> Result<Vec<OwnedRepo>> {
    let path = format!("/users/{login}/repos?type=owner&per_page=100");
    let items = match client.get_all(&path)? {
        Pages::All(items) => items,
        Pages::Stopped { resp, .. } if resp.status == 404 => vec![],
        Pages::Stopped { url, resp } => return Err(unexpected(&url, &resp)),
    };
    Ok(items.iter().filter_map(owned_repo).collect())
}

fn owned_repo(v: &Value) -> Option<OwnedRepo> {
    let name = v["name"].as_str()?.to_string();
    Some(OwnedRepo {
        full_name: v["full_name"].as_str().unwrap_or(&name).to_string(),
        html_url: v["html_url"].as_str().unwrap_or_default().to_string(),
        description: text(&v["description"]),
        language: text(&v["language"]),
        stars: v["stargazers_count"].as_u64().unwrap_or(0),
        forks: v["forks_count"].as_u64().unwrap_or(0),
        fork: v["fork"].as_bool().unwrap_or(false),
        archived: v["archived"].as_bool().unwrap_or(false),
        created: date(&v["created_at"]),
        pushed: date(&v["pushed_at"]),
        name,
    })
}

/// Bytes of code per language for each repository (`/repos/{full_name}/languages`).
/// A repository whose languages cannot be read counts as having none.
pub fn languages(
    client: &Client,
    repos: &[&OwnedRepo],
    jobs: usize,
) -> Result<Vec<Vec<(String, u64)>>> {
    par_map(repos, jobs, |r| {
        let path = format!("/repos/{}/languages", r.full_name);
        let resp = client.get(&path)?;
        let Some(map) = resp.body.as_object().filter(|_| resp.status == 200) else {
            client.ui.debug(&format!(
                "no languages for {} ({})",
                r.full_name, resp.status
            ));
            return Ok(vec![]);
        };
        Ok(map
            .iter()
            .filter_map(|(k, v)| v.as_u64().map(|b| (k.clone(), b)))
            .collect())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn windows_cover_the_range_in_year_chunks() {
        assert_eq!(
            year_windows(d("2026-01-01"), d("2026-12-31")),
            [(d("2026-01-01"), d("2026-12-31"))]
        );
        let w = year_windows(d("2024-01-01"), d("2026-03-01"));
        assert_eq!(w.len(), 3);
        assert_eq!(w[0], (d("2024-01-01"), d("2024-12-30")));
        assert_eq!(w[1].0, d("2024-12-31"));
        assert_eq!(w[2].1, d("2026-03-01"));
        for pair in w.windows(2) {
            assert_eq!(
                pair[0].1 + Duration::days(1),
                pair[1].0,
                "no gap, no overlap"
            );
        }
        assert!(year_windows(d("2026-02-01"), d("2026-01-01")).is_empty());
    }

    #[test]
    fn month_windows_split_at_month_ends() {
        let w = month_windows(d("2025-12-03"), d("2026-02-10"));
        assert_eq!(
            w,
            [
                (d("2025-12-03"), d("2025-12-31")),
                (d("2026-01-01"), d("2026-01-31")),
                (d("2026-02-01"), d("2026-02-10")),
            ]
        );
        assert_eq!(month_windows(d("2026-01-01"), d("2026-12-31")).len(), 12);
    }

    #[test]
    fn local_day_undoes_the_utc_offset() {
        assert_eq!(local_day("2026-08-31T07:00:00Z"), Some(d("2026-08-31")));
        assert_eq!(local_day("2026-08-30T22:00:00Z"), Some(d("2026-08-31")));
        assert_eq!(local_day("2026-08-31T00:00:00Z"), Some(d("2026-08-31")));
        assert_eq!(local_day("junk"), None);
    }

    #[test]
    fn merge_activity_sums_projects_and_days() {
        let month = json!({
            "commitContributionsByRepository": [
                {"repository": {"nameWithOwner": "a/x", "url": "https://github.com/a/x"},
                 "contributions": {"totalCount": 5, "pageInfo": {"hasNextPage": false}, "nodes": [
                    {"occurredAt": "2026-03-02T07:00:00Z", "commitCount": 3},
                    {"occurredAt": "2026-03-03T07:00:00Z", "commitCount": 2}]}},
                {"repository": {"nameWithOwner": "b/y", "url": "https://github.com/b/y"},
                 "contributions": {"totalCount": 4, "pageInfo": {"hasNextPage": false}, "nodes": [
                    {"occurredAt": "2026-03-02T07:00:00Z", "commitCount": 4}]}}
            ],
            "pullRequestContributionsByRepository": [
                {"repository": {"nameWithOwner": "c/z", "url": "https://github.com/c/z", "stargazerCount": 31}, "contributions": {"totalCount": 2}}
            ],
            "issueContributionsByRepository": [],
            "pullRequestReviewContributionsByRepository": [
                {"repository": {"nameWithOwner": "a/x", "url": "https://github.com/a/x"}, "contributions": {"totalCount": 1}}
            ]
        });
        let mut a = RepoActivity::default();
        for _ in 0..2 {
            merge_activity(&mut a, &month, d("2026-03-01"), d("2026-03-31"), false);
        }
        assert_eq!(a.projects.len(), 3);
        assert_eq!(a.projects["a/x"].commits, 10);
        assert_eq!(a.projects["a/x"].reviews, 2);
        assert_eq!(a.projects["a/x"].total(), 12);
        assert_eq!(a.projects["c/z"].prs, 4);
        assert_eq!(a.projects["c/z"].stars, 31, "a total, not summed by month");
        assert_eq!(a.projects["a/x"].stars, 0);
        assert_eq!(a.commits_per_day[&d("2026-03-02")], 14);
        assert!(!a.truncated);
        assert!(!a.projects["a/x"].private);
    }

    #[test]
    fn merge_window_keeps_days_inside_the_window() {
        let c = json!({
            "contributionCalendar": {"totalContributions": 9, "weeks": [
                {"contributionDays": [
                    {"date": "2025-12-31", "contributionCount": 4},
                    {"date": "2026-01-01", "contributionCount": 2},
                ]},
                {"contributionDays": [{"date": "2026-01-02", "contributionCount": 3}]}
            ]},
            "totalCommitContributions": 5,
            "totalIssueContributions": 1,
            "totalPullRequestContributions": 2,
            "totalPullRequestReviewContributions": 1,
            "restrictedContributionsCount": 7
        });
        let mut cal = Calendar::default();
        merge_window(&mut cal, &c, d("2026-01-01"), d("2026-12-31"));
        assert_eq!(cal.days, [(d("2026-01-01"), 2), (d("2026-01-02"), 3)]);
        assert_eq!(cal.total, 5, "the 2025 day is outside the window");
        assert_eq!(
            (cal.commits, cal.prs, cal.reviews, cal.issues),
            (5, 2, 1, 1)
        );
        assert_eq!(cal.restricted, 7);
        assert_eq!(
            cal.unlisted, 0,
            "fewer days than typed counts: no underflow"
        );

        let c = json!({
            "contributionCalendar": {"weeks": [
                {"contributionDays": [{"date": "2026-01-02", "contributionCount": 20}]}
            ]},
            "totalCommitContributions": 5,
            "totalIssueContributions": 1,
            "totalPullRequestContributions": 2,
            "totalPullRequestReviewContributions": 1,
            "totalRepositoryContributions": 1,
            "restrictedContributionsCount": 7
        });
        merge_window(&mut cal, &c, d("2026-01-01"), d("2026-12-31"));
        assert_eq!(cal.unlisted, 3, "20 - 17");
    }

    #[test]
    fn timed_out_spots_github_giving_up_on_a_heavy_query() {
        use super::Resp;
        let resp = |status: u16, body: Value| Resp {
            status,
            body,
            next: None,
            last: None,
        };
        let ok =
            json!({"data": {"user": {"contributionsCollection": {"totalCommitContributions": 1}}}});
        assert!(!timed_out(&resp(200, ok)));
        assert!(timed_out(&resp(502, Value::Null)));
        assert!(timed_out(&resp(504, Value::Null)));
        assert!(
            !timed_out(&resp(500, Value::Null)),
            "a plain 500 is not a timeout"
        );
        assert!(!timed_out(&resp(401, Value::Null)));
        let err = |m: &str| json!({"errors": [{"message": m}]});
        assert!(timed_out(&resp(
            200,
            err("Something went wrong while executing your query on 2026-12-04T10:46:53Z.")
        )));
        assert!(timed_out(&resp(200, err("Query timeout"))));
        assert!(!timed_out(&resp(
            200,
            err("Could not resolve to a User with the login of 'nobody'.")
        )));
        assert!(
            timed_out(&resp(
                200,
                json!({"data": {"user": {"contributionsCollection": null}}})
            )),
            "a 200 with no collection and no error"
        );
    }
}
