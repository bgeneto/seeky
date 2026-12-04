//! The real `HttpTransport` over `ureq` and the operating system's trust store
//! (SPEC-0013 §4.3, Q3).
//!
//! `ureq` is built with `native-tls-no-default`, which is MIT OR Apache-2.0 and
//! deliberately omits ureq's own `native-tls` feature: that one adds
//! `webpki-root-certs` (CDLA-Permissive-2.0), which ADR-0022 does not allow. The
//! resulting TLS stack is the platform's own - SChannel on Windows, the Security
//! Framework on macOS, OpenSSL on Linux - so there is **no bundled root store**
//! and no CDLA-licensed crate in the graph.
//!
//! Everything still goes through the [`HttpTransport`] trait: the provisioner
//! and every test use the scripted fake, and only a build that enables this
//! crate's `http` feature can open a socket. `http_status_as_error` is off, so a
//! `403` or `500` arrives as a [`GetResponse::status`] the provisioner turns
//! into its own typed error; compression is never requested, because the
//! download queue accounts for exact byte offsets and ranges.

use std::time::Duration;

use super::{
    GetRequest, GetResponse, HttpTransport, PRODUCT_TOKEN, TransportError, resolve_redirect,
};

/// Timeouts and redirect policy for the real transport.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UreqOptions {
    /// Connect timeout.
    pub connect_timeout: Duration,
    /// Whole-request timeout: connect, headers, and body for one fetch.
    pub request_timeout: Duration,
    /// Idle timeout while a body is being read.
    pub read_timeout: Duration,
    /// Redirects to follow. A target is followed only when it is HTTPS
    /// (SPEC-0013-R15); GitHub Releases redirects its download host once.
    pub max_redirects: u32,
}

impl Default for UreqOptions {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(15),
            request_timeout: Duration::from_secs(60),
            read_timeout: Duration::from_secs(60),
            max_redirects: 5,
        }
    }
}

/// A [`HttpTransport`] over `ureq` with the platform TLS stack.
#[derive(Debug)]
pub struct UreqTransport {
    agent: ureq::Agent,
    options: UreqOptions,
}

impl UreqTransport {
    /// Build a transport with the given options.
    #[must_use]
    pub fn new(options: UreqOptions) -> Self {
        // ureq's default provider is Rustls, which this build does not compile
        // in: an `https` request would panic inside ureq. Name the platform
        // stack and the platform trust store explicitly.
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::NativeTls)
            .root_certs(ureq::tls::RootCerts::PlatformVerifier)
            .build();
        let config = ureq::Agent::config_builder()
            .tls_config(tls)
            .timeout_connect(Some(options.connect_timeout))
            .timeout_recv_response(Some(options.request_timeout))
            .timeout_recv_body(Some(options.read_timeout))
            // The loop in get() validates each destination before following it.
            .max_redirects(0)
            // A status is data, not a transport failure: the provisioner maps
            // `403`, `404`, `500`, and `206` itself (SPEC-0013-R8, R16).
            .http_status_as_error(false)
            .build();
        Self {
            agent: ureq::Agent::new_with_config(config),
            options,
        }
    }

    /// The options this transport was built with.
    #[must_use]
    pub fn options(&self) -> UreqOptions {
        self.options
    }
}

impl Default for UreqTransport {
    fn default() -> Self {
        Self::new(UreqOptions::default())
    }
}

impl HttpTransport for UreqTransport {
    fn get(&self, url: &str, request: GetRequest) -> Result<GetResponse, TransportError> {
        let mut current = url.to_owned();
        let mut followed = 0_u32;
        loop {
            let mut builder = self
                .agent
                .get(&current)
                .header("User-Agent", PRODUCT_TOKEN)
                // No transparent decompression: byte offsets and ranges must
                // match what the manifest pins.
                .header("Accept-Encoding", "identity");
            if let Some((first, last)) = request.range {
                builder = builder.header("Range", format!("bytes={first}-{last}"));
            }
            if let Some(etag) = request.if_none_match.as_deref() {
                builder = builder.header("If-None-Match", etag);
            }

            let (parts, body) = builder
                .call()
                .map_err(|error| map_error(&error))?
                .into_parts();
            let header = |name: &str| {
                parts
                    .headers
                    .get(name)
                    .and_then(|value| value.to_str().ok())
                    .map(str::to_owned)
            };
            let status = parts.status.as_u16();
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                if followed >= self.options.max_redirects {
                    return Err(TransportError::Offline);
                }
                let location = header("location").ok_or(TransportError::Offline)?;
                current = resolve_redirect(&current, &location)?;
                followed += 1;
                // Drop the redirect body and request the target.
                continue;
            }
            return Ok(GetResponse {
                status,
                body: Box::new(body.into_reader()),
                etag: header("etag"),
                content_range: header("content-range")
                    .and_then(|value| parse_content_range(&value)),
                content_length: header("content-length")
                    .and_then(|value| value.parse::<u64>().ok()),
            });
        }
    }
}

/// Map a `ureq` failure onto the provisioner's transport error (R16).
fn map_error(error: &ureq::Error) -> TransportError {
    match error {
        ureq::Error::StatusCode(status) => TransportError::Status { status: *status },
        ureq::Error::Timeout(_) => TransportError::Timeout,
        ureq::Error::Tls(_) => TransportError::Unsupported,
        ureq::Error::Io(_)
        | ureq::Error::ConnectionFailed
        | ureq::Error::HostNotFound
        | ureq::Error::Protocol(_) => TransportError::Offline,
        _ => TransportError::Offline,
    }
}

/// Parse `bytes <first>-<last>/<total>` into the inclusive range.
#[must_use]
pub fn parse_content_range(value: &str) -> Option<(u64, u64)> {
    let rest = value.trim().strip_prefix("bytes")?.trim_start();
    // A `bytes */<total>` range answer carries no range this client can use.
    let range = rest.split('/').next()?;
    let (first, last) = range.split_once('-')?;
    Some((first.trim().parse().ok()?, last.trim().parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;

    // SPEC-0013 §4.3, Q3: the shipped transport is a `HttpTransport`.
    #[test]
    fn transport_is_a_http_transport_with_the_default_options() {
        let transport = UreqTransport::default();
        assert_eq!(transport.options(), UreqOptions::default());
        assert_eq!(transport.options().max_redirects, 5);
        assert!(transport.options().connect_timeout <= transport.options().request_timeout);
        // The trait object the provisioner stores is satisfiable.
        let boxed: Arc<dyn HttpTransport> = Arc::new(transport);
        assert_eq!(Arc::strong_count(&boxed), 1);
    }

    // Regression: the agent used ureq's default Rustls provider, which this
    // build does not compile, so the first `https` download panicked.
    #[test]
    fn transport_uses_the_platform_tls_stack() {
        let transport = UreqTransport::default();
        let tls = transport.agent.config().tls_config();
        assert_eq!(tls.provider(), ureq::tls::TlsProvider::NativeTls);
        assert!(matches!(
            tls.root_certs(),
            ureq::tls::RootCerts::PlatformVerifier
        ));
    }

    // SPEC-0013-R15: only the transport's HTTPS-checked redirect loop may
    // follow a redirect. Inspect the agent policy without making a request.
    #[test]
    fn redirects_are_checked_by_the_provisioning_transport() {
        let transport = UreqTransport::default();
        assert!(transport.options().max_redirects > 0);
        assert_eq!(transport.agent.config().max_redirects(), 0);
    }

    #[test]
    fn content_range_parsing_accepts_the_wire_form() {
        assert_eq!(parse_content_range("bytes 10-19/20"), Some((10, 19)));
        assert_eq!(parse_content_range("bytes 0-0/1"), Some((0, 0)));
        assert_eq!(parse_content_range("bytes */20"), None);
        assert_eq!(parse_content_range("nonsense"), None);
        assert_eq!(parse_content_range("bytes 10-/20"), None);
    }

    /// A one-request loopback server: it answers with `response` and returns the
    /// request line and headers it saw. Nothing leaves 127.0.0.1.
    fn serve_once(response: &'static str) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let address = listener.local_addr().expect("local address");
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .expect("read timeout");
            let mut request = Vec::new();
            let mut buffer = [0_u8; 1024];
            loop {
                let read = stream.read(&mut buffer).expect("read request");
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..read]);
                if request.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            stream
                .write_all(response.as_bytes())
                .expect("write response");
            stream.flush().expect("flush response");
            String::from_utf8_lossy(&request).into_owned()
        });
        (format!("http://{address}"), handle)
    }

    // SPEC-0013-R8/R15: the real client sends a range and reads a 206 back.
    // The server is a std loopback listener, so no external network and no new
    // dependency is involved.
    #[test]
    fn ranged_request_reaches_a_loopback_server() {
        let (base, handle) = serve_once(
            "HTTP/1.1 206 Partial Content\r\n\
             Content-Length: 5\r\n\
             Content-Range: bytes 2-6/9\r\n\
             ETag: \"v1\"\r\n\
             \r\n\
             45678",
        );
        let options = UreqOptions {
            connect_timeout: Duration::from_secs(5),
            request_timeout: Duration::from_secs(10),
            read_timeout: Duration::from_secs(5),
            max_redirects: 0,
        };
        let transport = UreqTransport::new(options);
        let mut response = transport
            .get(
                &format!("{base}/models/example/2026.12/text_int8.onnx"),
                GetRequest::from_offset(2, 9),
            )
            .expect("the loopback request succeeds");
        assert_eq!(response.status, 206);
        assert_eq!(response.content_range, Some((2, 6)));
        assert_eq!(response.etag.as_deref(), Some("\"v1\""));
        let mut body = Vec::new();
        response.body.read_to_end(&mut body).expect("read body");
        assert_eq!(body, b"45678");

        let request = handle.join().expect("server thread");
        assert!(request.starts_with("GET /models/example/2026.12/text_int8.onnx HTTP/1.1"));
        let lower = request.to_ascii_lowercase();
        assert!(lower.contains("range: bytes=2-8"), "{request}");
        assert!(lower.contains("accept-encoding: identity"), "{request}");
        assert!(lower.contains("user-agent: seeky-provision/1"), "{request}");
        // Nothing about the machine, the user, or the cache travels (R15).
        assert!(!lower.contains("cookie"), "{request}");
        assert!(!lower.contains("authorization"), "{request}");
    }

    // SPEC-0013-R16: an error status is data the provisioner maps, not a
    // transport failure.
    #[test]
    fn error_status_is_returned_as_a_status() {
        let (base, handle) = serve_once("HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n");
        let transport = UreqTransport::new(UreqOptions {
            connect_timeout: Duration::from_secs(5),
            request_timeout: Duration::from_secs(10),
            read_timeout: Duration::from_secs(5),
            max_redirects: 0,
        });
        let response = transport
            .get(&format!("{base}/manifest.json"), GetRequest::whole())
            .expect("403 is a response, not an error");
        assert_eq!(response.status, 403);
        assert_eq!(response.content_range, None);
        let request = handle.join().expect("server thread");
        assert!(!request.to_ascii_lowercase().contains("if-none-match"));
    }

    // SPEC-0013-R16: an unreachable loopback port is a typed transport error.
    #[test]
    fn closed_port_is_offline() {
        // Bind and drop, so the port is almost certainly closed.
        let address = TcpListener::bind("127.0.0.1:0")
            .expect("bind")
            .local_addr()
            .expect("address");
        let transport = UreqTransport::new(UreqOptions {
            connect_timeout: Duration::from_secs(2),
            request_timeout: Duration::from_secs(2),
            read_timeout: Duration::from_secs(2),
            max_redirects: 0,
        });
        let error = transport
            .get(
                &format!("http://{address}/manifest.json"),
                GetRequest::whole(),
            )
            .expect_err("nothing listens there");
        assert!(
            matches!(error, TransportError::Offline | TransportError::Timeout),
            "got {error:?}"
        );
    }
}
