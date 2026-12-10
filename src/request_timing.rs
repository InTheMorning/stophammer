//! Measures request times through the return of response headers
//!
//! Keys contain route patterns. The health check has no measurement.
//! Fixed buckets give percentile estimates. Each summary removes all held measurements.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::{
    Router, body::Body, extract::MatchedPath, http::Method, http::Request, http::StatusCode,
};

/// Maximum time of each bounded bucket in milliseconds
pub const BUCKET_LIMITS_MS: [u64; 12] = [1, 2, 5, 10, 20, 50, 100, 200, 500, 1000, 2000, 5000];

#[derive(Debug, Default)]
struct KeyTimes {
    count: u64,
    status_2xx: u64,
    status_3xx: u64,
    status_4xx: u64,
    status_5xx: u64,
    sum: Duration,
    max: Duration,
    buckets: [u64; 13],
}

impl KeyTimes {
    fn percentile_ms(&self, percent: u64) -> u128 {
        let rank = (u128::from(self.count) * u128::from(percent)).div_ceil(100);
        let mut cumulative = 0_u128;
        for (index, count) in self.buckets.iter().enumerate() {
            cumulative += u128::from(*count);
            if cumulative >= rank {
                let maximum = ceil_ms(self.max);
                return BUCKET_LIMITS_MS
                    .get(index)
                    .map_or(maximum, |limit| u128::from(*limit).min(maximum));
            }
        }
        ceil_ms(self.max)
    }

    fn summary(self, key: String) -> KeySummary {
        KeySummary {
            key,
            count: self.count,
            status_2xx: self.status_2xx,
            status_3xx: self.status_3xx,
            status_4xx: self.status_4xx,
            status_5xx: self.status_5xx,
            p50_ms: self.percentile_ms(50),
            p95_ms: self.percentile_ms(95),
            p99_ms: self.percentile_ms(99),
            max_ms: ceil_ms(self.max),
            mean_ms: self
                .sum
                .as_nanos()
                .div_ceil(u128::from(self.count) * 1_000_000),
        }
    }
}

fn ceil_ms(time: Duration) -> u128 {
    time.as_nanos().div_ceil(1_000_000)
}

/// Holds request measurements and the optional slow request limit
#[derive(Debug)]
pub struct RequestTimes {
    times: Mutex<HashMap<String, KeyTimes>>,
    slow_limit: Option<Duration>,
}

impl RequestTimes {
    /// Makes an empty store with the specified slow request limit
    #[must_use]
    pub fn new(slow_limit: Option<Duration>) -> Self {
        Self {
            times: Mutex::new(HashMap::new()),
            slow_limit,
        }
    }

    /// Records one request and logs it if its time exceeds the slow limit
    pub fn record(&self, key: &str, status: StatusCode, elapsed: Duration) {
        {
            let mut times = self
                .times
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let entry = times.entry(key.to_owned()).or_default();
            entry.count += 1;
            match status.as_u16() {
                200..=299 => entry.status_2xx += 1,
                300..=399 => entry.status_3xx += 1,
                400..=499 => entry.status_4xx += 1,
                500..=599 => entry.status_5xx += 1,
                _ => {}
            }
            entry.sum = entry.sum.saturating_add(elapsed);
            entry.max = entry.max.max(elapsed);
            let bucket = BUCKET_LIMITS_MS
                .iter()
                .position(|limit| elapsed <= Duration::from_millis(*limit))
                .unwrap_or(BUCKET_LIMITS_MS.len());
            entry.buckets[bucket] += 1;
        }
        if self.slow_limit.is_some_and(|limit| elapsed > limit) {
            tracing::warn!(target: "stophammer::request_times", key, status = status.as_u16(), elapsed_ms = ceil_ms(elapsed), "slow request");
        }
    }

    /// Gives summaries sorted by key and removes all held measurements
    #[must_use]
    pub fn take_summary(&self) -> Vec<KeySummary> {
        let times = std::mem::take(
            &mut *self
                .times
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        let mut summaries: Vec<_> = times
            .into_iter()
            .map(|(key, times)| times.summary(key))
            .collect();
        summaries.sort_unstable_by(|a, b| a.key.cmp(&b.key));
        summaries
    }
}

/// Gives counts and time estimates for one request key
#[derive(Debug)]
pub struct KeySummary {
    /// Method and route pattern, or `unmatched`
    pub key: String,
    /// Total request count
    pub count: u64,
    /// Count of successful responses
    pub status_2xx: u64,
    /// Count of redirect responses
    pub status_3xx: u64,
    /// Count of client error responses
    pub status_4xx: u64,
    /// Count of server error responses
    pub status_5xx: u64,
    /// Median time estimate in milliseconds
    pub p50_ms: u128,
    /// Time estimate at the 95th percentile in milliseconds
    pub p95_ms: u128,
    /// Time estimate at the 99th percentile in milliseconds
    pub p99_ms: u128,
    /// Maximum time in milliseconds, rounded toward positive infinity
    pub max_ms: u128,
    /// Mean time in milliseconds, rounded toward positive infinity
    pub mean_ms: u128,
}

impl KeySummary {
    /// Gives the text of a summary log line
    #[must_use]
    pub fn log_line(&self) -> String {
        format!(
            "request times key={:?} count={} s2xx={} s3xx={} s4xx={} s5xx={} p50_ms={} p95_ms={} p99_ms={} max_ms={} mean_ms={}",
            self.key,
            self.count,
            self.status_2xx,
            self.status_3xx,
            self.status_4xx,
            self.status_5xx,
            self.p50_ms,
            self.p95_ms,
            self.p99_ms,
            self.max_ms,
            self.mean_ms,
        )
    }
}

/// Gives the method name for a key, or `OTHER` for a nonstandard method
///
/// A client can send any method name. The fixed set keeps the number of keys
/// limited and keeps client text out of the log.
fn method_name(method: &Method) -> &'static str {
    match *method {
        Method::GET => "GET",
        Method::HEAD => "HEAD",
        Method::POST => "POST",
        Method::PUT => "PUT",
        Method::PATCH => "PATCH",
        Method::DELETE => "DELETE",
        Method::OPTIONS => "OPTIONS",
        _ => "OTHER",
    }
}

/// Gives a route key, or no key for the health check
#[must_use]
pub fn request_key(request: &Request<Body>) -> Option<String> {
    if request.uri().path() == "/health" {
        return None;
    }
    Some(request.extensions().get::<MatchedPath>().map_or_else(
        || "unmatched".to_owned(),
        |path| format!("{} {}", method_name(request.method()), path.as_str()),
    ))
}

/// Adds request timing as the outer router layer
pub fn apply_request_timing(router: Router, times: Arc<RequestTimes>) -> Router {
    router.layer(axum::middleware::from_fn(
        move |request: Request<Body>, next: axum::middleware::Next| {
            let times = Arc::clone(&times);
            async move {
                let key = request_key(&request);
                let start = Instant::now();
                let response = next.run(request).await;
                if let Some(key) = key {
                    times.record(&key, response.status(), start.elapsed());
                }
                response
            }
        },
    ))
}

/// Reads the summary interval and slow request limit from the environment
///
/// Defaults are 600 seconds and 500 milliseconds. Zero disables the corresponding function.
#[must_use]
pub fn timing_config() -> (Option<Duration>, Option<Duration>) {
    let interval = config_value(
        std::env::var("REQUEST_TIMING_INTERVAL_SECS")
            .ok()
            .as_deref(),
        600,
    );
    let slow = config_value(std::env::var("SLOW_REQUEST_MS").ok().as_deref(), 500);
    (
        interval.map(Duration::from_secs),
        slow.map(Duration::from_millis),
    )
}

fn config_value(value: Option<&str>, default: u64) -> Option<u64> {
    let value = value
        .and_then(|value| value.parse().ok())
        .unwrap_or(default);
    (value != 0).then_some(value)
}

/// Starts a Tokio task that logs summaries after each interval
///
/// # Panics
///
/// Panics if no Tokio runtime is active. The interval must be greater than zero.
pub fn spawn_summary_task(times: Arc<RequestTimes>, interval: Duration) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(interval);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        tick.tick().await;
        loop {
            tick.tick().await;
            for summary in times.take_summary() {
                tracing::info!(target: "stophammer::request_times", "{}", summary.log_line());
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bucket_counts_include_exact_limits_and_overflow() {
        let times = RequestTimes::new(None);
        for limit in BUCKET_LIMITS_MS {
            times.record("key", StatusCode::OK, Duration::from_millis(limit));
        }
        times.record("key", StatusCode::OK, Duration::from_micros(5_000_001));
        assert_eq!(times.times.lock().unwrap()["key"].buckets, [1; 13]);
    }

    #[test]
    fn config_values_use_defaults_and_allow_zero() {
        assert_eq!(config_value(None, 600), Some(600));
        assert_eq!(config_value(Some("invalid"), 500), Some(500));
        assert_eq!(config_value(Some("-1"), 500), Some(500));
        assert_eq!(config_value(Some("0"), 600), None);
        assert_eq!(config_value(Some("12"), 500), Some(12));
    }
}
