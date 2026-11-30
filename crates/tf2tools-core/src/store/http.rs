//! The one HTTP path every store request takes: the TF2Tools User-Agent, request
//! spacing, 429 backoff, timeouts, a redirect policy and size-capped bodies.

use std::cell::Cell;
use std::pin::pin;
use std::sync::{Arc, OnceLock};
use std::task::Poll;
use std::time::Duration;

use crate::error::{
    ApplyModulesError, BrowseError, CheckFavoriteError, DownloadError, FilesError,
    GbAddonFetchError, ImageError, InstallMastercomfigError, LogsSyncError, MapDownloadError,
    ModuleCatalogError, PreviewError, ResolveError, SyncError,
};

/// Identifies the app to GameBanana and GitHub; never carries user data.
pub(crate) const USER_AGENT: &str = concat!(
    "TF2Tools/",
    env!("CARGO_PKG_VERSION"),
    " (+https://github.com/PhongGuy/TF2Tools)"
);

/// How many times a 429 is retried before the request fails as rate limited.
const RATE_LIMIT_RETRIES: u32 = 3;

/// The response as a Body when its status is a success, otherwise Status.
fn accept(url: &str, response: reqwest::Response) -> Result<Body, NetFailure> {
    let status = response.status();
    if !status.is_success() {
        return Err(NetFailure::Status {
            url: url.to_owned(),
            status: status.as_u16(),
        });
    }
    Ok(Body {
        url: url.to_owned(),
        response,
    })
}

/// The longest a favorite's availability probe may take from send to headers.
pub(crate) const PROBE_TIMEOUT: Duration = Duration::from_secs(15);

/// The longest Retry-After honoured, so a server cannot park a request for hours.
const RETRY_AFTER_CAP: Duration = Duration::from_secs(60);

/// The most one request spends waiting out 429s, across all its retries.
const RATE_LIMIT_BUDGET: Duration = Duration::from_secs(60);

/// The wait after a 429: the longer of `backoff` and Retry-After in whole seconds (capped at
/// `RETRY_AFTER_CAP`), or `backoff` alone when the header is missing or in its date form.
fn rate_limit_wait(retry_after: Option<&str>, backoff: Duration) -> Duration {
    retry_after
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map_or(backoff, |secs| {
            Duration::from_secs(secs).min(RETRY_AFTER_CAP).max(backoff)
        })
}

/// The wait before the next retry, cut to what `waited` left of `RATE_LIMIT_BUDGET`;
/// None once the budget is spent.
fn next_wait(retry_after: Option<&str>, backoff: Duration, waited: Duration) -> Option<Duration> {
    let left = RATE_LIMIT_BUDGET.saturating_sub(waited);
    (!left.is_zero()).then(|| rate_limit_wait(retry_after, backoff).min(left))
}

tokio::task_local! {
    /// The 429s seen by the sync this task is running; unset outside `StoreClient::sync`.
    pub(crate) static RATE_LIMITS: Cell<u32>;
}

/// The largest API response accepted; index pages and release lists are far smaller.
pub(crate) const API_BODY_LIMIT: u64 = 16 * 1024 * 1024;

/// A failed request, mapped into each operation's error enum by `From`.
#[derive(Debug)]
pub(crate) enum NetFailure {
    RateLimited {
        url: String,
    },
    Status {
        url: String,
        status: u16,
    },
    Network {
        url: String,
        message: String,
    },
    TooLarge {
        url: String,
        limit: u64,
    },
    /// A redirect to `url`, the refused hop, left the client's allowlist.
    Untrusted {
        url: String,
    },
}

/// Each target names how a refused redirect maps, since only previews have their own variant.
macro_rules! from_net_failure {
    ($($target:ident: $url:ident => $untrusted:expr),* $(,)?) => {$(
        impl From<NetFailure> for $target {
            fn from(failure: NetFailure) -> Self {
                match failure {
                    NetFailure::RateLimited { url } => Self::RateLimited { url },
                    NetFailure::Status { url, status } => Self::Http { url, status },
                    NetFailure::Network { url, message } => Self::Network { url, message },
                    NetFailure::TooLarge { url, limit } => Self::TooLarge { url, limit },
                    NetFailure::Untrusted { url: $url } => $untrusted,
                }
            }
        }
    )*};
}

const OFF_ALLOWLIST: &str = "redirected outside the allowlist";

from_net_failure!(
    SyncError: url => Self::Network { url, message: OFF_ALLOWLIST.to_owned() },
    FilesError: url => Self::Network { url, message: OFF_ALLOWLIST.to_owned() },
    BrowseError: url => Self::Network { url, message: OFF_ALLOWLIST.to_owned() },
    DownloadError: url => Self::Network { url, message: OFF_ALLOWLIST.to_owned() },
    GbAddonFetchError: url => Self::Network { url, message: OFF_ALLOWLIST.to_owned() },
    MapDownloadError: url => Self::Network { url, message: OFF_ALLOWLIST.to_owned() },
    InstallMastercomfigError: url => Self::Network { url, message: OFF_ALLOWLIST.to_owned() },
    ModuleCatalogError: url => Self::Network { url, message: OFF_ALLOWLIST.to_owned() },
    ApplyModulesError: url => Self::Network { url, message: OFF_ALLOWLIST.to_owned() },
    ResolveError: url => Self::Network { url, message: OFF_ALLOWLIST.to_owned() },
    LogsSyncError: url => Self::Network { url, message: OFF_ALLOWLIST.to_owned() },
    PreviewError: url => Self::UntrustedUrl { url },
    ImageError: url => Self::UntrustedUrl { url },
);

/// A probe refuses an address that is neither https nor loopback, so that refusal is
/// named for what it is; an oversized body is a malformed answer.
impl From<NetFailure> for CheckFavoriteError {
    fn from(failure: NetFailure) -> Self {
        match failure {
            NetFailure::RateLimited { url } => Self::RateLimited { url },
            NetFailure::Status { url, status } => Self::Http { url, status },
            NetFailure::Network { url, message } => Self::Network { url, message },
            NetFailure::TooLarge { url, limit } => Self::Malformed {
                url,
                message: format!("more than {limit} bytes"),
            },
            NetFailure::Untrusted { url } => Self::Network {
                url,
                message: NOT_HTTPS.to_owned(),
            },
        }
    }
}

/// What a refused probe address reports.
const NOT_HTTPS: &str = "not an https or loopback address";

/// How long a connection may take to open and how long one read may stall.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Timeouts {
    pub(crate) connect: Duration,
    pub(crate) read: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(10),
            read: Duration::from_secs(30),
        }
    }
}

/// Which redirects a client follows: any (reqwest's default, 10 hops), or at most 5 hops
/// that each land under one of the prefixes.
#[derive(Debug, Clone)]
pub(crate) enum Redirects {
    Any,
    Only(Arc<[String]>),
}

/// The most hops an allowlisted client follows.
const ALLOWLIST_HOPS: usize = 5;

/// The refused hop, carried through reqwest's redirect error so `failure` can name it.
#[derive(Debug)]
struct RefusedRedirect(String);

impl std::fmt::Display for RefusedRedirect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "redirect to {} is outside the allowlist", self.0)
    }
}

impl std::error::Error for RefusedRedirect {}

/// The most hops a client with no allowlist follows, as reqwest's default policy does.
const ANY_HOPS: usize = 10;

/// What a loopback-only client says about any request or hop that would leave the machine.
const OFFLINE: &str = "offline: only loopback hosts are allowed";

/// A hop off loopback refused by a loopback-only client, kept apart from `RefusedRedirect`
/// so every operation reports it as offline rather than as untrusted.
#[derive(Debug)]
struct OfflineRedirect(String);

impl std::fmt::Display for OfflineRedirect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "redirect to {} leaves loopback", self.0)
    }
}

impl std::error::Error for OfflineRedirect {}

/// True when `url` names a loopback host (127.0.0.0/8, ::1 or "localhost"); an unparsable
/// URL is not loopback.
fn is_loopback(url: &str) -> bool {
    // The parser has already normalised the host, so an IPv6 address only needs its brackets off.
    let Ok(url) = reqwest::Url::parse(url) else {
        return false;
    };
    url.host_str().is_some_and(|host| {
        host == "localhost"
            || host
                .trim_start_matches('[')
                .trim_end_matches(']')
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    })
}

/// Every hop is checked: a loopback-only client refuses one off loopback first, then an
/// allowlisted client refuses one outside its prefixes.
fn policy(redirects: &Redirects, loopback_only: bool) -> reqwest::redirect::Policy {
    let (hops, prefixes) = match redirects {
        Redirects::Any if !loopback_only => return reqwest::redirect::Policy::default(),
        Redirects::Any => (ANY_HOPS, None),
        Redirects::Only(prefixes) => (ALLOWLIST_HOPS, Some(Arc::clone(prefixes))),
    };
    reqwest::redirect::Policy::custom(move |attempt| {
        // `previous` includes the first URL, so its length is the hop about to be taken.
        if attempt.previous().len() > hops {
            return attempt.error("too many redirects");
        }
        let next = attempt.url().as_str().to_owned();
        if loopback_only && !is_loopback(&next) {
            return attempt.error(OfflineRedirect(next));
        }
        match &prefixes {
            Some(prefixes) if !prefixes.iter().any(|p| under_prefix(&next, p)) => {
                attempt.error(RefusedRedirect(next))
            }
            _ => attempt.follow(),
        }
    })
}

/// A client with `timeouts` that follows redirects under `redirect`.
// Building fails only when the TLS backend cannot start, which Client::new treats as fatal too.
#[allow(clippy::expect_used)]
fn build_client(timeouts: Timeouts, redirect: reqwest::redirect::Policy) -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(timeouts.connect)
        .read_timeout(timeouts.read)
        .redirect(redirect)
        .build()
        .expect("the HTTP client's TLS backend starts")
}

/// A probe holds every hop to https or loopback, and a loopback-only probe to loopback.
fn probe_policy(loopback_only: bool) -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() > ANY_HOPS {
            return attempt.error("too many redirects");
        }
        let next = attempt.url().as_str().to_owned();
        if loopback_only && !is_loopback(&next) {
            return attempt.error(OfflineRedirect(next));
        }
        if attempt.url().scheme() != "https" && !is_loopback(&next) {
            return attempt.error(RefusedRedirect(next));
        }
        attempt.follow()
    })
}

/// True when `url` starts with `prefix` at a path boundary, so a slash-less prefix such as
/// `https://files.gamebanana.com` does not admit `https://files.gamebanana.com.evil.example/`.
pub(crate) fn under_prefix(url: &str, prefix: &str) -> bool {
    url.strip_prefix(prefix)
        .is_some_and(|rest| prefix.ends_with('/') || rest.starts_with('/'))
}

/// A shared connection pool with the store's pacing rules. Clones share the pool.
#[derive(Debug, Clone)]
pub(crate) struct Http {
    client: reqwest::Client,
    /// The same settings as `client` with `probe_policy`, so availability checks stay on https.
    /// Built on the first probe, since most clients never probe.
    probe_client: Arc<OnceLock<reqwest::Client>>,
    timeouts: Timeouts,
    spacing: Duration,
    backoff: Duration,
    user_agent: Arc<str>,
    /// Refuses every request and hop whose host is not loopback, before it is sent.
    loopback_only: bool,
}

/// A response whose status was a success, read chunk by chunk.
pub(crate) struct Body {
    url: String,
    response: reqwest::Response,
}

impl Http {
    /// A client that waits `spacing` before each API request, backs off from `backoff`
    /// and identifies itself as `user_agent`, with default timeouts and any redirect.
    #[cfg(test)]
    pub(crate) fn new(spacing: Duration, backoff: Duration, user_agent: &str) -> Self {
        Self::with(
            spacing,
            backoff,
            user_agent,
            Timeouts::default(),
            &Redirects::Any,
            false,
        )
    }

    /// Like `new`, with `timeouts`, the `redirects` policy and, when `loopback_only`, no
    /// request or hop off loopback. No total timeout is set, so a long download that keeps
    /// arriving is never cut.
    pub(crate) fn with(
        spacing: Duration,
        backoff: Duration,
        user_agent: &str,
        timeouts: Timeouts,
        redirects: &Redirects,
        loopback_only: bool,
    ) -> Self {
        Self {
            client: build_client(timeouts, policy(redirects, loopback_only)),
            probe_client: Arc::default(),
            timeouts,
            spacing,
            backoff,
            user_agent: user_agent.into(),
            loopback_only,
        }
    }

    /// Waits `spacing`, then opens `url` as `open_retrying_until` does.
    async fn open_api_until(
        &self,
        url: &str,
        stop: impl Future<Output = ()>,
    ) -> Result<Body, NetFailure> {
        tokio::time::sleep(self.spacing).await;
        self.open_retrying_until(url, stop).await
    }

    /// `open_retrying_until` with no way to stop its 429 waits, calling `on_rate_limit` on
    /// every 429 so a pacer can widen its gaps.
    pub(crate) async fn open_retrying(
        &self,
        url: &str,
        on_rate_limit: impl Fn(),
    ) -> Result<Body, NetFailure> {
        self.open_retrying_reporting(url, std::future::pending(), on_rate_limit)
            .await
    }

    /// Sends with the User-Agent and no spacing, retries a 429 after backoff, 2x and 4x
    /// backoff (or a longer Retry-After), waiting a minute at most in all, then fails
    /// RateLimited; any other non-success status is Status. Every 429 is logged and counted
    /// in RATE_LIMITS when a scope is set on this task. A 429 wait that `stop` outlasts ends
    /// at once as RateLimited.
    pub(crate) async fn open_retrying_until(
        &self,
        url: &str,
        stop: impl Future<Output = ()>,
    ) -> Result<Body, NetFailure> {
        self.open_retrying_reporting(url, stop, || {}).await
    }

    /// `open_retrying_until` that also calls `on_rate_limit` on every 429.
    async fn open_retrying_reporting(
        &self,
        url: &str,
        stop: impl Future<Output = ()>,
        on_rate_limit: impl Fn(),
    ) -> Result<Body, NetFailure> {
        let mut stop = pin!(stop);
        let mut retries = 0;
        let mut waited = Duration::ZERO;
        loop {
            let response = self.send(url).await?;
            if response.status() != reqwest::StatusCode::TOO_MANY_REQUESTS {
                return accept(url, response);
            }
            let _ = RATE_LIMITS.try_with(|count| count.set(count.get() + 1));
            on_rate_limit();
            let host = reqwest::Url::parse(url)
                .ok()
                .and_then(|u| u.host_str().map(str::to_owned))
                .unwrap_or_default();
            let retry_after = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok());
            let wait = next_wait(retry_after, self.backoff * 2u32.pow(retries), waited);
            let Some(wait) = wait.filter(|_| retries < RATE_LIMIT_RETRIES) else {
                tracing::warn!(host, "rate limited (429); giving up");
                return Err(NetFailure::RateLimited {
                    url: url.to_owned(),
                });
            };
            waited += wait;
            tracing::warn!(host, ?wait, "rate limited (429); retrying after a wait");
            if !waited_out(tokio::time::sleep(wait), stop.as_mut()).await {
                tracing::warn!(host, "rate limit wait stopped");
                return Err(NetFailure::RateLimited {
                    url: url.to_owned(),
                });
            }
            retries += 1;
        }
    }

    /// A plain GET with the User-Agent: no spacing and no retry; non-success is Status.
    pub(crate) async fn open(&self, url: &str) -> Result<Body, NetFailure> {
        let response = self.send(url).await?;
        accept(url, response)
    }

    /// The whole body of an API response, capped at `limit` bytes.
    pub(crate) async fn get_api(&self, url: &str, limit: u64) -> Result<Vec<u8>, NetFailure> {
        self.get_api_until(url, limit, std::future::pending()).await
    }

    /// `get_api` whose 429 waits end as RateLimited once `stop` resolves.
    pub(crate) async fn get_api_until(
        &self,
        url: &str,
        limit: u64,
        stop: impl Future<Output = ()>,
    ) -> Result<Vec<u8>, NetFailure> {
        self.open_api_until(url, stop)
            .await?
            .read_to_end(limit)
            .await
    }

    /// A ranged GET (`Range: bytes=0-0`) with the User-Agent that returns the status and reads
    /// no body; follows redirects, never retries a 429. Refuses (Untrusted) a URL or redirect hop
    /// that is not https or loopback before sending.
    pub(crate) async fn probe(&self, url: &str) -> Result<u16, NetFailure> {
        self.probe_within(url, PROBE_TIMEOUT).await
    }

    /// [`Self::probe`] that gives up as a timeout once `limit` has passed.
    pub(crate) async fn probe_within(&self, url: &str, limit: Duration) -> Result<u16, NetFailure> {
        let https = reqwest::Url::parse(url).is_ok_and(|u| u.scheme() == "https");
        if !https && !is_loopback(url) {
            return Err(NetFailure::Untrusted {
                url: url.to_owned(),
            });
        }
        if self.loopback_only && !is_loopback(url) {
            return Err(offline(url));
        }
        // Only the status matters, so the response is dropped unread and its body never arrives.
        let client = self
            .probe_client
            .get_or_init(|| build_client(self.timeouts, probe_policy(self.loopback_only)));
        let response = client
            .get(url)
            .header(reqwest::header::USER_AGENT, &*self.user_agent)
            .header(reqwest::header::RANGE, "bytes=0-0")
            .timeout(limit)
            .send()
            .await
            .map_err(|e| failure(url, &e))?;
        Ok(response.status().as_u16())
    }

    async fn send(&self, url: &str) -> Result<reqwest::Response, NetFailure> {
        if self.loopback_only && !is_loopback(url) {
            return Err(offline(url));
        }
        self.client
            .get(url)
            .header(reqwest::header::USER_AGENT, &*self.user_agent)
            .send()
            .await
            .map_err(|e| failure(url, &e))
    }
}

impl Body {
    /// The size the server announced in Content-Length, if it did.
    pub(crate) fn total(&self) -> Option<u64> {
        self.response.content_length()
    }

    /// The next chunk of the body, or None once it has all arrived.
    pub(crate) async fn chunk(&mut self) -> Result<Option<Vec<u8>>, NetFailure> {
        let chunk = self
            .response
            .chunk()
            .await
            .map_err(|e| network(&self.url, &e))?;
        Ok(chunk.map(|bytes| bytes.to_vec()))
    }

    /// The whole body; TooLarge as soon as more than `limit` bytes have arrived.
    pub(crate) async fn read_to_end(mut self, limit: u64) -> Result<Vec<u8>, NetFailure> {
        let mut out = Vec::new();
        while let Some(chunk) = self.chunk().await? {
            out.extend_from_slice(&chunk);
            if out.len() as u64 > limit {
                return Err(NetFailure::TooLarge {
                    url: self.url,
                    limit,
                });
            }
        }
        Ok(out)
    }
}

/// Whether `wait` finished before `stop` resolved.
async fn waited_out(wait: impl Future<Output = ()>, stop: impl Future<Output = ()>) -> bool {
    let mut wait = pin!(wait);
    let mut stop = pin!(stop);
    std::future::poll_fn(|cx| {
        if stop.as_mut().poll(cx).is_ready() {
            return Poll::Ready(false);
        }
        wait.as_mut().poll(cx).map(|()| true)
    })
    .await
}

/// A failed send: a refused redirect names its target, a hop off loopback reads as offline,
/// anything else is a network failure.
fn failure(url: &str, error: &reqwest::Error) -> NetFailure {
    let mut cause = std::error::Error::source(error);
    while let Some(e) = cause {
        if let Some(hop) = e.downcast_ref::<OfflineRedirect>() {
            return offline(&hop.0);
        }
        if let Some(refused) = e.downcast_ref::<RefusedRedirect>() {
            return NetFailure::Untrusted {
                url: refused.0.clone(),
            };
        }
        cause = e.source();
    }
    network(url, error)
}

fn offline(url: &str) -> NetFailure {
    NetFailure::Network {
        url: url.to_owned(),
        message: OFFLINE.to_owned(),
    }
}

// The message leads with the failure's kind, since reqwest's own text names only the URL.
fn network(url: &str, error: &reqwest::Error) -> NetFailure {
    let kind = if error.is_timeout() {
        "timeout"
    } else if error.is_connect() {
        "connect"
    } else {
        "other"
    };
    NetFailure::Network {
        url: url.to_owned(),
        message: format!("{kind}: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn fast() -> Http {
        Http::new(Duration::ZERO, Duration::from_millis(1), USER_AGENT)
    }

    async fn serve(status: u16, body: &str) -> (MockServer, String) {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/x"))
            .respond_with(ResponseTemplate::new(status).set_body_string(body))
            .mount(&server)
            .await;
        let url = format!("{}/x", server.uri());
        (server, url)
    }

    async fn requests(server: &MockServer) -> usize {
        server.received_requests().await.unwrap().len()
    }

    #[tokio::test]
    async fn api_requests_carry_the_tf2tools_user_agent() {
        let server = MockServer::start().await;
        Mock::given(path("/x"))
            .and(header("user-agent", USER_AGENT))
            .respond_with(ResponseTemplate::new(200).set_body_string("ok"))
            .expect(1)
            .mount(&server)
            .await;
        let body = fast()
            .get_api(&format!("{}/x", server.uri()), 1024)
            .await
            .unwrap();
        assert_eq!(body, b"ok");
        assert!(
            USER_AGENT.starts_with(concat!("TF2Tools/", env!("CARGO_PKG_VERSION"))),
            "{USER_AGENT}"
        );
        assert!(USER_AGENT.ends_with(" (+https://github.com/PhongGuy/TF2Tools)"));
    }

    #[tokio::test]
    async fn a_rate_limit_backs_off_then_succeeds() {
        let server = MockServer::start().await;
        Mock::given(path("/x"))
            .respond_with(ResponseTemplate::new(429))
            .up_to_n_times(2)
            .mount(&server)
            .await;
        Mock::given(path("/x"))
            .respond_with(ResponseTemplate::new(200).set_body_string("ok"))
            .mount(&server)
            .await;
        let body = fast()
            .get_api(&format!("{}/x", server.uri()), 1024)
            .await
            .unwrap();
        assert_eq!(body, b"ok");
        assert_eq!(requests(&server).await, 3);
    }

    #[tokio::test]
    async fn three_retries_then_rate_limited() {
        let (server, url) = serve(429, "").await;
        let err = fast().get_api(&url, 1024).await.unwrap_err();
        assert!(
            matches!(&err, NetFailure::RateLimited { url: u } if *u == url),
            "{err:?}"
        );
        assert_eq!(requests(&server).await, 4);
    }

    #[tokio::test]
    async fn backoff_doubles_from_its_base() {
        let (_server, url) = serve(429, "").await;
        let start = Instant::now();
        let http = Http::new(Duration::ZERO, Duration::from_millis(40), USER_AGENT);
        assert!(http.get_api(&url, 1024).await.is_err());
        assert!(start.elapsed() >= Duration::from_millis(40 + 80 + 160));
    }

    #[tokio::test]
    async fn api_requests_wait_the_spacing_first() {
        let (_server, url) = serve(200, "ok").await;
        let http = Http::new(
            Duration::from_millis(100),
            Duration::from_millis(1),
            USER_AGENT,
        );
        let start = Instant::now();
        http.get_api(&url, 1024).await.unwrap();
        http.get_api(&url, 1024).await.unwrap();
        assert!(start.elapsed() >= Duration::from_millis(200));
    }

    #[tokio::test]
    async fn an_error_status_is_reported_with_its_url() {
        let (_server, url) = serve(404, "").await;
        let err = fast().get_api(&url, 1024).await.unwrap_err();
        assert!(
            matches!(&err, NetFailure::Status { url: u, status: 404 } if *u == url),
            "{err:?}"
        );
    }

    #[tokio::test]
    async fn a_body_over_the_limit_is_too_large() {
        let (_server, url) = serve(200, &"x".repeat(2048)).await;
        let err = fast().get_api(&url, 1024).await.unwrap_err();
        assert!(
            matches!(err, NetFailure::TooLarge { limit: 1024, .. }),
            "{err:?}"
        );
        assert_eq!(fast().get_api(&url, 2048).await.unwrap().len(), 2048);
    }

    #[test]
    fn only_loopback_hosts_count_as_loopback() {
        for url in [
            "http://127.0.0.1:9/x",
            "http://127.8.0.1/",
            "http://[::1]:80/",
            "http://LOCALHOST/",
        ] {
            assert!(is_loopback(url), "{url}");
        }
        for url in [
            "https://gamebanana.com/",
            "http://192.0.2.1/",
            "http://localhost.evil.example/",
            "not a url",
        ] {
            assert!(!is_loopback(url), "{url}");
        }
    }

    #[tokio::test]
    async fn a_refused_connection_is_a_network_failure() {
        let err = fast()
            .get_api("http://127.0.0.1:1/x", 1024)
            .await
            .unwrap_err();
        assert!(matches!(err, NetFailure::Network { .. }), "{err:?}");
    }

    #[tokio::test]
    async fn a_network_failure_names_its_kind() {
        let refused = fast().get_api("http://127.0.0.1:1/x", 1024).await;
        let NetFailure::Network { message, .. } = refused.unwrap_err() else {
            panic!("a refused connection is a network failure");
        };
        assert!(message.starts_with("connect: "), "{message}");

        let server = MockServer::start().await;
        Mock::given(path("/x"))
            .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(5)))
            .mount(&server)
            .await;
        let timeouts = Timeouts {
            connect: Duration::from_secs(10),
            read: Duration::from_millis(100),
        };
        let http = Http::with(
            Duration::ZERO,
            Duration::from_millis(1),
            USER_AGENT,
            timeouts,
            &Redirects::Any,
            false,
        );
        let stalled = http.get_api(&format!("{}/x", server.uri()), 1024).await;
        let NetFailure::Network { message, .. } = stalled.unwrap_err() else {
            panic!("a stalled reply is a network failure");
        };
        assert!(message.starts_with("timeout: "), "{message}");
    }

    /// A server answering 429 with `retry_after` once, then "ok".
    async fn limited_once(retry_after: &str) -> (MockServer, String) {
        let server = MockServer::start().await;
        Mock::given(path("/x"))
            .respond_with(ResponseTemplate::new(429).insert_header("retry-after", retry_after))
            .up_to_n_times(1)
            .mount(&server)
            .await;
        Mock::given(path("/x"))
            .respond_with(ResponseTemplate::new(200).set_body_string("ok"))
            .mount(&server)
            .await;
        let url = format!("{}/x", server.uri());
        (server, url)
    }

    #[tokio::test]
    async fn a_retry_after_longer_than_the_backoff_is_waited_in_its_place() {
        let (_server, url) = limited_once("1").await;
        let http = Http::new(Duration::ZERO, Duration::from_millis(1), USER_AGENT);
        let start = Instant::now();
        assert_eq!(http.get_api(&url, 1024).await.unwrap(), b"ok");
        assert!(start.elapsed() >= Duration::from_secs(1));
    }

    #[tokio::test]
    async fn a_zero_retry_after_still_waits_the_backoff() {
        let (_server, url) = limited_once("0").await;
        let http = Http::new(Duration::ZERO, Duration::from_millis(300), USER_AGENT);
        let start = Instant::now();
        assert_eq!(http.get_api(&url, 1024).await.unwrap(), b"ok");
        assert!(start.elapsed() >= Duration::from_millis(300));
    }

    #[test]
    fn the_429_waits_of_one_request_stop_at_a_minute_in_all() {
        let backoff = Duration::from_secs(4);
        let secs = Duration::from_secs;
        assert_eq!(
            next_wait(Some("60"), backoff, Duration::ZERO),
            Some(secs(60))
        );
        assert_eq!(next_wait(Some("60"), backoff, secs(60)), None);
        assert_eq!(next_wait(Some("50"), backoff, secs(50)), Some(secs(10)));
        assert_eq!(next_wait(None, backoff, secs(58)), Some(secs(2)));
        assert_eq!(next_wait(None, backoff, Duration::ZERO), Some(backoff));
    }

    #[test]
    fn a_retry_after_in_seconds_is_capped_at_a_minute() {
        let backoff = Duration::from_secs(4);
        assert_eq!(rate_limit_wait(Some("7"), backoff), Duration::from_secs(7));
        assert_eq!(
            rate_limit_wait(Some("0"), backoff),
            backoff,
            "never under the backoff"
        );
        assert_eq!(rate_limit_wait(Some(" 3600 "), backoff), RETRY_AFTER_CAP);
        assert_eq!(RETRY_AFTER_CAP, Duration::from_secs(60));
    }

    #[test]
    fn a_missing_or_dated_retry_after_keeps_the_backoff() {
        let backoff = Duration::from_secs(4);
        assert_eq!(rate_limit_wait(None, backoff), backoff);
        let date = "Wed, 21 Oct 2026 07:28:00 GMT";
        assert_eq!(rate_limit_wait(Some(date), backoff), backoff);
        assert_eq!(rate_limit_wait(Some("-1"), backoff), backoff);
    }

    #[tokio::test]
    async fn open_retrying_skips_the_spacing_but_still_retries_a_rate_limit() {
        let server = MockServer::start().await;
        Mock::given(path("/x"))
            .respond_with(ResponseTemplate::new(429))
            .up_to_n_times(1)
            .mount(&server)
            .await;
        Mock::given(path("/x"))
            .respond_with(ResponseTemplate::new(200).set_body_string("ok"))
            .mount(&server)
            .await;
        let http = Http::new(Duration::from_secs(5), Duration::from_millis(1), USER_AGENT);
        let start = Instant::now();
        let body = http
            .open_retrying(&format!("{}/x", server.uri()), || {})
            .await
            .unwrap()
            .read_to_end(1024)
            .await
            .unwrap();
        assert_eq!(body, b"ok");
        assert!(start.elapsed() < Duration::from_secs(5), "no spacing wait");
        assert_eq!(requests(&server).await, 2);
    }

    #[tokio::test]
    async fn a_probe_sends_a_one_byte_range_and_returns_the_status() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/x"))
            .and(header("range", "bytes=0-0"))
            .and(header("user-agent", USER_AGENT))
            .respond_with(ResponseTemplate::new(206).set_body_string("a"))
            .mount(&server)
            .await;
        let url = format!("{}/x", server.uri());
        assert_eq!(fast().probe(&url).await.unwrap(), 206);
    }

    #[tokio::test]
    async fn a_probe_does_not_retry_a_rate_limit() {
        let (server, url) = serve(429, "").await;
        assert_eq!(fast().probe(&url).await.unwrap(), 429);
        assert_eq!(requests(&server).await, 1);
    }

    #[tokio::test]
    async fn a_probe_reads_no_body() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/big", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            use std::io::{Read as _, Write as _};
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 4096];
            let _ = stream.read(&mut request);
            // Announce 100 MB, send 16 bytes, then hold the connection without sending more.
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 104857600\r\n\r\n0123456789abcdef");
            std::thread::sleep(Duration::from_secs(6));
        });
        let start = Instant::now();
        let status = fast()
            .probe_within(&url, Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!(status, 200);
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "{:?}",
            start.elapsed()
        );
    }

    #[tokio::test]
    async fn a_probe_gives_up_at_its_limit() {
        let server = MockServer::start().await;
        Mock::given(path("/slow"))
            .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(5)))
            .mount(&server)
            .await;
        let url = format!("{}/slow", server.uri());
        let start = Instant::now();
        let err = fast()
            .probe_within(&url, Duration::from_millis(200))
            .await
            .unwrap_err();
        assert!(
            matches!(&err, NetFailure::Network { message, .. } if message.starts_with("timeout")),
            "{err:?}"
        );
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[tokio::test]
    async fn a_probe_refuses_plain_http_off_loopback_without_a_request() {
        let start = Instant::now();
        let err = fast().probe("http://192.0.2.1/x.vpk").await.unwrap_err();
        assert!(matches!(err, NetFailure::Untrusted { .. }), "{err:?}");
        assert!(start.elapsed() < Duration::from_millis(500));
    }

    #[tokio::test]
    async fn a_probe_refuses_a_redirect_to_plain_http_off_loopback() {
        let server = MockServer::start().await;
        Mock::given(path("/x"))
            .respond_with(
                ResponseTemplate::new(302).insert_header("location", "http://192.0.2.1/x"),
            )
            .mount(&server)
            .await;
        let url = format!("{}/x", server.uri());
        let err = fast()
            .probe_within(&url, Duration::from_secs(2))
            .await
            .unwrap_err();
        assert!(
            matches!(&err, NetFailure::Untrusted { url } if url == "http://192.0.2.1/x"),
            "{err:?}"
        );
    }
}
