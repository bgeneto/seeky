//! Deterministic test doubles for the network, clock, backoff, free space, and
//! retention seams (SPEC-0013 §6.1: every test is hardware-free, uses a fake
//! transport and a per-test temporary directory, and never touches the network).

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::Duration;

use crate::transport::TransportError;
use crate::transport::{Clock, GetRequest, GetResponse, HttpTransport, Jitter, Sleeper};

/// What the scripted transport does for the next request instead of answering.
#[derive(Clone, Copy, Debug)]
pub(crate) enum TransportScript {
    /// Answer with an empty body and this status.
    Status(u16),
    /// Fail the request without an HTTP status.
    Error(TransportError),
}

/// One request the transport saw.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct RecordedRequest {
    /// The absolute URL.
    pub url: String,
    /// The requested inclusive byte range.
    pub range: Option<(u64, u64)>,
    /// The conditional header, when one was sent.
    pub if_none_match: Option<String>,
}

struct Inner {
    bodies: HashMap<String, Vec<u8>>,
    requests: Vec<RecordedRequest>,
    failures: VecDeque<TransportScript>,
    truncations: VecDeque<usize>,
    ignore_range: VecDeque<bool>,
    wrong_range: VecDeque<bool>,
}

/// A transport whose answers are scripted per request.
pub(crate) struct ScriptedTransport {
    inner: Mutex<Inner>,
}

impl Default for ScriptedTransport {
    fn default() -> Self {
        Self {
            inner: Mutex::new(Inner {
                bodies: HashMap::new(),
                requests: Vec::new(),
                failures: VecDeque::new(),
                truncations: VecDeque::new(),
                ignore_range: VecDeque::new(),
                wrong_range: VecDeque::new(),
            }),
        }
    }
}
impl ScriptedTransport {
    /// A transport with no bodies and no scripted behaviour.
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Register the whole body of `url`.
    pub(crate) fn insert(&self, url: impl Into<String>, body: &[u8]) {
        self.lock().bodies.insert(url.into(), body.to_vec());
    }

    /// Script `times` identical failures for the next requests.
    pub(crate) fn fail_next(&self, script: TransportScript, times: usize) {
        let mut inner = self.lock();
        for _ in 0..times {
            inner.failures.push_back(script);
        }
    }

    /// Cut the next response body to `limit` bytes.
    pub(crate) fn truncate_next(&self, limit: usize) {
        self.lock().truncations.push_back(limit);
    }

    /// Answer the next range request with the whole body and status `200`.
    pub(crate) fn ignore_range_once(&self) {
        self.lock().ignore_range.push_back(true);
    }

    /// Report a different `Content-Range` than the one requested, once.
    pub(crate) fn wrong_range_next(&self) {
        self.lock().wrong_range.push_back(true);
    }

    /// Every request seen so far, in order.
    pub(crate) fn requests(&self) -> Vec<RecordedRequest> {
        self.lock().requests.clone()
    }

    /// Forget the recorded requests; scripted behaviour is kept.
    pub(crate) fn reset_requests(&self) {
        self.lock().requests.clear();
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().expect("transport lock")
    }
}

impl HttpTransport for ScriptedTransport {
    fn get(&self, url: &str, request: GetRequest) -> Result<GetResponse, TransportError> {
        let mut inner = self.lock();
        inner.requests.push(RecordedRequest {
            url: url.to_owned(),
            range: request.range,
            if_none_match: request.if_none_match.clone(),
        });
        if let Some(script) = inner.failures.pop_front() {
            return match script {
                TransportScript::Status(status) => Ok(GetResponse::from_bytes(status, Vec::new())),
                TransportScript::Error(error) => Err(error),
            };
        }
        let Some(body) = inner.bodies.get(url).cloned() else {
            return Ok(GetResponse::from_bytes(404, Vec::new()));
        };
        match request.range {
            Some((first, last)) => {
                let ignore_range = inner.ignore_range.pop_front().unwrap_or(false);
                let wrong_range = inner.wrong_range.pop_front().unwrap_or(false);
                let truncation = inner.truncations.pop_front();
                if ignore_range {
                    let mut slice = body;
                    if let Some(limit) = truncation {
                        slice.truncate(limit);
                    }
                    return Ok(GetResponse::from_bytes(200, slice));
                }
                let length = body.len() as u64;
                if first >= length {
                    return Ok(GetResponse::from_bytes(416, Vec::new()));
                }
                let last = last.min(length - 1);
                let mut slice = body[first as usize..=last as usize].to_vec();
                if let Some(limit) = truncation {
                    slice.truncate(limit);
                }
                let reported = if wrong_range {
                    (0, last - first)
                } else {
                    (first, last)
                };
                Ok(GetResponse::from_bytes(206, slice).with_content_range(reported.0, reported.1))
            }
            None => {
                let truncation = inner.truncations.pop_front();
                let mut slice = body;
                if let Some(limit) = truncation {
                    slice.truncate(limit);
                }
                Ok(GetResponse::from_bytes(200, slice))
            }
        }
    }
}

/// A clock that only moves when a test moves it.
#[derive(Debug)]
pub(crate) struct FakeClock {
    now: Mutex<u64>,
}

impl FakeClock {
    /// A clock at `now`.
    pub(crate) fn new(now: u64) -> Self {
        Self {
            now: Mutex::new(now),
        }
    }
}
impl Clock for FakeClock {
    fn now_unix_s(&self) -> u64 {
        *self.now.lock().expect("clock lock")
    }
}

/// A sleeper that records the delays instead of waiting.
#[derive(Debug, Default)]
pub(crate) struct RecordingSleeper {
    delays: Mutex<Vec<u64>>,
}

impl RecordingSleeper {
    /// The delays requested, in milliseconds.
    pub(crate) fn delays(&self) -> Vec<u64> {
        self.delays.lock().expect("sleeper lock").clone()
    }
}

impl Sleeper for RecordingSleeper {
    fn sleep(&self, delay: Duration) {
        self.delays
            .lock()
            .expect("sleeper lock")
            .push(delay.as_millis() as u64);
    }
}

/// A jitter source that always returns the same value.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FixedJitter(pub(crate) u64);

impl FixedJitter {
    /// Jitter that returns `value`.
    pub(crate) fn new(value: u64) -> Self {
        Self(value)
    }
}

impl Jitter for FixedJitter {
    fn next_u64(&self) -> u64 {
        self.0
    }
}

/// A free-space probe with a settable answer.
#[derive(Debug)]
pub(crate) struct FakeFreeSpace {
    available: Mutex<u64>,
}

impl FakeFreeSpace {
    /// A probe that reports `available` bytes.
    pub(crate) fn new(available: u64) -> Self {
        Self {
            available: Mutex::new(available),
        }
    }

    /// Change the reported free space.
    pub(crate) fn set(&self, available: u64) {
        *self.available.lock().expect("free space lock") = available;
    }
}

impl crate::FreeSpaceProbe for FakeFreeSpace {
    fn available_bytes(&self, _data_dir: &std::path::Path) -> Result<u64, crate::ProvisionError> {
        Ok(*self.available.lock().expect("free space lock"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripted_transport_serves_ranges_and_scripted_failures() {
        let transport = ScriptedTransport::new();
        transport.insert("https://example.invalid/a", b"0123456789");
        let mut ranged = transport
            .get("https://example.invalid/a", GetRequest::from_offset(4, 10))
            .expect("ranged");
        assert_eq!(ranged.status, 206);
        assert_eq!(ranged.content_range, Some((4, 9)));
        let mut body = Vec::new();
        std::io::Read::read_to_end(&mut ranged.body, &mut body).expect("read");
        assert_eq!(body, b"456789");

        transport.fail_next(TransportScript::Status(503), 1);
        let unavailable = transport
            .get("https://example.invalid/a", GetRequest::whole())
            .expect("scripted status");
        assert_eq!(unavailable.status, 503);

        let missing = transport
            .get("https://example.invalid/absent", GetRequest::whole())
            .expect("404");
        assert_eq!(missing.status, 404);
        assert_eq!(transport.requests().len(), 3);
    }
}
