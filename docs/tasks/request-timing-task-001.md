# Request Timing Task 001: The Node Logs A Summary Of Request Times

Owner: no ADR. The change stays in one new module and in `src/main.rs`, and
it is easy to change. The request is the brief
`~/build/musicindex-research/research_notes/performance/request-timing-brief.md`
(research commit `208de0e`). The operator approved the work on 2026-12-10.

Repository: `stophammer`, branch `main`.

Read the brief before the first step. Stop and report when this file and the
brief disagree.

## Goal

The node measures the time of each API request. For each key (method and
route pattern), it keeps a summary in memory. At an interval it writes one
`tracing` line for each key, then sets the numbers to zero. A slow request
writes one line at the time of the request. No line contains an IP address,
a query string, a header value or a raw path. The node gets no new HTTP route.

## Design Choices

These are choices of the stophammer session. They are not operator decisions.

- Operator choice: no ADR. The brief and this file are the record.
- The key is `METHOD PATTERN`, for example `GET /v1/feeds/{guid}`. The
  pattern comes from `axum::extract::MatchedPath` in the request extensions.
  A request with no `MatchedPath` gets the key `unmatched`, with no method.
  `Router::layer` applies the layer to each route after the route match, so
  `MatchedPath` is in the request extensions. The fallback gets no
  `MatchedPath`.
- The key keeps the methods GET, HEAD, POST, PUT, PATCH, DELETE and OPTIONS.
  Each other method gives `OTHER`. A client can send any method name, so the
  raw name lets the number of keys grow. The last review added this rule and
  the test `unknown_methods_make_one_key`.
- A request with the URI path `/health` is not measured.
- The time is from the start of the middleware to the return of
  `next.run(request)`. That is the end of the response headers. The body
  stream is not in the time.
- The timing layer is outside the rate limit layer, so a 429 of the rate
  limit is measured under its route.
- Bucket upper limits in ms: 1, 2, 5, 10, 20, 50, 100, 200, 500, 1000, 2000,
  5000, and one last bucket for more than 5000 ms. A time goes into the first
  bucket whose limit is equal to or more than the time.
- A percentile `q` uses the rank `ceil(q * count)`. The result is the upper
  limit of the bucket that holds that rank. The result is never more than
  the maximum: use `min(limit, max)`. For the last bucket, use the maximum.
- Environment variables:
  - `REQUEST_TIMING_INTERVAL_SECS`: the interval of the summary. The default
    is 600. The value 0 stops the summary task, and the node then keeps no
    numbers.
  - `SLOW_REQUEST_MS`: the limit for the slow line. The default is 500. The
    value 0 stops the slow line.
  - A value that does not parse gives the default.

## Base components

| Component | Status | Location | Reason |
| --- | --- | --- | --- |
| Request middleware | extend | `src/main.rs` | `apply_rate_limit` adds the router layer. The timing layer goes at the same place. |
| Rate limit layer | extend | `src/main.rs` | The layer closure moves into `src/api.rs` as a public function, so that a test can use the real layer for M5. |
| Log output | reuse | `Cargo.toml` | The node logs with `tracing` and `tracing-subscriber`. |
| Time buckets and summary | new | `src/request_timing.rs` | Searched `src/` and `~/build/musicindex-lib` for "histogram", "percentile" and "p95" on 2026-12-10, with no result. A fixed-bucket counter is sufficient. |

## Steps

1. Make `src/request_timing.rs` and declare it in `src/lib.rs` as
   `pub mod request_timing`. It contains:
   - `pub const BUCKET_LIMITS_MS: [u64; 12]` with the limits above.
   - A per-key struct with `count`, `status_2xx`, `status_3xx`,
     `status_4xx`, `status_5xx`, `sum` (as `Duration` or microseconds),
     `max` and `buckets: [u64; 13]`. A status below 200 counts in no class.
   - `pub struct RequestTimes` with a `std::sync::Mutex<HashMap<String, ...>>`
     and the slow limit. Functions:
     - `pub fn new(slow_limit: Option<Duration>) -> Self`.
     - `pub fn record(&self, key: &str, status: StatusCode, elapsed: Duration)`.
       It adds the measurement. If `elapsed` is more than the slow limit, it
       writes one `tracing::warn!` line with the key, the status and the
       time in ms.
     - `pub fn take_summary(&self) -> Vec<KeySummary>`. It gives the summary
       of each key with a count above zero, sorted by key, and then removes
       all keys. The map is empty after the call.
   - `pub struct KeySummary` with public fields: `key`, `count`, the four
     status counts, `p50_ms`, `p95_ms`, `p99_ms`, `max_ms` and `mean_ms`.
     Give it a function `pub fn log_line(&self) -> String` that gives the
     text of the log line, for example:
     `request times key="GET /v1/feeds/{guid}" count=12 s2xx=11 s3xx=0 s4xx=1 s5xx=0 p50_ms=5 p95_ms=20 p99_ms=50 max_ms=37 mean_ms=8`.
     Use whole ms for the percentiles and round `max_ms` and `mean_ms` up to
     whole ms.
   - `pub fn request_key(request: &Request<Body>) -> Option<String>`. It gives
     `None` for the path `/health`, `unmatched` when the request has no
     `MatchedPath`, else `METHOD PATTERN`.
   - `pub fn apply_request_timing(router: Router, times: Arc<RequestTimes>) -> Router`.
     It adds an `axum::middleware::from_fn` layer that calls `request_key`,
     measures with `std::time::Instant`, and calls `record`. It reads the
     key before `next.run`.
   - `pub fn timing_config() -> (Option<Duration>, Option<Duration>)` that
     reads the two environment variables: the interval and the slow limit.
     `None` means off.
   - `pub fn spawn_summary_task(times: Arc<RequestTimes>, interval: Duration)`.
     It starts a Tokio task. At each tick after the first, it calls
     `take_summary` and writes each `log_line` with `tracing::info!` with
     the target `stophammer::request_times`.
   - Add no field with an IP address, a query string, a header value or
     `request.uri()` text to any line.
2. `src/api.rs`: add
   `pub fn apply_rate_limit_layer(router: Router, limiter: Arc<IpRateLimiter>, trust_proxy: bool) -> Router`
   with the layer closure that is now in `apply_rate_limit` in
   `src/main.rs` (the `/health` skip, the key and the 429 answer). Do not
   change its behavior.
3. `src/main.rs`: `apply_rate_limit` keeps the configuration and the sweeper
   task, and calls `api::apply_rate_limit_layer`. In
   `serve_with_optional_tls`, after `apply_rate_limit`, read
   `request_timing::timing_config()`. When the interval is `Some`, make the
   `RequestTimes`, start the summary task and apply
   `apply_request_timing` as the outer layer. When the interval is `None`,
   add no timing layer. Update the doc comment of `apply_rate_limit`.
4. Documentation: add the two variables with their defaults to the table in
   `docs/operations.md` next to `RATE_LIMIT_RPS`, to `man/stophammer.1` next
   to `RATE_LIMIT_BURST`, and as comment lines to `stophammer.env.example`
   and the four files `packaging/env/*.env.example` next to
   `RATE_LIMIT_BURST`. Write the text in Simplified Technical English
   (`/home/citizen/.agents/skills/asd-ste100/SKILL.md`). Say in
   `docs/operations.md` that the lines contain no IP address, no query string
   and no raw path.
5. `tests/request_timing_tests.rs`: add the tests below. Use
   `stophammer::api::build_router` with a test state as the other API tests
   do (see a test that calls `build_router` and `tower::ServiceExt::oneshot`).

## Acceptance Criteria

Mechanical. Each criterion has a test in `tests/request_timing_tests.rs`,
except M7.

- M1 `feed_route_is_counted_under_its_pattern`: a `GET` to
  `/v1/feeds/{a real guid}` through `apply_request_timing` gives one summary
  with the key `GET /v1/feeds/{guid}`. No key contains the GUID.
- M2 `unknown_paths_make_one_key`: 1,000 requests to 1,000 different unknown
  paths give exactly one summary, with the key `unmatched` and the count
  1000.
- M3 `log_line_has_no_query_ip_or_raw_path`: a `GET /v1/search?q=secretword`
  with the header `x-forwarded-for: 203.0.113.7` gives a `log_line` that
  does not contain `secretword`, `203.0.113.7`, `?` or `/v1/search?`. Its key
  is the route pattern of the search route.
- M4 `buckets_and_percentiles_agree_with_known_times`: `record` with a known
  set of 100 times (for example 50 of 3 ms, 45 of 15 ms, 4 of 300 ms and 1 of
  7000 ms) gives `p50_ms = 5`, `p95_ms = 20`, `p99_ms = 500`, `max_ms = 7000`
  and `count = 100`. Add a unit test in `src/request_timing.rs` for the
  bucket counts.
- M5 `rate_limit_429_is_counted_as_4xx`: a router with
  `api::apply_rate_limit_layer` (limiter from `build_rate_limiter(1, 1)`)
  and then `apply_request_timing` gets two requests to the same route. The
  summary of that route has `count = 2`, `status_2xx = 1` and
  `status_4xx = 1`.
- M6 `summary_sets_numbers_to_zero`: after `take_summary`, a second
  `take_summary` gives an empty list.
- M7: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and
  `cargo test` pass.

Also test that `/health` gives no key, and that `timing_config` gives the
defaults when the variables are not set (do not set environment variables
in a test that runs in parallel with other tests).

Visual: none.

## Rules For The Delegate

- Do not commit. Do not run any git write command. The main session reads
  the diff, runs the checks and commits.
- Change only the files in this task.
- Write comments and documentation in Simplified Technical English, from
  `/home/citizen/.agents/skills/asd-ste100/SKILL.md`.
- Stop and report if a step needs an architecture decision.
