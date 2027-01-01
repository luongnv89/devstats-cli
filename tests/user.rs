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

/// March 2026: commits to octo/rocket and to friends/lib (11 on Mar 3 across both),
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
            {"repository": repo("octo/rocket", 500), "contributions": days(&[("2026-03-02", 4), ("2026-03-03", 6)])},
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
        [("octo/rocket", 10), ("friends/lib", 6), ("upstream/big", 3)]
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
        "★ 181.0K   3",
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
