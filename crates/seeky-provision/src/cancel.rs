//! A transport whose waits end when a token is set (SPEC-0013-R50).
//!
//! The timeouts of a transport are long, and no token reaches into a blocked
//! read. So the request and the reads of the body run on a thread of their own,
//! and the download leaves that thread behind when the source hangs; it ends
//! with the timeout of the transport and holds nothing but the connection.

use std::io::{self, Read};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::time::Duration;

use seeky_core::CancelToken;

use crate::transport::{GetRequest, GetResponse, HttpTransport, TransportError};

/// How often a wait looks at the token.
const LOOK: Duration = Duration::from_millis(50);

pub(crate) struct Cancellable {
    inner: Arc<dyn HttpTransport>,
    cancel: CancelToken,
}

impl Cancellable {
    pub(crate) fn new(inner: Arc<dyn HttpTransport>, cancel: CancelToken) -> Self {
        Self { inner, cancel }
    }
}

impl HttpTransport for Cancellable {
    fn get(&self, url: &str, request: GetRequest) -> Result<GetResponse, TransportError> {
        let inner = Arc::clone(&self.inner);
        let url = url.to_owned();
        let (answer, answered) = sync_channel(1);
        spawn(move || {
            let _ = answer.send(inner.get(&url, request));
        })
        .map_err(|_| TransportError::Offline)?;
        let mut response = wait(&answered, &self.cancel).map_err(|_| TransportError::Offline)??;
        let (chunk, chunks) = sync_channel(1);
        let body = response.body;
        spawn(move || pump(body, &chunk)).map_err(|_| TransportError::Offline)?;
        response.body = Box::new(Body {
            chunks,
            cancel: self.cancel.clone(),
            chunk: Vec::new(),
            read: 0,
        });
        Ok(response)
    }
}

fn spawn(work: impl FnOnce() + Send + 'static) -> io::Result<()> {
    std::thread::Builder::new()
        .name("seeky-download".into())
        .spawn(work)
        .map(drop)
}

/// The next message, unless the token is set first.
fn wait<T>(from: &Receiver<T>, cancel: &CancelToken) -> io::Result<T> {
    while !cancel.is_cancelled() {
        match from.recv_timeout(LOOK) {
            Ok(message) => return Ok(message),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    Err(io::Error::other("the download ended"))
}

/// Read the body until its end, an error, or a reader that left.
fn pump(mut body: Box<dyn Read + Send>, to: &SyncSender<io::Result<Vec<u8>>>) {
    loop {
        let mut chunk = vec![0_u8; 64 * 1024];
        let read = body.read(&mut chunk).map(|read| {
            chunk.truncate(read);
            chunk
        });
        let last = read.as_ref().map_or(true, Vec::is_empty);
        if to.send(read).is_err() || last {
            return;
        }
    }
}

struct Body {
    chunks: Receiver<io::Result<Vec<u8>>>,
    cancel: CancelToken,
    chunk: Vec<u8>,
    read: usize,
}

impl Read for Body {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.read == self.chunk.len() {
            self.chunk = wait(&self.chunks, &self.cancel)??;
            self.read = 0;
        }
        let taken = (&self.chunk[self.read..]).read(buffer)?;
        self.read += taken;
        Ok(taken)
    }
}
