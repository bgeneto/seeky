//! The transport, clock, backoff, and jitter seams the provisioner runs on
//! (SPEC-0013 §4.3, R8, R15).
//!
//! Everything that touches the network or the wall clock goes through a trait,
//! so every test in this crate is hermetic: a scripted transport, a fake clock,
//! a recording sleeper, and a fixed jitter. The shipping transport is
//! [`ureq_transport::UreqTransport`] behind the off-by-default `http` feature,
//! and it is the only code that can open a socket; the rest of the crate never
//! sees a third-party HTTP type (SPEC-0001 §4.4).
//!
//! A request is `<source>/<sha256>` plus an optional inclusive byte range
//! (R15). There is no manifest, key, or signature request, no cookie jar, no
//! redirect-with-credentials, no proxy discovery, and no installation
//! identifier. A redirect is followed only when its target is HTTPS.

use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use seeky_core::AssetId;

use crate::ProvisionError;

/// The product token every request carries.
///
/// It names the provisioner and the protocol version and nothing about the
/// machine, the user, or the installation (SPEC-0013-R15).
pub const PRODUCT_TOKEN: &str = "seeky-provision/1";

/// The bytes a ranged fetch needs (SPEC-0013 §4.3, R15).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct GetRequest {
    /// Inclusive `(first, last)` byte range, or `None` for the whole body.
    pub range: Option<(u64, u64)>,
    /// Reserved for a future conditional fetch; unused since v0.5 because no
    /// manifest is fetched.
    pub if_none_match: Option<String>,
}

impl GetRequest {
    /// A whole-body request with no condition.
    #[must_use]
    pub fn whole() -> Self {
        Self::default()
    }

    /// A request for the bytes from `offset` to `total - 1`.
    #[must_use]
    pub fn from_offset(offset: u64, total: u64) -> Self {
        if total == 0 || offset >= total {
            return Self::whole();
        }
        Self {
            range: Some((offset, total - 1)),
            if_none_match: None,
        }
    }

    /// A conditional request for the manifest.
    #[must_use]
    pub fn conditional(etag: impl Into<Option<String>>) -> Self {
        Self {
            range: None,
            if_none_match: etag.into(),
        }
    }

    /// Whether the request asks for a byte range.
    #[must_use]
    pub fn is_ranged(&self) -> bool {
        self.range.is_some()
    }
}

/// One response from the asset source.
pub struct GetResponse {
    /// HTTP status: `200`, `206`, or `304` in the expected cases.
    pub status: u16,
    /// The response body; read on the worker that owns the response.
    pub body: Box<dyn Read + Send>,
    /// The response `ETag`, when the source sent one.
    pub etag: Option<String>,
    /// The inclusive range the source actually sent, when it sent one.
    pub content_range: Option<(u64, u64)>,
    /// The `Content-Length` the source declared, when it declared one.
    pub content_length: Option<u64>,
}

impl GetResponse {
    /// Build a response over an in-memory body (used by the test transport).
    #[must_use]
    pub fn from_bytes(status: u16, body: Vec<u8>) -> Self {
        Self {
            status,
            content_length: Some(body.len() as u64),
            body: Box::new(std::io::Cursor::new(body)),
            etag: None,
            content_range: None,
        }
    }

    /// Set the reported content range.
    #[must_use]
    pub fn with_content_range(mut self, first: u64, last: u64) -> Self {
        self.content_range = Some((first, last));
        self
    }

    /// Set the reported entity tag.
    #[must_use]
    pub fn with_etag(mut self, etag: impl Into<String>) -> Self {
        self.etag = Some(etag.into());
        self
    }
}

impl std::fmt::Debug for GetResponse {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GetResponse")
            .field("status", &self.status)
            .field("etag", &self.etag)
            .field("content_range", &self.content_range)
            .field("content_length", &self.content_length)
            .finish_non_exhaustive()
    }
}

/// Why a request could not be completed (SPEC-0013-R8, R16).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TransportError {
    /// The name did not resolve, the connection failed, or the body dropped.
    Offline,
    /// The source did not answer within the transport's timeout.
    Timeout,
    /// The source answered with an HTTP status the provisioner must handle.
    Status {
        /// The HTTP status.
        status: u16,
    },
    /// The transport cannot express this request (for example TLS support is
    /// not compiled in).
    Unsupported,
    /// The source redirected to a URL that is not HTTPS; the redirect was
    /// refused (SPEC-0013-R15).
    InsecureRedirect,
}

impl std::fmt::Display for TransportError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Offline => formatter.write_str("the asset source is unreachable"),
            Self::Timeout => formatter.write_str("the asset source timed out"),
            Self::Status { status } => write!(formatter, "the asset source returned HTTP {status}"),
            Self::Unsupported => formatter.write_str("this build cannot perform a network request"),
            Self::InsecureRedirect => {
                formatter.write_str("the asset source redirected to a non-HTTPS URL")
            }
        }
    }
}

/// Resolve a redirect target and refuse anything that is not HTTPS
/// (SPEC-0013-R15).
///
/// An absolute HTTPS URL is accepted, an absolute-path reference is resolved
/// against the current origin, and a scheme-relative reference keeps the
/// current scheme (which must already be HTTPS). Everything else, including a
/// plain `http://` target, is refused.
///
/// # Errors
///
/// [`TransportError::InsecureRedirect`] when the target is not HTTPS, or when a
/// relative target cannot be resolved.
pub fn resolve_redirect(current: &str, location: &str) -> Result<String, TransportError> {
    let location = location.trim();
    let resolved = if let Some(rest) = location.strip_prefix("//") {
        let (scheme, _) = current
            .split_once("://")
            .ok_or(TransportError::InsecureRedirect)?;
        format!("{scheme}://{rest}")
    } else if location.starts_with('/') {
        let (scheme, rest) = current
            .split_once("://")
            .ok_or(TransportError::InsecureRedirect)?;
        let origin = rest.split('/').next().unwrap_or(rest);
        format!("{scheme}://{origin}{location}")
    } else {
        location.to_owned()
    };
    if !has_scheme(&resolved, &["https"]) {
        return Err(TransportError::InsecureRedirect);
    }
    Ok(resolved)
}

/// Whether `url` has one of these schemes, in any case.
///
/// The program must not contain a scheme with `://` alone: together with the next text it looks
/// like an address (SPEC-0015-R30).
pub(crate) fn has_scheme(url: &str, schemes: &[&str]) -> bool {
    url.split_once("://")
        .is_some_and(|(scheme, _)| schemes.iter().any(|s| scheme.eq_ignore_ascii_case(s)))
}

/// Everything that touches the network (SPEC-0013 §4.3).
///
/// Implementations must be `Send + Sync + 'static`: the download queue runs on a
/// worker pool, and each response body is read on the worker that owns it.
pub trait HttpTransport: Send + Sync + 'static {
    /// Fetch `url`. The suffix of `url` is always a manifest-derived relative
    /// path; the request carries nothing else (SPEC-0013-R15).
    ///
    /// # Errors
    ///
    /// A [`TransportError`] when the request cannot be completed; an HTTP
    /// status is returned in [`GetResponse::status`] instead of as an error so
    /// the caller can distinguish `304`, `403`, and `500`.
    fn get(&self, url: &str, request: GetRequest) -> Result<GetResponse, TransportError>;
}

/// The wall clock, so tests control timestamps and lock staleness.
pub trait Clock: Send + Sync {
    /// Seconds since the Unix epoch.
    fn now_unix_s(&self) -> u64;
}

/// The production clock.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_unix_s(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0)
    }
}

/// Waits between retries, so tests never sleep.
pub trait Sleeper: Send + Sync {
    /// Wait for `delay`.
    fn sleep(&self, delay: Duration);
}

/// The production sleeper.
#[derive(Clone, Copy, Debug, Default)]
pub struct ThreadSleeper;

impl Sleeper for ThreadSleeper {
    fn sleep(&self, delay: Duration) {
        std::thread::sleep(delay);
    }
}

/// A source of jitter for the bounded exponential backoff (SPEC-0013-R8).
pub trait Jitter: Send + Sync {
    /// The next pseudo-random 64-bit value.
    fn next_u64(&self) -> u64;
}

/// The production jitter: a xorshift64* stream seeded from the wall clock.
///
/// Jitter only spreads retries of independent clients; it is not a security
/// primitive, so no OS entropy source is needed (and none is a dependency).
#[derive(Debug)]
pub struct SystemJitter {
    state: AtomicU64,
}

impl Default for SystemJitter {
    fn default() -> Self {
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos() as u64)
            .unwrap_or(0x9e37_79b9_7f4a_7c15);
        Self {
            state: AtomicU64::new(seed | 1),
        }
    }
}

impl Jitter for SystemJitter {
    fn next_u64(&self) -> u64 {
        let mut value = self.state.load(Ordering::Relaxed);
        loop {
            let mut next = value;
            next ^= next >> 12;
            next ^= next << 25;
            next ^= next >> 27;
            let replacement = next;
            match self.state.compare_exchange_weak(
                value,
                replacement.max(1),
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => return next.wrapping_mul(0x2545_f491_4f6c_dd1d),
                Err(current) => value = current,
            }
        }
    }
}

/// The production transport: `ureq` over the operating system's trust store.
///
/// Compiled only with the `http` feature; see the module docs for why the
/// `native-tls-no-default` feature set is the one that passes ADR-0022.
#[cfg(feature = "http")]
pub mod ureq_transport;

/// The retry budget and backoff shape for one file (SPEC-0013 §4.8, R8).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RetryPolicy {
    /// Total attempts per file: the initial attempt plus its retries. `3` is
    /// the initial attempt plus two retries, the number R8 and R9 share.
    pub attempts: u32,
    /// Delay before the first retry.
    pub base_delay_ms: u64,
    /// Upper bound for any single delay.
    pub max_delay_ms: u64,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            attempts: 3,
            base_delay_ms: 250,
            max_delay_ms: 30_000,
        }
    }
}

impl RetryPolicy {
    /// Build a policy, clamping the attempt count to at least one.
    #[must_use]
    pub fn new(attempts: u32, base_delay_ms: u64, max_delay_ms: u64) -> Self {
        Self {
            attempts: attempts.max(1),
            base_delay_ms,
            max_delay_ms: max_delay_ms.max(base_delay_ms),
        }
    }

    /// The delay in milliseconds after the `retry`-th failed attempt.
    ///
    /// The delay doubles per retry up to `max_delay_ms`, and the jitter picks a
    /// value in the upper half of that window, so every delay is bounded and
    /// two clients do not retry in lockstep.
    #[must_use]
    pub fn delay_ms(&self, retry: u32, jitter: &dyn Jitter) -> u64 {
        if retry == 0 || self.base_delay_ms == 0 {
            return 0;
        }
        let exponent = retry.saturating_sub(1).min(31);
        let window = self
            .base_delay_ms
            .saturating_mul(1_u64 << exponent)
            .min(self.max_delay_ms);
        let floor = window / 2;
        if floor == 0 {
            return window;
        }
        window - jitter.next_u64() % (floor + 1)
    }

    /// Convert a transport failure into a provisioner failure for `asset`.
    pub(crate) fn transport_error(error: TransportError, asset: Option<AssetId>) -> ProvisionError {
        match error {
            TransportError::Offline | TransportError::Timeout => ProvisionError::Offline { asset },
            TransportError::Status { status } => ProvisionError::ManifestUnavailable {
                asset,
                status: Some(status),
            },
            TransportError::Unsupported => ProvisionError::io_kind(
                "opening a network connection",
                std::io::ErrorKind::Unsupported,
            ),
            TransportError::InsecureRedirect => ProvisionError::InsecureRedirect { asset },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A jitter that replays a fixed script.
    #[derive(Debug)]
    struct ScriptedJitter(std::sync::Mutex<Vec<u64>>);

    impl Jitter for ScriptedJitter {
        fn next_u64(&self) -> u64 {
            let mut script = self.0.lock().expect("script lock");
            if script.is_empty() {
                0
            } else {
                script.remove(0)
            }
        }
    }

    // SPEC-0013-R8: backoff grows, is bounded, and carries jitter.
    #[test]
    fn retry_backoff_is_bounded_and_jittered() {
        let policy = RetryPolicy::default();
        assert_eq!(policy.attempts, 3);
        assert_eq!(policy.base_delay_ms, 250);

        // A zero jitter picks the top of each window: base, 2x, 4x.
        let zero = ScriptedJitter(std::sync::Mutex::new(vec![0; 8]));
        assert_eq!(policy.delay_ms(1, &zero), 250);
        assert_eq!(policy.delay_ms(2, &zero), 500);
        assert_eq!(policy.delay_ms(3, &zero), 1_000);

        // A maximal jitter picks the lower half of the window, never less.
        let maximal = ScriptedJitter(std::sync::Mutex::new(vec![u64::MAX; 8]));
        let lower = policy.delay_ms(1, &maximal);
        assert!((125..=250).contains(&lower), "delay {lower}");
        let lower = policy.delay_ms(2, &maximal);
        assert!((250..=500).contains(&lower), "delay {lower}");

        // Two different jitter values produce different delays for one retry.
        let low = ScriptedJitter(std::sync::Mutex::new(vec![3]));
        let high = ScriptedJitter(std::sync::Mutex::new(vec![1_000]));
        assert_ne!(policy.delay_ms(2, &low), policy.delay_ms(2, &high));

        // The window never exceeds the configured ceiling.
        for retry in 1..64 {
            let delay = policy.delay_ms(retry, &high);
            assert!(delay <= policy.max_delay_ms, "retry {retry} delay {delay}");
            assert!(delay <= policy.base_delay_ms << (retry - 1).min(31));
        }

        // No retry left means no delay.
        assert_eq!(policy.delay_ms(0, &zero), 0);
        let immediate = RetryPolicy::new(3, 0, 0);
        assert_eq!(immediate.delay_ms(2, &zero), 0);
    }

    // SPEC-0013-R8: the attempt count is the initial try plus its retries.
    #[test]
    fn retry_policy_clamps_to_at_least_one_attempt() {
        assert_eq!(RetryPolicy::new(0, 10, 100).attempts, 1);
        assert_eq!(RetryPolicy::new(5, 10, 100).attempts, 5);
    }

    // SPEC-0013-R15: the request shape carries a range and a condition only.
    #[test]
    fn request_shape_is_ranged_or_conditional() {
        let whole = GetRequest::whole();
        assert!(whole.range.is_none());
        assert!(whole.if_none_match.is_none());

        let ranged = GetRequest::from_offset(10, 100);
        assert_eq!(ranged.range, Some((10, 99)));
        assert!(ranged.is_ranged());

        let done = GetRequest::from_offset(100, 100);
        assert!(done.range.is_none());

        let conditional = GetRequest::conditional(Some("etag-1".to_owned()));
        assert_eq!(conditional.if_none_match.as_deref(), Some("etag-1"));
        assert!(GetRequest::conditional(None).if_none_match.is_none());
    }

    // SPEC-0013-R15: only an HTTPS redirect is followed.
    #[test]
    fn redirect_to_non_https_is_refused() {
        let current = "https://github.com/bgeneto/seeky/releases/download/assets-x/abc";
        assert_eq!(
            resolve_redirect(current, "https://release-assets.githubusercontent.com/abc")
                .expect("absolute HTTPS"),
            "https://release-assets.githubusercontent.com/abc"
        );
        assert_eq!(
            resolve_redirect(current, "/next").expect("an absolute path stays on HTTPS"),
            "https://github.com/next"
        );
        assert!(matches!(
            resolve_redirect(current, "http://example.invalid/abc"),
            Err(TransportError::InsecureRedirect)
        ));
        // A scheme-relative target inherits HTTPS and is allowed.
        assert_eq!(
            resolve_redirect(current, "//example.invalid/abc").expect("scheme-relative HTTPS"),
            "https://example.invalid/abc"
        );
        assert!(matches!(
            resolve_redirect(current, "ftp://example.invalid/abc"),
            Err(TransportError::InsecureRedirect)
        ));
        assert!(matches!(
            resolve_redirect("http://example.invalid/current", "/next"),
            Err(TransportError::InsecureRedirect)
        ));
    }

    #[test]
    fn transport_failures_map_onto_the_error_taxonomy() {
        let asset = Some(AssetId("embed/example/2026.12".to_owned()));
        assert!(matches!(
            RetryPolicy::transport_error(TransportError::Offline, asset.clone()),
            ProvisionError::Offline { .. }
        ));
        let status = RetryPolicy::transport_error(TransportError::Status { status: 403 }, asset);
        assert!(matches!(
            status,
            ProvisionError::ManifestUnavailable {
                status: Some(403),
                ..
            }
        ));
        assert!(!status.is_retryable());
    }

    #[test]
    fn product_token_names_no_machine() {
        assert!(PRODUCT_TOKEN.starts_with("seeky-provision/"));
        assert!(!PRODUCT_TOKEN.contains('@'));
        assert!(PRODUCT_TOKEN.len() < 40);
    }

    #[test]
    fn system_clock_reports_epoch_seconds() {
        let now = SystemClock.now_unix_s();
        assert!(now > 1_600_000_000);
    }
}
