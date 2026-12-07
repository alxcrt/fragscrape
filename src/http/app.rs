//! The application: its routes, what runs before them, and what every answer gets.
//!
//! A request goes through the steps of index.ts, in its order: the body is read
//! ([`super::body`]); the middleware of every prefix the path lies under runs (`app.use`);
//! the route is found and its own middleware runs; the handler answers. Whoever answers,
//! and also when nobody does (404) or something fails (the error handler), the answer gets
//! the headers the middleware left for it and the security headers ([`super::security`]),
//! loses its body for a `HEAD`, and becomes a 304 when the client holds it already.
//!
//! [`App::handle`] is all of that without a connection: a test builds a [`Request`] and
//! reads the [`Response`]. The server ([`super::server`]) does nothing more than read
//! requests off connections and write the answers back.

use std::any::Any;
use std::cell::Cell;
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll};

use futures::FutureExt;
use http::header::{ALLOW, CONTENT_LENGTH, RETRY_AFTER};
use http::{HeaderMap, HeaderValue, Method, StatusCode};
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use super::body::{self, BodyError};
use super::client::Trust;
use super::request::Request;
use super::response::{Conditions, Response};
use super::router::{Found, Route, Router};
use super::security;
use crate::api::middleware::error_handler::{error_handler, not_found_handler};
use crate::errors::{Error, ErrorKind, Result};

/// What a middleware decides: the request goes on, or it is answered here.
pub enum Flow {
    /// On to the next middleware, and then the route (`next()`)
    Next,
    /// This is the answer; nothing else runs
    Answer(Response),
}

/// What runs before a route: it may read the request, note things on it (headers for the
/// answer among them), answer it, or fail (`next(err)`).
pub type Middleware = Rc<dyn Fn(&mut Request) -> Result<Flow>>;

/// What answers a request
pub(crate) enum Handler {
    /// At once
    Now(Rc<dyn Fn(&Request) -> Result<Response>>),
    /// As a task of its own
    Task(Rc<dyn Fn(Request, Finish) -> JoinHandle<Response>>),
}

/// The application.
pub struct App {
    trust: Rc<Trust>,
    /// The middleware of whole prefixes, in the order added
    scopes: Vec<(Box<str>, Middleware)>,
    router: Router,
    running: Rc<Gauge>,
}

impl App {
    /// An application without routes. `trust` says whose word is taken for the client's
    /// address (`app.set('trust proxy', ...)`).
    pub fn new(trust: Trust) -> Self {
        Self { trust: Rc::new(trust), scopes: Vec::new(), router: Router::default(), running: Rc::default() }
    }

    /// Run `middleware` for every request whose path is `prefix` or lies under it, whether
    /// or not a route is found for it (`app.use(prefix, middleware)`). Middleware runs in
    /// the order it was added, before any route's own.
    pub fn scope(&mut self, prefix: &str, middleware: Middleware) -> &mut Self {
        self.scopes.push((prefix.trim_end_matches('/').into(), middleware));
        self
    }

    /// A route whose handler is a task of its own: it runs to its end even when the
    /// client has gone away meanwhile (`router.get(pattern, asyncHandler(handler))`, for
    /// any method).
    ///
    /// # Panics
    /// When the pattern cannot be read, or has a route for the method already.
    pub fn route<F, Fut>(&mut self, method: Method, pattern: &str, handler: F) -> &mut Route
    where
        F: Fn(Request) -> Fut + 'static,
        Fut: Future<Output = Result<Response>> + 'static,
    {
        let start = move |request: Request, finish: Finish| {
            // A handler that panics, at its start or anywhere on its way, has failed like
            // one that returned an error: its request is answered 500, with everything an
            // answer gets, and nothing else is the worse for it
            let answering = catch_unwind(AssertUnwindSafe(|| handler(request)));
            tokio::task::spawn_local(async move {
                let result = match answering {
                    Ok(answering) => AssertUnwindSafe(answering).catch_unwind().await.unwrap_or_else(|panic| Err(panicked(&*panic))),
                    Err(panic) => Err(panicked(&*panic)),
                };
                finish.done(result)
            })
        };
        self.router.add(method, pattern, Handler::Task(Rc::new(start)))
    }

    /// A route for `GET` (and `HEAD`): see [`App::route`].
    pub fn get<F, Fut>(&mut self, pattern: &str, handler: F) -> &mut Route
    where
        F: Fn(Request) -> Fut + 'static,
        Fut: Future<Output = Result<Response>> + 'static,
    {
        self.route(Method::GET, pattern, handler)
    }

    /// A route for `POST`: see [`App::route`].
    pub fn post<F, Fut>(&mut self, pattern: &str, handler: F) -> &mut Route
    where
        F: Fn(Request) -> Fut + 'static,
        Fut: Future<Output = Result<Response>> + 'static,
    {
        self.route(Method::POST, pattern, handler)
    }

    /// A route for `GET` (and `HEAD`) that answers at once, without waiting for anything:
    /// a file of the service, a redirect, a count that is at hand.
    ///
    /// # Panics
    /// When the pattern cannot be read, or has a route for `GET` already.
    pub fn get_now(&mut self, pattern: &str, handler: impl Fn(&Request) -> Result<Response> + 'static) -> &mut Route {
        self.router.add(Method::GET, pattern, Handler::Now(Rc::new(handler)))
    }

    /// Answer `request`. Everything up to the handler has run when this returns; the
    /// answer of a handler that is a task is waited for by the future, and the task goes
    /// on to its end when the future is dropped.
    pub fn handle(&self, mut request: Request) -> Answering {
        request.set_trust(Rc::clone(&self.trust));
        let head = *request.method() == Method::HEAD;
        let conditions = Conditions::of(request.method(), request.headers());
        // A panic in what runs before the handler, or in a handler that answers at once,
        // is that request's failure (500) and nobody else's
        let step = catch_unwind(AssertUnwindSafe(|| self.before(&mut request))).unwrap_or_else(|panic| Err(panicked(&*panic)));
        let finish = Finish { head, conditions, carried: request.take_answer_headers(), running: None };
        match step {
            Ok(Step::Answer(response)) => Answering::ready(finish.done(Ok(response))),
            Ok(Step::Run(Handler::Now(answer))) => {
                let answered = catch_unwind(AssertUnwindSafe(|| answer(&request))).unwrap_or_else(|panic| Err(panicked(&*panic)));
                Answering::ready(finish.done(answered))
            }
            Ok(Step::Run(Handler::Task(start))) => Answering(State::Running(start(request, Finish { running: Some(self.running.enter()), ..finish }))),
            Err(error) => Answering::ready(finish.done(Err(error))),
        }
    }

    /// Everything before the handler.
    fn before(&self, request: &mut Request) -> Result<Step<'_>> {
        if let Some(body) = body::parse(request.headers(), request.body_bytes(), request.body_limit()).map_err(refused)? {
            request.set_body(body);
        }
        for (prefix, middleware) in &self.scopes {
            if super::router::strip_prefix(request.path(), prefix).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
                && let Flow::Answer(response) = middleware(request)?
            {
                return Ok(Step::Answer(response));
            }
        }
        match self.router.find(request.method(), request.path()) {
            Found::Route(route, params) => {
                if let Some(params) = params {
                    request.set_params(params);
                }
                for middleware in &route.middleware {
                    if let Flow::Answer(response) = middleware(request)? {
                        return Ok(Step::Answer(response));
                    }
                }
                Ok(Step::Run(&route.handler))
            }
            Found::Options(allow) => Ok(Step::Answer(Response::new(StatusCode::NO_CONTENT).with(ALLOW, allow))),
            Found::WrongMethod(allow) => {
                Ok(Step::Answer(Response::failure(&format!("{} is not allowed for {}", request.method(), request.path()), 405).with(ALLOW, allow)))
            }
            Found::Malformed => Err(Error::validation(format!("Failed to decode the path {}", request.path()))),
            Found::Nowhere => Ok(Step::Answer(not_found_handler(request))),
        }
    }

    /// The answer to a request whose body could not be read off its connection.
    pub(crate) fn refuse(&self, mut request: Request, refusal: BodyError) -> Response {
        let head = *request.method() == Method::HEAD;
        Finish { head, conditions: None, carried: request.take_answer_headers(), running: None }.done(Err(refused(refusal)))
    }

    /// Finish a transport-level failure response with security headers and HEAD handling.
    pub(crate) fn finish_failure(&self, mut request: Request, error: &str, status: u16) -> Response {
        let head = *request.method() == Method::HEAD;
        Finish { head, conditions: None, carried: request.take_answer_headers(), running: None }.done(Ok(Response::failure(error, status)))
    }

    /// Wait until no handler is running: the tasks of clients that went away included.
    pub async fn idle(&self) {
        self.running.idle().await;
    }
}

/// What a body that cannot be read is answered with, in HTTP's own terms: 400 for what is
/// no JSON, 413 for a body that is too large or a form with too many fields, 415 for a
/// compression or a character set that is not read ([`BodyError::status`]), each with what
/// is wrong as its message. (The TypeScript answered all of these 500, "Internal Server
/// Error": its error handler knew only the service's own errors. A caller could not tell
/// its own mistake from a failure of the service.)
fn refused(refusal: BodyError) -> Error {
    let kind = match refusal.status() {
        413 => ErrorKind::TooLarge,
        415 => ErrorKind::UnsupportedMedia,
        _ => ErrorKind::Validation,
    };
    Error::of(kind, refusal.to_string())
}

/// What a panic in a handler is to its request: a failure that says nothing a caller
/// should read (500, "Internal Server Error"), and is logged with what the panic said.
pub(crate) fn panicked(panic: &(dyn Any + Send)) -> Error {
    let said = panic.downcast_ref::<&str>().copied().or_else(|| panic.downcast_ref::<String>().map(String::as_str)).unwrap_or("(nothing that can be read)");
    Error::new(format!("a handler panicked: {said}"))
}

/// How long a client that is told to come back later (429, 503) is asked to wait when
/// nothing knows better, in seconds.
pub const RETRY_AFTER_SECONDS: u64 = 60;

/// The whole seconds a `Retry-After` names; `None` when it names a date, or nothing.
fn seconds(value: &HeaderValue) -> Option<u64> {
    value.to_str().ok()?.parse().ok()
}

/// What comes after the middleware
enum Step<'a> {
    Answer(Response),
    Run(&'a Handler),
}

/// What an answer still needs when its handler is done, whoever that was.
pub(crate) struct Finish {
    head: bool,
    conditions: Option<Conditions>,
    /// The headers the middleware left for the answer
    carried: HeaderMap,
    running: Option<Running>,
}

impl Finish {
    /// The answer as it is sent.
    pub(crate) fn done(self, result: Result<Response>) -> Response {
        let mut response = result.unwrap_or_else(|error| error_handler(&error));
        // When both a middleware and the answer say how long to wait, the longer wait
        // stands: a client that kept to the shorter one would only be sent away again
        if let Some(carried) = self.carried.get(RETRY_AFTER).and_then(seconds)
            && response.headers.get(RETRY_AFTER).and_then(seconds).is_some_and(|own| own < carried)
        {
            response.headers.insert(RETRY_AFTER, HeaderValue::from(carried));
        }
        // What the middleware set stands unless the answer set the same header itself
        let mut current = None;
        for (name, value) in self.carried {
            if let Some(name) = name {
                let own = response.headers.contains_key(&name);
                current = Some((name, own));
            }
            if let Some((name, false)) = &current {
                response.headers.append(name.clone(), value);
            }
        }
        // "Come back later" always says when
        if matches!(response.status, StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE) && !response.headers.contains_key(RETRY_AFTER) {
            response.headers.insert(RETRY_AFTER, HeaderValue::from(RETRY_AFTER_SECONDS));
        }
        security::apply(&mut response.headers);
        if self.conditions.is_some_and(|conditions| response.status.is_success() && conditions.fresh(response.status, &response.headers)) {
            response.not_modified();
        }
        if self.head {
            // What a GET would carry is said, and not sent
            if response.status != StatusCode::NOT_MODIFIED && response.status != StatusCode::NO_CONTENT {
                response.headers.insert(CONTENT_LENGTH, HeaderValue::from(response.body.len()));
            }
            response.body = bytes::Bytes::new();
        }
        drop(self.running);
        response
    }
}

/// An answer on its way ([`App::handle`]).
pub struct Answering(State);

enum State {
    Ready(Option<Response>),
    Running(JoinHandle<Response>),
}

impl Answering {
    fn ready(response: Response) -> Self {
        Self(State::Ready(Some(response)))
    }

    /// What is answered when no answer came: the handler's task was ended from outside
    /// (a panic in a handler is caught where it runs, and answered there).
    fn failed() -> Response {
        Finish { head: false, conditions: None, carried: HeaderMap::new(), running: None }.done(Err(Error::new("a handler did not come to its end")))
    }
}

impl Future for Answering {
    type Output = Response;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Response> {
        match &mut self.0 {
            State::Ready(response) => Poll::Ready(response.take().unwrap_or_else(Self::failed)),
            State::Running(task) => Pin::new(task).poll(cx).map(|answered| answered.unwrap_or_else(|_| Self::failed())),
        }
    }
}

/// How many of something are under way, and a way to wait until none is.
#[derive(Default)]
pub(crate) struct Gauge {
    count: Cell<usize>,
    none: Notify,
}

impl Gauge {
    /// One more, until what is returned is dropped.
    pub(crate) fn enter(self: &Rc<Self>) -> Running {
        self.count.set(self.count.get() + 1);
        Running(Rc::clone(self))
    }

    pub(crate) async fn idle(&self) {
        while self.count.get() > 0 {
            self.none.notified().await;
        }
    }

    /// How many are under way.
    #[cfg(test)]
    pub(crate) fn count(&self) -> usize {
        self.count.get()
    }
}

/// One of what a [`Gauge`] counts
pub(crate) struct Running(Rc<Gauge>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.count.set(self.0.count.get() - 1);
        if self.0.count.get() == 0 {
            self.0.none.notify_waiters();
        }
    }
}

#[cfg(test)]
#[path = "app_test.rs"]
mod tests;
