# Changelog

## Unreleased

### Features
- The `--user` summary card (terminal and `--html`) shows the user's GitHub stars, and the stars of each of the top 3 projects beside its contributions, whoever owns the project. Stars are totals on the day the card is made, not stars gained in the period, and the card names that day. On the `--html` card they sit under the profile address, so the six numbers below stay as they were. Each `top_projects[]` entry in the JSON has a new `stars` field. No extra API requests. (#24) @luongnv89

### Bug Fixes
- `--user --public-only` counts public repositories only. It used to count private commits, pull requests, issues, reviews and projects as public when the token could read the private repositories. GitHub's contribution calendar can't be filtered by visibility, so the contribution total, calendar, streaks and best days still count private work; the cards, the JSON notes and a TSV warning now say that they include it, or that they may when GitHub's data can't settle it. The JSON has `totals.public_only`, `totals.contributions_include_private` and `totals.contributions_may_include_private`. (#25) @luongnv89
- `totals.public_commits` and `totals.private_commits` follow each repository's visibility. Private commits that GitHub's calendar had already counted were reported as public, with `private_commits` at 0. The commit total doesn't change, except that a private repository missing from a month's full list of 100 is no longer counted twice. (#25) @luongnv89
- A month with 100 or more repositories is split into shorter queries, so projects and commits per day are no longer cut off at GitHub's list limit. (#25) @luongnv89
- `--verbose` lines and error messages no longer name the private repositories `--user` scans. (#25) @luongnv89

## v0.5.0 — 2026-12-17

### Features
- The `--user` summary card (terminal and `--html`) shows the longest streak of consecutive days with contributions, and its dates. It was only in `--full`, JSON and TSV before. On the `--html` card it takes the best day's tile, so the card keeps two rows of numbers; the best day is still in the calendar's key. @luongnv89
- Run devstats once without installing it: `curl -fsSL https://raw.githubusercontent.com/luongnv89/devstats-cli/main/scripts/run.sh | sh -s -- --user luongnv89 --year 2026` downloads the release binary for the current OS and CPU (macOS, Linux), checks it against the release's `SHA256SUMS`, runs it in the current directory and deletes it. `DEVSTATS_VERSION` pins a release. @luongnv89

### Bug Fixes
- `--user` no longer fails on very active accounts. GitHub gives up on a year of contributions for a user with hundreds of thousands of them, answering with a 502 or "Something went wrong while executing your query". devstats now splits a query GitHub times out on into halves, down to a week, and adds the results up. @luongnv89
- A GraphQL error is no longer cached. GitHub sends one with HTTP 200, so devstats cached it for an hour and every rerun printed the same error, request ID and all, without asking GitHub again. Entries cached by older versions are skipped too. GraphQL 5xx responses are retried once instead of three times, since splitting the query is the better retry. @luongnv89

### Performance
- Faster scans: the progress ticker wakes the moment collection ends instead of waiting for the next tick, and cached responses are handled without full copies (bodies moved on read, borrowed on write, canonical cached contributor weeks decoded directly instead of through a full JSON tree). Local replay medians: one-repository cold scan 11.7x faster, 48-repository warm scan 8.6x faster; API request counts unchanged. (#21) @luongnv89

**Full Changelog**: https://github.com/luongnv89/devstats-cli/compare/v0.4.0...v0.5.0

## v0.4.0 — 2026-12-04

### Features
- Add `--user LOGIN`: one GitHub user's stats, collected the way devstats.info does. It covers contributions and commits from the contribution calendar (GraphQL); PRs opened, merged and reviewed and issues opened and closed (Search API); stars, forks, repositories created and languages from the user's own repositories; the longest and current streak, busiest month, weekday and date; the top repositories by stars; devstats.info's insights (commit-rate tier, high merge rate, top language); and devstats.info's power level. It prints as a terminal card, JSON, or a one-line TSV record, and `--html` writes a self-contained share card. Needs a token. (#15) @luongnv89
- `--user` prints a summary card by default, sized for a screenshot. It opens with the GitHub profile address and the total contributions as the profile shows them, with the period they cover ("31,533 contributions · Jan 1 → Dec 3, 2026"). Next comes the contribution calendar as on the GitHub profile (weekdays, months, a green heatmap) with the best day marked. Then commits, pull requests, new repositories, projects contributed to (any owner), the most active weekday, the best day, and the top 3 open-source projects. A credit line for devstats ends it. It is 64 columns wide so a year of weeks fits, and borderless with the latest weeks on narrower screens. With `--html` it writes a 4:5 share card that scales to fit any screen, designed as the `devstats` command and its output, in the report's black, white and green, with the best day ringed on the calendar. `--full` shows every stat and writes the full card. Projects and commits per day come from GitHub's per-repository contribution lists, one query per month, and also appear in the JSON as `totals.projects`, `highlights.most_commits_day` and `top_projects`. (#15) @luongnv89
- `--user` counts commits in private repositories when the token is the user's own. GitHub's calendar reports private contributions only as a single number, so devstats lists the private repositories the token can read and counts the user's commits on each one's default branch, one request per repository. They are added to `totals.commits`, split out as `totals.public_commits` and `totals.private_commits`, and also count toward projects contributed to and new repositories. Top projects stay public. `--public-only` leaves private repositories out. (#15) @luongnv89
- Add `--year YEAR` to count activity in one calendar year, for both organization scans and `--user`. (#15) @luongnv89

### Documentation
- Use public organizations and repositories (`openai`, `anthropics`, `openai/codex`) in the `--help` examples, the `TARGET` help, the unknown-target hint and the changelog, matching the README (#16) @luongnv89

**Full Changelog**: https://github.com/luongnv89/devstats-cli/compare/v0.3.0...v0.4.0

## v0.3.0 — 2026-11-27

### Features
- Scan a single repository: pass `https://github.com/OWNER/REPO` (any page of it) or `OWNER/REPO` to rank who contributed to that project. `--period`, `--since` and `--until` apply as usual. The org listing is skipped, a named repository is scanned even when it is a fork or archived, and a repository whose owner is also scanned as a whole is counted once. (#11, #10) @luongnv89
- Add `--pr-weeks`: each contributor's pull requests per week (opened, merged, still open, closed), grouped by the week they were opened. The table gets a "pull requests per week" box, TSV prints one `login, week, prs, merged, open, closed` line per contributor and week, the JSON always carries `contributors[].pr_weeks`, and the HTML table gets a "PRs / week" sparkline column with the weekly numbers on hover. (#11, #10) @luongnv89
- Break pull requests down per contributor into merged, still open, and closed without merging: new `prs_open` and `prs_closed` fields in the JSON (contributors and totals), two new table columns, the HTML report, and two new TSV fields appended at the end. (#11, #10) @luongnv89

### Upgrade notes
- A URL with a repository path, such as `https://github.com/openai/codex`, used to scan the whole `openai` organization. It now scans only that repository; pass `https://github.com/openai` for the whole organization. (#11, #10) @luongnv89
- TSV lines have two more fields at the end (`prs_open`, `prs_closed`). (#11, #10) @luongnv89
- The positional argument in `--help` is now `TARGET` instead of `ORG`. (#11, #10) @luongnv89
- Building from source now needs Rust 1.88 or newer (was 1.82). Run `rustup update` before `cargo install` (#13, #12, #14) @luongnv89

### Documentation
- Add the devstats logo to the README header, with light and dark variants that follow the GitHub theme @luongnv89

### Dependencies
- Update `url` from 2.5.8 to 2.5.9 to fix RUSTSEC-2026-0592 (#13, #12) @luongnv89

### Other Changes
- Add pre-commit and pre-push hooks (`cargo fmt`, clippy, `cargo audit`, unit tests, the full test suite and a network-free end-to-end script), and a leaner CI that verifies the hooks on pull requests and runs the ubuntu/macOS × stable/beta matrix plus the MSRV build on merges to main (#13, #12) @luongnv89
- Fix the release workflow: replace the retired `macos-13` runner with `macos-15-intel`, add a `tag` input to upload binaries to an existing release, and add job timeouts (#13, #12) @luongnv89
- Add CODEOWNERS for the hook config, workflows, scripts, tests and `Cargo.toml` (#13, #12) @luongnv89
- Add the devstats logo set (SVG variants, PNG exports) and a brand showcase page under `assets/logo/` @luongnv89

**Full Changelog**: https://github.com/luongnv89/devstats-cli/compare/v0.2.0...v0.3.0

## v0.2.0 — 2026-11-18

### Features
- Scan an organization's private repositories when the token can read them. Private repos count toward the repo total, contributor totals and every output format (table, JSON, TSV, HTML). When private repos are not included (no token, none visible, failed full listing, or a user account), the scan finishes on public repos and the report says so in the table footer, `orgs[].private_access` in the JSON, the HTML org cards and stderr. The response cache is now kept separately per token (#1, #4) @luongnv89
- Add `-p/--period` with the presets `all` (alias `all-time`), `1y`, `6m`, `3m`, `1m`, `1w` and `1d`. With no `--period`, `--since` or `--until`, devstats now reports on the last 1 year; pass `--period all` for the previous all-time behavior. The selected period appears in the table footer, the HTML report header and the JSON `range` (#2, #5) @luongnv89
- Highlight the top value of each metric column in the table (bold cyan; ties all lead). Respects `--no-color`, `NO_COLOR` and plain output (#3, #6) @luongnv89

### Documentation
- Add example runs for the openai and anthropics organizations (#7, #8) @luongnv89
- Rewrite the README as a landing page with the full reference collapsed (#7, #9) @luongnv89

### Upgrade notes
- The default time window changed from all time to the last 1 year. Scripts that pass no date flags and expect all-time totals should add `--period all`.

**Full Changelog**: https://github.com/luongnv89/devstats-cli/compare/v0.1.1...v0.2.0
