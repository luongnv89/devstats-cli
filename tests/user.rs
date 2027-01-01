//! `--user` end to end against a mock GitHub API (REST + GraphQL).

mod common;
use common::*;
use mockito::{Matcher, ServerGuard};
use predicates::prelude::*;
use serde_json::{json, Value};

const TOKEN: &str = "user-test-token";

/// User `octo`: a 2026 calendar with a 3-day streak in March, 4 owned repos (one
/// fork, one archived), and fixed search counts.
fn mock_octo(server: &mut ServerGuard) -> Vec<mockito::Mock> {
    let day = |date: &str, n: u64| json!({"date": date, "contributionCount": n});
    let calendar = json!({"data": {"user": {"contributionsCollection": {
        "contributionCalendar": {"totalContributions": 19, "weeks": [
            {"contributionDays": [day("2025-12-31", 50), day("2026-01-01", 1)]},
            {"contributionDays": [day("2026-03-02", 4), day("2026-03-03", 5), day("2026-03-04", 6), day("2026-03-05", 0)]},
            {"contributionDays": [day("2026-09-09", 3)]}
        ]},
        "totalCommitContributions": 12,
        "totalIssueContributions": 2,
        "totalPullRequestContributions": 3,
        "totalPullRequestReviewContributions": 2,
        "restrictedContributionsCount": 4
    }}}});
    let count = |n: u64| json!({"total_count": n, "incomplete_results": false, "items": []});
    let search = |server: &mut ServerGuard, needle: &str, n: u64| {
        server
            .mock("GET", path("/search/issues"))
            .match_query(Matcher::Regex(needle.into()))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(count(n).to_string())
            .create()
    };
    let repo = |name: &str, stars: u64, fork: bool, archived: bool, pushed: &str| {
        json!({
            "name": name, "full_name": format!("octo/{name}"),
            "html_url": format!("https://github.com/octo/{name}"),
            "description": format!("{name} repo"), "language": "Rust",
            "stargazers_count": stars, "forks_count": stars / 10,
            "fork": fork, "archived": archived,
            "created_at": "2026-02-01T00:00:00Z", "pushed_at": format!("{pushed}T00:00:00Z")
        })
    };
    vec![
        json_mock(
            server,
            "/users/octo",
            200,
            json!({
                "login": "octo", "type": "User", "name": "Octo Cat", "bio": "Builds things",
                "avatar_url": "https://avatars.example/octo", "html_url": "https://github.com/octo",
                "followers": 1234, "following": 5, "public_repos": 4,
                "created_at": "2015-04-01T00:00:00Z"
            }),
        ),
        server
            .mock("POST", "/graphql")
            .match_header("authorization", format!("Bearer {TOKEN}").as_str())
            .match_body(Matcher::AllOf(vec![
                Matcher::PartialJson(json!({"variables": {"login": "octo"}})),
                Matcher::Regex("contributionCalendar".into()),
            ]))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(calendar.to_string())
            .create(),
        // Per-repository activity: March has it all, every other month is empty.
        activity_mock(server, r#""from":"2026-03-01"#, activity_march()),
        activity_mock(
            server,
            r#""from":"2026-(0[124-9]|1[0-2])-01"#,
            json!({"data": {"user": {"contributionsCollection": {
                "commitContributionsByRepository": [],
                "pullRequestContributionsByRepository": [],
                "issueContributionsByRepository": [],
                "pullRequestReviewContributionsByRepository": []
            }}}}),
        ),
        search(server, r"is%3Amerged|is:merged", 7),
        search(server, r"reviewed-by", 5),
        search(server, r"is%3Aclosed|is:closed", 2),
        search(server, r"^q=author:octo\+type:pr\+created", 9),
        search(server, r"^q=author:octo\+type:issue\+created", 3),
        json_mock(
            server,
            "/users/octo/repos",
            200,
            json!([
                repo("rocket", 500, false, false, "2026-06-01"),
                repo("old", 40, false, true, "2020-01-01"),
                repo("forked", 900, true, false, "2026-05-01"),
                repo("site", 0, false, false, "2026-03-01"),
            ]),
        ),
        json_mock(
            server,
            "/repos/octo/rocket/languages",
            200,
            json!({"Rust": 900, "Shell": 100}),
        ),
        json_mock(
            server,
            "/repos/octo/site/languages",
            200,
            json!({"HTML": 1000}),
        ),
    ]
}

fn activity_mock(server: &mut ServerGuard, month: &str, body: Value) -> mockito::Mock {
    server
        .mock("POST", "/graphql")
        .match_body(Matcher::AllOf(vec![
            Matcher::Regex("commitContributionsByRepository".into()),
            Matcher::Regex("stargazerCount".into()),
            Matcher::Regex(month.into()),
        ]))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(body.to_string())
        .create()
}

/// March 2026: 12 commits, to octo/rocket and to friends/lib (11 on Mar 3 across both),
/// PRs to upstream/big, a review on friends/lib.
fn activity_march() -> Value {
    let repo = |name: &str, stars: u64| {
        json!({
            "nameWithOwner": name, "url": format!("https://github.com/{name}"),
            "isPrivate": false, "stargazerCount": stars
        })
    };
    let days = |list: &[(&str, u64)]| {
        json!({
            "totalCount": list.iter().map(|(_, n)| n).sum::<u64>(),
            "pageInfo": {"hasNextPage": false},
            "nodes": list.iter().map(|(d, n)| json!({"occurredAt": format!("{d}T07:00:00Z"), "commitCount": n})).collect::<Vec<_>>()
        })
    };
    json!({"data": {"user": {"contributionsCollection": {
        "commitContributionsByRepository": [
            {"repository": repo("octo/rocket", 500), "contributions": days(&[("2026-03-02", 1), ("2026-03-03", 6)])},
            {"repository": repo("friends/lib", 0), "contributions": days(&[("2026-03-03", 5)])}
        ],
        "pullRequestContributionsByRepository": [
            {"repository": repo("upstream/big", 181_000), "contributions": {"totalCount": 3}}
        ],
        "issueContributionsByRepository": [],
        "pullRequestReviewContributionsByRepository": [
            {"repository": repo("friends/lib", 0), "contributions": {"totalCount": 1}}
        ]
    }}}})
}

fn run(server: &ServerGuard, extra: &[&str]) -> Value {
    let out = devstats()
        .args([
            "--user", "octo", "--year", "2026", "--format", "json", "--token", TOKEN,
        ])
        .args(["--api-url", &server.url()])
        .args(extra)
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    serde_json::from_slice(&out).expect("stdout is JSON")
}

#[test]
fn json_report_has_the_wrapped_stats() {
    let mut server = mockito::Server::new();
    let _m = mock_octo(&mut server);
    let r = run(&server, &[]);
    assert_eq!(r["user"]["login"], "octo");
    assert_eq!(r["user"]["followers"], 1234);
    assert_eq!(r["range"]["year"], 2026);
    assert_eq!(r["range"]["since"], "2026-01-01");
    let t = &r["totals"];
    assert_eq!(t["contributions"], 19, "the 2025 day is outside the year");
    assert_eq!(t["commits"], 12);
    assert_eq!(t["public_commits"], 12);
    assert_eq!(
        (
            t["private_commits"].as_u64(),
            t["private_scanned"].as_bool()
        ),
        (Some(0), Some(false)),
        "the token is not octo's own"
    );
    assert_eq!(t["private_contributions"], 4);
    assert_eq!(
        (
            t["prs"].as_u64(),
            t["prs_merged"].as_u64(),
            t["prs_reviewed"].as_u64()
        ),
        (Some(9), Some(7), Some(5))
    );
    assert_eq!(
        (t["issues"].as_u64(), t["issues_closed"].as_u64()),
        (Some(3), Some(2))
    );
    assert_eq!(t["stars"], 540, "forks are left out; archived repos count");
    assert_eq!(t["repos_owned"], 3);
    assert_eq!(t["repos_created"], 3);
    let h = &r["highlights"];
    assert_eq!(h["longest_streak"]["days"], 3);
    assert_eq!(h["longest_streak"]["start"], "2026-03-02");
    assert_eq!(h["best_month"]["name"], "March");
    assert_eq!(h["best_day"]["date"], "2026-03-04");
    assert_eq!(h["best_weekday"]["day"], "Wed");
    assert_eq!(r["monthly"].as_array().unwrap().len(), 12);
    assert_eq!(r["languages"][0]["name"], "HTML");
    assert_eq!(r["languages"][0]["percentage"], 50.0);
    assert_eq!(r["top_repos"][0]["name"], "rocket");
    let insights = r["insights"].as_array().unwrap();
    assert_eq!(
        insights.len(),
        1,
        "12 commits a year and a 78% merge rate earn nothing"
    );
    assert_eq!(insights[0]["title"], "HTML Specialist");
    assert!(r["power"]["level"].is_string());
    assert_eq!(t["projects"], 3);
    assert_eq!(h["most_commits_day"]["date"], "2026-03-03");
    assert_eq!(h["most_commits_day"]["count"], 11);
    let top: Vec<_> = r["top_projects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            (
                p["name"].as_str().unwrap(),
                p["contributions"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        top,
        [("octo/rocket", 7), ("friends/lib", 6), ("upstream/big", 3)]
    );
    let stars: Vec<_> = r["top_projects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["stars"].as_u64())
        .collect();
    assert_eq!(
        stars,
        [Some(500), Some(0), Some(181_000)],
        "whoever owns the project"
    );
}

#[test]
fn include_forks_and_exclude_archived_shape_the_repositories() {
    let mut server = mockito::Server::new();
    let _m = mock_octo(&mut server);
    let _l = json_mock(
        &mut server,
        "/repos/octo/forked/languages",
        200,
        json!({"Go": 10}),
    );
    let r = run(&server, &["--include-forks", "--exclude-archived"]);
    assert_eq!(r["totals"]["stars"], 1400);
    assert_eq!(r["top_repos"][0]["name"], "forked");
}

#[test]
fn table_tsv_and_html_outputs() {
    let mut server = mockito::Server::new();
    let _m = mock_octo(&mut server);
    let base = [
        "--user",
        "https://github.com/octo",
        "--year",
        "2026",
        "--token",
        TOKEN,
    ];
    devstats()
        .args(base)
        .args(["--api-url", &server.url(), "--format", "tsv"])
        .assert()
        .success()
        .stdout(predicate::str::starts_with(
            "octo\t19\t12\t9\t7\t5\t3\t2\t540\t54\t3\t",
        ));
    let card = |extra: &[&str]| {
        let out = devstats()
            .args(base)
            .args(["--api-url", &server.url()])
            .args(extra)
            .env("FORCE_COLOR", "1")
            .env("NO_COLOR", "1")
            .env("COLUMNS", "100")
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        String::from_utf8(out).unwrap()
    };
    let summary = card(&[]);
    for want in [
        "github.com/octo",
        "19 contributions",
        "projects contributed to",
        "540   stars as of ",
        "★ 181.0K  3",
        "3   longest streak (days) · Mar 2 → Mar 4",
        "Mar 4   best day · 6 contributions",
        "◆ best day Mar 4 (6)",
        "top open-source projects",
        "1  octo/rocket",
        "made with devstats",
    ] {
        assert!(summary.contains(want), "missing {want}:\n{summary}");
    }
    assert!(!summary.contains("@octo"), "no handle in the header");
    assert!(
        !summary.contains("power level"),
        "the summary is the default"
    );
    let text = card(&["--full"]);
    for want in [
        "@octo",
        "highlights",
        "best month",
        "March",
        "languages",
        "power level",
    ] {
        assert!(text.contains(want), "missing {want}:\n{text}");
    }
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("card.html");
    devstats()
        .args(base)
        .args(["--api-url", &server.url(), "--format", "json", "--quiet"])
        .arg(format!("--html={}", file.display()))
        .assert()
        .success();
    let page = std::fs::read_to_string(&file).unwrap();
    assert!(page.contains("\"login\":\"octo\""));
    assert!(!page.contains("__DEVSTATS_DATA__"));
    assert!(
        page.contains("summary card"),
        "--html writes the summary card by default"
    );
    devstats()
        .args(base)
        .args([
            "--api-url",
            &server.url(),
            "--format",
            "json",
            "--quiet",
            "--full",
        ])
        .arg(format!("--html={}", file.display()))
        .assert()
        .success();
    let page = std::fs::read_to_string(&file).unwrap();
    assert!(page.contains("user card") && !page.contains("summary card"));
}

#[test]
fn user_mode_needs_a_token() {
    devstats()
        .args(["--user", "octo", "--api-url", "http://127.0.0.1:9"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("--user needs a GitHub token"));
}

#[test]
fn unknown_user_and_organizations_are_input_errors() {
    let mut server = mockito::Server::new();
    let _a = json_mock(
        &mut server,
        "/users/ghost",
        404,
        json!({"message": "Not Found"}),
    );
    let _b = json_mock(
        &mut server,
        "/users/acme",
        200,
        json!({"login": "acme", "type": "Organization"}),
    );
    let args = |login: &str| {
        vec![
            "--user".to_string(),
            login.to_string(),
            "--token".into(),
            TOKEN.into(),
            "--api-url".into(),
            server.url(),
        ]
    };
    devstats()
        .args(args("ghost"))
        .assert()
        .code(3)
        .stderr(predicate::str::contains("'ghost' was not found"));
    devstats()
        .args(args("acme"))
        .assert()
        .code(3)
        .stderr(predicate::str::contains("is an organization"));
}

#[test]
fn user_conflicts_with_org_only_flags_and_year_with_period() {
    for extra in [
        &["acme"][..],
        &["--per-org"],
        &["--sort", "prs"],
        &["--top", "5"],
    ] {
        devstats()
            .args(["--user", "octo"])
            .args(extra)
            .assert()
            .code(2);
    }
    devstats()
        .args(["acme", "--full", "--api-url", "http://127.0.0.1:9"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("--full works only with --user"));
    devstats()
        .args(["--user", "octo", "--year", "2026", "--period", "3m"])
        .assert()
        .code(2);
    devstats()
        .args(["--user", "octo", "--year", "2007"])
        .assert()
        .code(2);
}

/// The token is octo's own: devstats lists the private repositories it can read and
/// counts octo's commits on each (one request each, from the `rel="last"` page).
fn mock_private(server: &mut ServerGuard) -> Vec<mockito::Mock> {
    let repo = |full: &str, owner: &str, fork: bool, created: &str, pushed: &str| {
        json!({
            "full_name": full, "private": true, "fork": fork, "owner": {"login": owner},
            "created_at": format!("{created}T00:00:00Z"), "pushed_at": format!("{pushed}T00:00:00Z")
        })
    };
    let commits = |server: &mut ServerGuard, full: &str, last: Option<u64>, items: usize| {
        let mut m = server
            .mock("GET", path(&format!("/repos/{full}/commits")))
            .match_query(Matcher::AllOf(vec![
                Matcher::UrlEncoded("author".into(), "octo".into()),
                Matcher::UrlEncoded("per_page".into(), "1".into()),
                Matcher::UrlEncoded("since".into(), "2026-01-01T00:00:00Z".into()),
            ]))
            .with_status(200)
            .with_header("content-type", "application/json");
        if let Some(n) = last {
            let base = format!(
                "{}/repos/{full}/commits?author=octo&per_page=1",
                server.url()
            );
            m = m.with_header(
                "link",
                &format!(r#"<{base}&page=2>; rel="next", <{base}&page={n}>; rel="last""#),
            );
        }
        m.with_body(json!(vec![json!({"sha": "x"}); items]).to_string())
            .create()
    };
    vec![
        json_mock(server, "/user", 200, json!({"login": "Octo"})),
        server
            .mock("GET", path("/user/repos"))
            .match_query(Matcher::UrlEncoded("visibility".into(), "private".into()))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(
                json!([
                    repo("octo/secret", "octo", false, "2026-04-01", "2026-09-01"),
                    repo("acme/internal", "acme", false, "2020-01-01", "2026-05-01"),
                    repo("octo/one", "octo", false, "2025-01-01", "2026-02-01"),
                    repo("octo/stale", "octo", false, "2020-01-01", "2024-01-01"),
                    repo("octo/fork", "octo", true, "2026-02-01", "2026-06-01"),
                    repo("octo/empty", "octo", false, "2026-07-01", "2026-07-01"),
                ])
                .to_string(),
            )
            .create(),
        commits(server, "octo/secret", Some(37), 1),
        commits(server, "acme/internal", Some(5), 1),
        commits(server, "octo/one", None, 1),
        json_mock(
            server,
            "/repos/octo/empty/commits",
            409,
            json!({"message": "Git Repository is empty."}),
        ),
    ]
}

#[test]
fn own_token_counts_commits_in_private_repositories() {
    let mut server = mockito::Server::new();
    let _m = mock_octo(&mut server);
    let _p = mock_private(&mut server);
    let r = run(&server, &[]);
    let t = &r["totals"];
    assert_eq!(t["private_scanned"], true);
    assert_eq!(
        t["private_repos_scanned"], 4,
        "not the stale repo or the fork"
    );
    assert_eq!(
        t["private_commits"], 43,
        "37 + 5 + 1; the empty repo counts 0"
    );
    assert_eq!(t["public_commits"], 12);
    assert_eq!(t["commits"], 55);
    assert_eq!(t["projects"], 6, "3 public + 3 private with commits");
    assert_eq!(
        t["repos_created"], 5,
        "3 public + octo/secret + octo/empty; not acme's or the fork"
    );
    let names: Vec<_> = r["top_projects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert!(!names.contains(&"octo/secret"), "top projects stay public");
    assert!(r["notes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|n| n.as_str().unwrap().contains("43 in private repositories")));

    // --public-only leaves them out.
    let r = run(&server, &["--public-only"]);
    assert_eq!(r["totals"]["commits"], 12);
    assert_eq!(r["totals"]["private_scanned"], false);
}

const MARCH: (&str, &str) = ("2026-03-01", "2026-03-31");

fn repo_entry(name: &str, private: bool, day: &str, n: u64) -> Value {
    json!({
        "repository": {
            "nameWithOwner": name, "url": format!("https://github.com/{name}"),
            "isPrivate": private, "stargazerCount": 0
        },
        "contributions": {
            "totalCount": n, "pageInfo": {"hasNextPage": false},
            "nodes": [{"occurredAt": format!("{day}T00:00:00Z"), "commitCount": n}]
        }
    })
}

/// `octo` in March 2026: 12 commits, 3 pull requests and 2 reviews in public
/// repositories. With `readable`, GitHub counts the private octo/vault (30 commits, 4
/// pull requests, 5 reviews) like any other repository and names it, and a private
/// repository was created; else that work is only the `restricted` number. Search
/// finds 20 of each kind, 8 with `is:public`.
fn mock_march(server: &mut ServerGuard, readable: bool, restricted: u64) -> Vec<mockito::Mock> {
    let (mut commits, mut prs, mut reviews) = (
        vec![repo_entry("octo/rocket", false, "2026-03-02", 12)],
        vec![repo_entry("upstream/big", false, "2026-03-03", 3)],
        vec![repo_entry("octo/rocket", false, "2026-03-03", 2)],
    );
    if readable {
        commits.push(repo_entry("octo/vault", true, "2026-03-05", 30));
        prs.push(repo_entry("octo/vault", true, "2026-03-05", 4));
        reviews.push(repo_entry("octo/vault", true, "2026-03-05", 5));
    }
    let extra = if readable { 1 } else { 0 };
    let days = json!([{"contributionDays": [
        {"date": "2026-03-02", "contributionCount": 17},
        {"date": "2026-03-05", "contributionCount": extra * 40 + restricted}
    ]}]);
    let calendar = json!({"data": {"user": {"contributionsCollection": {
        "contributionCalendar": {"weeks": days},
        "totalCommitContributions": 12 + 30 * extra,
        "totalIssueContributions": 0,
        "totalPullRequestContributions": 3 + 4 * extra,
        "totalPullRequestReviewContributions": 2 + 5 * extra,
        "totalRepositoryContributions": extra,
        "restrictedContributionsCount": restricted
    }}}});
    let activity = json!({"data": {"user": {"contributionsCollection": {
        "commitContributionsByRepository": commits,
        "pullRequestContributionsByRepository": prs,
        "issueContributionsByRepository": [],
        "pullRequestReviewContributionsByRepository": reviews,
        "repositoryContributions": {"nodes": vec![json!({"repository": {"isPrivate": true}}); extra as usize]}
    }}}});
    let (from, to) = MARCH;
    let mut search = |query: &str, n: u64| {
        server
            .mock("GET", path("/search/issues"))
            .match_query(Matcher::Regex(query.into()))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(json!({"total_count": n, "items": []}).to_string())
            .create()
    };
    vec![
        search(r"2026-03-31&per_page=1$", 20).expect_at_least(0),
        search(r"2026-03-31\+is(:|%3A)public&per_page=1$", 8).expect_at_least(0),
        window_mock(server, "contributionCalendar", from, to, 200, calendar),
        window_mock(server, "stargazerCount", from, to, 200, activity),
        json_mock(
            server,
            "/users/octo",
            200,
            json!({"login": "octo", "type": "User", "html_url": "https://github.com/octo"}),
        ),
        json_mock(
            server,
            "/users/octo/repos",
            200,
            json!([{
                "name": "rocket", "full_name": "octo/rocket", "stargazers_count": 5,
                "created_at": "2026-03-01T00:00:00Z", "pushed_at": "2020-01-01T00:00:00Z"
            }]),
        ),
    ]
}

/// The token is octo's own and can list `repos`, each with 30 commits by octo.
fn mock_own_token(server: &mut ServerGuard, repos: &[&str]) -> Vec<mockito::Mock> {
    let listing: Vec<Value> = repos
        .iter()
        .map(|full| {
            json!({
                "full_name": full, "private": true, "fork": false, "owner": {"login": "octo"},
                "created_at": "2026-03-04T00:00:00Z", "pushed_at": "2026-03-05T00:00:00Z"
            })
        })
        .collect();
    let mut mocks = vec![
        json_mock(server, "/user", 200, json!({"login": "octo"})),
        json_mock(server, "/user/repos", 200, json!(listing)),
    ];
    for full in repos {
        let url = format!("{}/repos/{full}/commits?page=30", server.url());
        mocks.push(
            server
                .mock("GET", path(&format!("/repos/{full}/commits")))
                .with_status(200)
                .with_header("content-type", "application/json")
                .with_header(
                    "link",
                    &format!(r#"<{url}>; rel="next", <{url}>; rel="last""#),
                )
                .with_body(r#"[{"sha": "x"}]"#)
                .create(),
        );
    }
    mocks
}

fn march(server: &ServerGuard, extra: &[&str]) -> assert_cmd::assert::Assert {
    devstats()
        .args(["--user", "octo", "--since", MARCH.0, "--until", MARCH.1])
        .args(["--token", TOKEN, "--api-url", &server.url()])
        .args(extra)
        .assert()
        .success()
}

fn march_json(server: &ServerGuard, extra: &[&str]) -> Value {
    let out = march(server, &[&["--format", "json"], extra].concat());
    serde_json::from_slice(&out.get_output().stdout).expect("stdout is JSON")
}

/// commits, public, private, prs, prs_merged, prs_reviewed, issues, issues_closed,
/// reviews, projects, repos_created.
fn counts(r: &Value) -> [u64; 11] {
    [
        "commits",
        "public_commits",
        "private_commits",
        "prs",
        "prs_merged",
        "prs_reviewed",
        "issues",
        "issues_closed",
        "reviews",
        "projects",
        "repos_created",
    ]
    .map(|k| r["totals"][k].as_u64().unwrap_or_else(|| panic!("{k}")))
}

const PUBLIC_ONLY: [u64; 11] = [12, 12, 0, 8, 8, 8, 8, 8, 2, 2, 1];

fn has_note(r: &Value, needle: &str) -> bool {
    let notes = r["notes"].as_array().unwrap();
    notes.iter().any(|n| n.as_str().unwrap().contains(needle))
}

const INCLUDES_PRIVATE: &str = "Contributions, the calendar, streaks, active days and the best day, weekday and month include private contributions.";

#[test]
fn own_token_splits_the_commits_the_calendar_counts_by_visibility() {
    let mut server = mockito::Server::new();
    let _m = mock_march(&mut server, true, 0);
    let _o = mock_own_token(&mut server, &["octo/vault"]);
    let r = march_json(&server, &[]);
    assert_eq!(
        counts(&r),
        [42, 12, 30, 20, 20, 20, 20, 20, 7, 3, 2],
        "octo/vault is in the calendar already: scanning it adds nothing"
    );
    assert_eq!(r["totals"]["contributions"], 57);
    assert_eq!(r["highlights"]["most_commits_day"]["count"], 30);
    assert!(has_note(&r, "Commits include 30 in private repositories"));

    let r = march_json(&server, &["--public-only"]);
    assert_eq!(counts(&r), PUBLIC_ONLY);
    assert_eq!(r["highlights"]["most_commits_day"]["count"], 12);
    assert_eq!(r["power"]["score"], 64, "12 + 5 x 8 + 2 x 8 + 10 x 1 = 78");
    assert_eq!(r["totals"]["contributions"], 57, "GitHub can't filter it");
    assert_eq!(r["totals"]["contributions_include_private"], true);
    assert!(has_note(&r, INCLUDES_PRIVATE));
}

#[test]
fn own_token_with_restricted_contributions_adds_the_scanned_repositories() {
    let mut server = mockito::Server::new();
    let _m = mock_march(&mut server, false, 35);
    let _o = mock_own_token(&mut server, &["octo/vault"]);
    let r = march_json(&server, &[]);
    assert_eq!(counts(&r), [42, 12, 30, 20, 20, 20, 20, 20, 2, 3, 2]);
    assert_eq!(r["totals"]["private_contributions"], 35);

    let r = march_json(&server, &["--public-only"]);
    assert_eq!(counts(&r), PUBLIC_ONLY);
    assert!(has_note(&r, INCLUDES_PRIVATE));
}

#[test]
fn another_users_token_counts_public_work_with_and_without_the_flag() {
    for restricted in [0, 35] {
        let mut server = mockito::Server::new();
        let _m = mock_march(&mut server, false, restricted);
        let _u = json_mock(&mut server, "/user", 200, json!({"login": "someone"}));
        let r = march_json(&server, &[]);
        assert_eq!(counts(&r), [12, 12, 0, 20, 20, 20, 20, 20, 2, 2, 1]);
        assert_eq!(r["totals"]["private_scanned"], false);
        let hint = "Run with the user's own token";
        assert_eq!(has_note(&r, hint), restricted > 0);

        let r = march_json(&server, &["--public-only"]);
        assert_eq!(counts(&r), PUBLIC_ONLY);
        assert_eq!(has_note(&r, INCLUDES_PRIVATE), restricted > 0);
        let none = "None of the contributions in this range are private.";
        assert_eq!(has_note(&r, none), restricted == 0);
    }
}

#[test]
fn public_only_says_which_numbers_include_private_work() {
    let card = "contributions, calendar, streak, best day and most active";
    let full = "include private work; commits are public only";
    let warning = "contributions, active days and streaks include private contributions";
    for (readable, labelled) in [(true, true), (false, false)] {
        let mut server = mockito::Server::new();
        let _m = mock_march(&mut server, readable, 0);
        let _u = json_mock(&mut server, "/user", 200, json!({"login": "someone"}));
        let show = |extra: &[&str]| {
            let out = devstats()
                .args(["--user", "octo", "--since", MARCH.0, "--until", MARCH.1])
                .args(["--token", TOKEN, "--api-url", &server.url()])
                .args(extra)
                .envs([("FORCE_COLOR", "1"), ("NO_COLOR", "1"), ("COLUMNS", "140")])
                .output()
                .unwrap();
            let text = |b: Vec<u8>| String::from_utf8(b).unwrap();
            (text(out.stdout), text(out.stderr))
        };
        assert_eq!(show(&["--public-only"]).0.contains(card), labelled);
        let out = show(&["--public-only", "--full"]).0;
        assert_eq!(out.contains(full), labelled, "{out}");
        let (tsv, err) = show(&["--public-only", "--format", "tsv"]);
        assert_eq!(tsv.lines().count(), 1);
        assert_eq!(err.contains(warning), labelled, "{err}");
        assert!(!show(&[]).0.contains(card), "only with --public-only");
    }
}

/// `contributions_include_private` and `contributions_may_include_private`.
fn privacy(r: &Value) -> (bool, bool) {
    let flag = |k: &str| r["totals"][k].as_bool().unwrap_or_else(|| panic!("{k}"));
    (
        flag("contributions_include_private"),
        flag("contributions_may_include_private"),
    )
}

#[test]
fn each_sign_of_private_work_is_enough_for_the_label() {
    // One public commit, plus one thing: (what, calendar count for it, certain, possible).
    for (sign, repositories, certain, possible) in [
        ("nothing", 0, false, false),
        ("listed", 0, true, false),
        ("created", 1, true, false),
        ("unlisted", 0, false, true),
    ] {
        let mut server = mockito::Server::new();
        let _rest = mock_octo_rest(&mut server);
        let _u = json_mock(&mut server, "/user", 200, json!({"login": "someone"}));
        let commits = if sign == "listed" { 2 } else { 1 };
        let days = if sign == "nothing" { 1 } else { 2 };
        let mut calendar = calendar_body(&[("2026-03-02", days)], commits);
        let mut activity = many_repos("a", "2026-03-02", 1, (sign == "listed") as usize);
        let collection = "/data/user/contributionsCollection";
        calendar.pointer_mut(collection).unwrap()["totalRepositoryContributions"] =
            json!(repositories);
        activity.pointer_mut(collection).unwrap()["repositoryContributions"] =
            json!({"nodes": vec![json!({"repository": {"isPrivate": true}}); repositories]});
        let (from, to) = MARCH;
        let _c = window_mock(&mut server, "contributionCalendar", from, to, 200, calendar);
        let list = "commitContributionsByRepository";
        let _a = window_mock(&mut server, list, from, to, 200, activity);

        let r = march_json(&server, &["--public-only"]);
        assert_eq!(privacy(&r), (certain, possible), "{sign}");
        assert_eq!(has_note(&r, INCLUDES_PRIVATE), certain, "{sign}");
        assert_eq!(
            has_note(&r, "month may include private"),
            possible,
            "{sign}"
        );
        let tsv = march(&server, &["--public-only", "--format", "tsv"]);
        let err = String::from_utf8_lossy(&tsv.get_output().stderr).into_owned();
        assert_eq!(err.contains("streaks include private"), certain, "{err}");
        assert_eq!(
            err.contains("streaks may include private"),
            possible,
            "{err}"
        );

        // Another user's token without the flag: no label, whatever the sign.
        let card = devstats()
            .args(["--user", "octo", "--since", from, "--until", to])
            .args(["--token", TOKEN, "--api-url", &server.url()])
            .envs([("FORCE_COLOR", "1"), ("NO_COLOR", "1")])
            .assert()
            .success();
        let card = String::from_utf8_lossy(&card.get_output().stdout).into_owned();
        assert!(!card.contains("include private"), "{card}");
    }
}

#[test]
fn a_dropped_connection_does_not_name_the_private_repository() {
    let mut server = mockito::Server::new();
    let _m = mock_march(&mut server, false, 0);
    let mut own = mock_own_token(&mut server, &["octo/vault"]);
    own.pop().unwrap().remove();
    // Nothing listens on port 9, so following the redirect is a transport error, whose
    // text starts with the URL.
    let _down = server
        .mock("GET", path("/repos/octo/vault/commits"))
        .with_status(302)
        .with_header("location", "http://127.0.0.1:9/repos/octo/vault/commits")
        .create();
    let run = devstats()
        .args(["--user", "octo", "--since", MARCH.0, "--until", MARCH.1])
        .args(["--token", TOKEN, "--api-url", &server.url(), "--verbose"])
        .assert()
        .code(1)
        .stderr(predicate::str::contains(
            "network error on (a private repository)",
        ))
        .stderr(predicate::str::contains("cannot reach the GitHub API"));
    let out = run.get_output();
    for bytes in [&out.stdout, &out.stderr] {
        let text = String::from_utf8_lossy(bytes);
        assert!(!text.contains("vault"), "{text}");
    }
}

#[test]
fn no_output_names_a_private_repository() {
    let mut server = mockito::Server::new();
    let _m = mock_march(&mut server, true, 0);
    // octo/attic is in no list: only the scan finds it.
    let _o = mock_own_token(&mut server, &["octo/vault", "octo/attic"]);
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("card.html");
    let html = format!("--html={}", file.display());
    for flags in [&[][..], &["--public-only"], &["--full"]] {
        for format in ["json", "tsv", "table"] {
            let extra = [&["--verbose", "--format", format, &html], flags].concat();
            let run = march(&server, &extra);
            let out = run.get_output();
            let page = std::fs::read(&file).unwrap();
            for bytes in [&out.stdout, &out.stderr, &page] {
                let text = String::from_utf8_lossy(bytes);
                assert!(text.contains("octo"), "{text}");
                for name in ["vault", "attic"] {
                    assert!(!text.contains(name), "{flags:?} {format}: {text}");
                }
            }
        }
    }
}

/// An activity answer with `public` public and `private` private repositories, one
/// commit in each.
fn many_repos(prefix: &str, day: &str, public: usize, private: usize) -> Value {
    let list: Vec<Value> = (0..public + private)
        .map(|i| repo_entry(&format!("octo/{prefix}{i}"), i >= public, day, 1))
        .collect();
    let mut body = empty_activity();
    body["data"]["user"]["contributionsCollection"]["commitContributionsByRepository"] =
        json!(list);
    body
}

#[test]
fn a_month_with_more_than_100_repositories_is_split_and_counted_exactly() {
    let mut server = mockito::Server::new();
    let _rest = mock_octo_rest(&mut server);
    let _u = json_mock(&mut server, "/user", 200, json!({"login": "someone"}));
    let calendar = calendar_body(&[("2026-03-02", 70), ("2026-03-20", 50)], 120);
    let (from, to) = MARCH;
    let _c = window_mock(&mut server, "contributionCalendar", from, to, 200, calendar);
    let list = "commitContributionsByRepository";
    let whole = many_repos("a", "2026-03-02", 100, 0);
    let whole = window_mock(&mut server, list, from, to, 200, whole).expect(2);
    let first = many_repos("a", "2026-03-02", 60, 10);
    let _a = window_mock(&mut server, list, from, "2026-03-15", 200, first);
    let second = many_repos("b", "2026-03-20", 20, 30);
    let _b = window_mock(&mut server, list, "2026-03-16", to, 200, second);

    let r = march_json(&server, &[]);
    assert_eq!(counts(&r)[..3], [120, 80, 40]);
    assert_eq!(r["totals"]["projects"], 120);
    let r = march_json(&server, &["--public-only"]);
    assert_eq!(counts(&r)[..3], [80, 80, 0]);
    assert_eq!(r["totals"]["projects"], 80);
    assert!(!has_note(&r, "100 or more repositories"));
    whole.assert();
}

#[test]
fn a_week_with_more_than_100_repositories_is_labelled() {
    let mut server = mockito::Server::new();
    let _rest = mock_octo_rest(&mut server);
    // The scan finds octo/gone, which GitHub's full list left out.
    let _o = mock_own_token(&mut server, &["octo/gone"]);
    let (from, to) = ("2026-03-01", "2026-03-07");
    let calendar = calendar_body(&[("2026-03-02", 150)], 150);
    let _c = window_mock(&mut server, "contributionCalendar", from, to, 200, calendar);
    let week = many_repos("a", "2026-03-02", 100, 0);
    let list = "commitContributionsByRepository";
    let _a = window_mock(&mut server, list, from, to, 200, week);
    let run = |extra: &[&str]| -> Value {
        let out = devstats()
            .args(["--user", "octo", "--since", from, "--until", to])
            .args(["--format", "json", "--token", TOKEN])
            .args(["--api-url", &server.url()])
            .args(extra)
            .assert()
            .success();
        serde_json::from_slice(&out.get_output().stdout).unwrap()
    };
    let r = run(&[]);
    assert_eq!(
        counts(&r)[..3],
        [150, 120, 30],
        "octo/gone's 30 are among the calendar's 150 already"
    );
    assert!(has_note(&r, "A week had 100 or more repositories"));
    assert!(has_note(
        &r,
        "so the public/private split and the commit total may be off."
    ));
    let r = run(&["--public-only"]);
    assert_eq!(counts(&r)[..3], [100, 100, 0], "never more than is public");
    assert_eq!(privacy(&r), (false, true), "possible, not certain");
    assert!(has_note(&r, "weekday and month may include private"));
    assert!(has_note(&r, "A week had 100 or more repositories"));
    assert!(has_note(
        &r,
        "commits, reviews, projects and commits per day may be low"
    ));
}

#[test]
fn public_only_needs_user() {
    devstats()
        .args(["acme", "--public-only", "--api-url", "http://127.0.0.1:9"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains(
            "--public-only works only with --user",
        ));
}

/// Mocks for `--user octo` minus the GraphQL queries: profile, search counts, no repositories.
fn mock_octo_rest(server: &mut ServerGuard) -> Vec<mockito::Mock> {
    vec![
        json_mock(
            server,
            "/users/octo",
            200,
            json!({"login": "octo", "type": "User", "html_url": "https://github.com/octo"}),
        ),
        json_mock(
            server,
            "/search/issues",
            200,
            json!({"total_count": 0, "incomplete_results": false, "items": []}),
        ),
        json_mock(server, "/users/octo/repos", 200, json!([])),
    ]
}

/// A GraphQL mock for one exact `from..=to` window of the query that names `field`.
fn window_mock(
    server: &mut ServerGuard,
    field: &str,
    from: &str,
    to: &str,
    status: usize,
    body: Value,
) -> mockito::Mock {
    server
        .mock("POST", "/graphql")
        .match_body(Matcher::AllOf(vec![
            Matcher::Regex(field.into()),
            Matcher::PartialJson(json!({"variables": {
                "login": "octo",
                "from": format!("{from}T00:00:00Z"),
                "to": format!("{to}T23:59:59Z"),
            }})),
        ]))
        .with_status(status)
        .with_header("content-type", "application/json")
        .with_body(body.to_string())
        .create()
}

fn calendar_body(days: &[(&str, u64)], commits: u64) -> Value {
    let days: Vec<Value> = days
        .iter()
        .map(|(d, n)| json!({"date": d, "contributionCount": n}))
        .collect();
    json!({"data": {"user": {"contributionsCollection": {
        "contributionCalendar": {"totalContributions": 0, "weeks": [{"contributionDays": days}]},
        "totalCommitContributions": commits,
        "totalIssueContributions": 0,
        "totalPullRequestContributions": 0,
        "totalPullRequestReviewContributions": 0,
        "restrictedContributionsCount": 0
    }}}})
}

fn empty_activity() -> Value {
    json!({"data": {"user": {"contributionsCollection": {
        "commitContributionsByRepository": [],
        "pullRequestContributionsByRepository": [],
        "issueContributionsByRepository": [],
        "pullRequestReviewContributionsByRepository": []
    }}}})
}

fn something_went_wrong() -> Value {
    json!({"errors": [{"message": "Something went wrong while executing your query on 2026-12-04T10:46:53Z. Please include `D58F:244BCA` when reporting this issue."}]})
}

#[test]
fn a_query_github_times_out_on_is_split_into_halves() {
    let mut server = mockito::Server::new();
    let _rest = mock_octo_rest(&mut server);
    // Calendar: the 20-day window fails with GitHub's generic error; its halves work.
    let cal_whole = window_mock(
        &mut server,
        "contributionCalendar",
        "2026-01-01",
        "2026-01-20",
        200,
        something_went_wrong(),
    )
    .expect(1);
    let _cal_a = window_mock(
        &mut server,
        "contributionCalendar",
        "2026-01-01",
        "2026-01-10",
        200,
        calendar_body(
            &[("2025-12-31", 99), ("2026-01-02", 4), ("2026-01-10", 6)],
            7,
        ),
    );
    let _cal_b = window_mock(
        &mut server,
        "contributionCalendar",
        "2026-01-11",
        "2026-01-20",
        200,
        calendar_body(&[("2026-01-10", 6), ("2026-01-15", 5)], 3),
    );
    // Activity: the month fails with a 502 (retried once); its halves work.
    let act_whole = window_mock(
        &mut server,
        "commitContributionsByRepository",
        "2026-01-01",
        "2026-01-20",
        502,
        Value::Null,
    )
    .expect(2);
    let _act_a = window_mock(
        &mut server,
        "commitContributionsByRepository",
        "2026-01-01",
        "2026-01-10",
        200,
        empty_activity(),
    );
    let _act_b = window_mock(
        &mut server,
        "commitContributionsByRepository",
        "2026-01-11",
        "2026-01-20",
        200,
        empty_activity(),
    );

    let out = devstats()
        .args([
            "--user",
            "octo",
            "--since",
            "2026-01-01",
            "--until",
            "2026-01-20",
        ])
        .args([
            "--format",
            "json",
            "--token",
            TOKEN,
            "--api-url",
            &server.url(),
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let r: Value = serde_json::from_slice(&out).expect("stdout is JSON");
    cal_whole.assert();
    act_whole.assert();
    assert_eq!(
        r["totals"]["contributions"], 15,
        "each half keeps only its own days: Jan 10 counts once, Dec 31 not at all"
    );
    assert_eq!(r["totals"]["commits"], 10, "the halves' totals add up");
}

#[test]
fn graphql_errors_are_not_cached() {
    let cache = std::env::temp_dir().join(format!("devstats-test-nocache-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&cache);
    let mut server = mockito::Server::new();
    let _rest = mock_octo_rest(&mut server);
    let _act = window_mock(
        &mut server,
        "commitContributionsByRepository",
        "2026-01-01",
        "2026-01-05",
        200,
        empty_activity(),
    );
    let run = |server: &ServerGuard| {
        devstats()
            .env("DEVSTATS_CACHE_DIR", &cache)
            .args([
                "--user",
                "octo",
                "--since",
                "2026-01-01",
                "--until",
                "2026-01-05",
            ])
            .args([
                "--format",
                "json",
                "--token",
                TOKEN,
                "--api-url",
                &server.url(),
            ])
            .assert()
    };

    // Five days is below the split floor: GitHub's error is reported, with a way out.
    let failing = window_mock(
        &mut server,
        "contributionCalendar",
        "2026-01-01",
        "2026-01-05",
        200,
        something_went_wrong(),
    );
    run(&server)
        .code(1)
        .stderr(predicate::str::contains(
            "GitHub timed out counting octo's contributions",
        ))
        .stderr(predicate::str::contains("--since/--until"));
    failing.remove();

    // Same cache dir: the second run asks GitHub again instead of replaying the error.
    let _ok = window_mock(
        &mut server,
        "contributionCalendar",
        "2026-01-01",
        "2026-01-05",
        200,
        calendar_body(&[("2026-01-02", 4)], 4),
    );
    let out = run(&server).success().get_output().stdout.clone();
    let r: Value = serde_json::from_slice(&out).expect("stdout is JSON");
    assert_eq!(r["totals"]["contributions"], 4);
    let _ = std::fs::remove_dir_all(&cache);
}
