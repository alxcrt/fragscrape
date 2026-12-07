//! The server: connections, and requests read off them for the [`App`] to answer.
//!
//! Everything runs on the service's one thread: the listener is a task, each connection
//! is a task, and each request's handler is a task again ([`App::handle`]), whose answer
//! the connection waits for. A client that goes away takes its connection with it, not
//! the handler: work that was begun (a reading from a source, a place in a line) comes to
//! its end and is there for the next caller.
//!
//! No client holds a connection for ever: the head of a request has to arrive in
//! [`Limits::head_ms`] (which is also how long a connection is kept between requests), its
//! body in [`Limits::body_ms`], and an answer has to be taken: a connection whose client
//! reads nothing for [`Limits::write_ms`] is closed.

use std::cell::Cell;
use std::convert::Infallible;
use std::future::Future;
use std::io;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use http::HeaderValue;
use http::header::CONNECTION;
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::{Body, Incoming};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, Sleep};

use super::app::{App, Gauge};
use super::body::{BODY_LIMIT, BodyError};
use super::client::canonical;
use super::request::Request;
#[cfg(test)]
use super::response::Response;
use crate::{logger, rt};

/// What a client may take of the server: how much, and for how long.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Maximum number of sockets handled concurrently.
    pub connections: usize,
    /// The largest head of a request (its first line and its headers), in bytes. A larger
    /// one is answered 431
    pub head_bytes: usize,
    /// How long the head of a request may take to arrive, counted from the moment the
    /// connection is free for it: also how long an idle connection is kept
    pub head_ms: u64,
    /// The largest body, in bytes
    pub body_bytes: usize,
    /// How long a body may take to arrive
    pub body_ms: u64,
    /// How long a client may take nothing of an answer before its connection is closed
    pub write_ms: u64,
    /// How long open requests get to finish at shutdown
    pub grace_ms: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self { connections: 1024, head_bytes: 16 * 1024, head_ms: 60_000, body_bytes: BODY_LIMIT, body_ms: 30_000, write_ms: 30_000, grace_ms: 10_000 }
    }
}

/// A listening server.
pub struct Server {
    address: SocketAddr,
    app: Rc<App>,
    grace_ms: u64,
    closing: watch::Sender<bool>,
    connections: Rc<Gauge>,
    accepting: JoinHandle<()>,
}

impl Server {
    /// The address that takes connections for `port` from everywhere, IPv4 and IPv6
    /// (what `app.listen(port)` listens on).
    pub const fn everywhere(port: u16) -> SocketAddr {
        SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), port)
    }

    /// Listen on `address` and answer with `app`. Port 0 is any free port
    /// ([`Server::local_addr`] says which).
    pub async fn bind(address: SocketAddr, app: Rc<App>, limits: Limits) -> io::Result<Self> {
        let listener = TcpListener::bind(address).await?;
        let address = listener.local_addr()?;
        let (closing, closed) = watch::channel(false);
        let connections = Rc::new(Gauge::default());
        let accepting = tokio::task::spawn_local(accept(listener, Rc::clone(&app), limits, closed, Rc::clone(&connections)));
        Ok(Self { address, app, grace_ms: limits.grace_ms, closing, connections, accepting })
    }

    /// The address listened on.
    pub const fn local_addr(&self) -> SocketAddr {
        self.address
    }

    /// Stop taking connections, and wait for the requests under way: idle connections are
    /// closed at once, the others when their answer is written, and handlers whose client
    /// has gone are waited for as well. `false` when some of that was still going on after
    /// [`Limits::grace_ms`] (it is then left to end with the process).
    pub async fn shutdown(self) -> bool {
        self.closing.send_replace(true);
        drop(self.accepting.await);
        let ended = async {
            self.connections.idle().await;
            self.app.idle().await;
        };
        rt::timeout(self.grace_ms, ended).await.is_some()
    }
}

/// Take connections until told to close.
async fn accept(listener: TcpListener, app: Rc<App>, limits: Limits, mut closed: watch::Receiver<bool>, connections: Rc<Gauge>) {
    let capacity = Arc::new(Semaphore::new(limits.connections.max(1)));
    loop {
        let permit = tokio::select! {
            _ = closed.wait_for(|closing| *closing) => return,
            permit = Arc::clone(&capacity).acquire_owned() => permit.expect("the connection semaphore stays open"),
        };
        let accepted = tokio::select! {
            biased;
            _ = closed.wait_for(|closing| *closing) => return,
            accepted = listener.accept() => accepted,
        };
        match accepted {
            Ok((stream, peer)) => {
                // Answers are written whole: nothing is gained by waiting for more to send
                drop(stream.set_nodelay(true));
                let open = connections.enter();
                let (app, closed) = (Rc::clone(&app), closed.clone());
                drop(tokio::task::spawn_local(async move {
                    connection(stream, canonical(peer.ip()), app, limits, closed).await;
                    drop(open);
                    drop(permit);
                }));
            }
            // Out of file descriptors, most likely: connections that end will free some
            Err(err) => {
                logger::warn(format!("Could not accept a connection: {err}"));
                rt::sleep(100).await;
            }
        }
    }
}

/// Serve one connection to its end.
async fn connection(stream: TcpStream, peer: IpAddr, app: Rc<App>, limits: Limits, mut closed: watch::Receiver<bool>) {
    let io = TokioIo::new(Guarded { stream, write_ms: limits.write_ms, stalled: None, armed: false });
    let received_request = Cell::new(false);
    let service = service_fn(|request| {
        received_request.set(true);
        serve(Rc::clone(&app), peer, limits, request)
    });
    let mut http = http1::Builder::new();
    http.timer(TokioTimer::new()).header_read_timeout(Duration::from_millis(limits.head_ms)).max_buf_size(limits.head_bytes.max(8192));
    let serving = http.serve_connection(io, service);
    tokio::pin!(serving);
    // What ends a connection (the client went away, a time ran out) is nothing to report
    tokio::select! {
        _ = serving.as_mut() => {}
        _ = closed.wait_for(|closing| *closing) => {
            // Hyper waits for a partial first head after graceful_shutdown.
            // No handler has started on this connection, so it can be dropped.
            if received_request.get() {
                serving.as_mut().graceful_shutdown();
                drop(serving.await);
            }
        }
    }
}

/// Read one request and answer it.
async fn serve(app: Rc<App>, peer: IpAddr, limits: Limits, request: hyper::Request<Incoming>) -> Result<hyper::Response<Full<Bytes>>, Infallible> {
    let (head, body) = request.into_parts();
    let wire_limit = super::body::wire_limit(&head.headers, limits.body_bytes);
    let limit = u64::try_from(wire_limit).unwrap_or(u64::MAX);
    let read = if body.is_end_stream() {
        Ok(Bytes::new())
    } else if body.size_hint().lower() > limit {
        // The length it announces is too much already
        Err(Unread::TooLarge)
    } else {
        match rt::timeout(limits.body_ms, Limited::new(body, wire_limit).collect()).await {
            Some(Ok(collected)) => Ok(collected.to_bytes()),
            Some(Err(err)) if err.is::<LengthLimitError>() => Err(Unread::TooLarge),
            Some(Err(_)) => Err(Unread::Broken),
            None => Err(Unread::TooSlow),
        }
    };
    let request = |raw| Request::from_parts(head.method, head.uri, head.headers, peer, raw).with_body_limit(limits.body_bytes);
    let (response, close) = match read {
        Ok(raw) => (app.handle(request(raw)).await, false),
        Err(Unread::TooLarge) => (app.refuse(request(Bytes::new()), BodyError::TooLarge), true),
        Err(Unread::TooSlow) => (app.finish_failure(request(Bytes::new()), "The request took too long to arrive", 408), true),
        Err(Unread::Broken) => (app.finish_failure(request(Bytes::new()), "The request's body could not be read", 400), true),
    };
    let mut answer = hyper::Response::new(Full::new(response.body));
    *answer.status_mut() = response.status;
    *answer.headers_mut() = response.headers;
    if close {
        // Part of the request is still on its way, or will never come: nothing more can
        // be read from this connection
        answer.headers_mut().insert(CONNECTION, HeaderValue::from_static("close"));
    }
    Ok(answer)
}

/// Why a body was not read off its connection
enum Unread {
    TooLarge,
    TooSlow,
    Broken,
}

/// A connection that gives up on a client who takes nothing: a write that makes no
/// headway for `write_ms` fails, which closes the connection.
struct Guarded {
    stream: TcpStream,
    write_ms: u64,
    /// Reusable sleep timer so repeated backpressure does not reallocate on every chunk
    stalled: Option<Pin<Box<Sleep>>>,
    armed: bool,
}

impl Guarded {
    /// What a write gave, with the wait for it timed.
    fn timed<T>(&mut self, cx: &mut Context<'_>, written: Poll<io::Result<T>>) -> Poll<io::Result<T>> {
        if written.is_ready() {
            self.armed = false;
            return written;
        }
        let deadline = Instant::now() + Duration::from_millis(self.write_ms);
        let stalled = match self.stalled.as_mut() {
            Some(sleep) => {
                if !self.armed {
                    sleep.as_mut().reset(deadline);
                    self.armed = true;
                }
                sleep
            }
            None => {
                self.armed = true;
                self.stalled.insert(Box::pin(tokio::time::sleep_until(deadline)))
            }
        };
        match stalled.as_mut().poll(cx) {
            Poll::Ready(()) => Poll::Ready(Err(io::ErrorKind::TimedOut.into())),
            Poll::Pending => Poll::Pending,
        }
    }
}

impl AsyncRead for Guarded {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl AsyncWrite for Guarded {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        let written = Pin::new(&mut self.stream).poll_write(cx, buf);
        self.timed(cx, written)
    }

    fn poll_write_vectored(mut self: Pin<&mut Self>, cx: &mut Context<'_>, bufs: &[io::IoSlice<'_>]) -> Poll<io::Result<usize>> {
        let written = Pin::new(&mut self.stream).poll_write_vectored(cx, bufs);
        self.timed(cx, written)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let flushed = Pin::new(&mut self.stream).poll_flush(cx);
        self.timed(cx, flushed)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let closed = Pin::new(&mut self.stream).poll_shutdown(cx);
        self.timed(cx, closed)
    }
}

#[cfg(test)]
#[path = "server_test.rs"]
mod tests;
