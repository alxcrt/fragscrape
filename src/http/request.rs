//! A request as a route sees it.

use std::borrow::Cow;
use std::net::{IpAddr, Ipv4Addr};
use std::rc::Rc;

use bytes::Bytes;
use http::header::{AsHeaderName, CONTENT_TYPE, HOST};
use http::{HeaderMap, HeaderName, HeaderValue, Method, Uri};
use serde::Serialize;
use serde_json::{Map, Value};

use super::client::{ClientAddr, Trust};
use super::input::{Input, Query};
use crate::js;

/// How many parameters a path pattern can have
pub(crate) const MAX_PARAMS: usize = 4;

/// The parameters a path gave: where each lies in the path, by the names of the pattern
#[derive(Debug, Clone)]
pub(crate) struct Params {
    pub names: Rc<[Box<str>]>,
    pub spans: [(u16, u16); MAX_PARAMS],
}

/// A request: what was asked, by whom, and what the middleware before the route has
/// found out about it.
#[derive(Debug)]
pub struct Request {
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    peer: IpAddr,
    raw: Bytes,
    body_limit: usize,
    body: Value,
    params: Option<Params>,
    trust: Option<Rc<Trust>>,
    answer_headers: HeaderMap,
}

impl Request {
    /// A request as it came from a connection. Its body is still unread ([`Request::set_body`]).
    pub(crate) fn from_parts(method: Method, uri: Uri, headers: HeaderMap, peer: IpAddr, raw: Bytes) -> Self {
        Self {
            method,
            uri,
            headers,
            peer,
            raw,
            body_limit: super::body::BODY_LIMIT,
            body: Value::Object(Map::new()),
            params: None,
            trust: None,
            answer_headers: HeaderMap::new(),
        }
    }

    /// A request made by hand, for a test or for a call from inside the service: to
    /// `uri` (a path, with its query if any), from this machine.
    ///
    /// # Panics
    /// When `uri` is no path.
    pub fn new(method: Method, uri: &str) -> Self {
        let uri = Uri::try_from(uri).unwrap_or_else(|err| panic!("{uri:?} is no request path: {err}"));
        Self::from_parts(method, uri, HeaderMap::new(), IpAddr::V4(Ipv4Addr::LOCALHOST), Bytes::new())
    }

    /// `GET uri`, made by hand ([`Request::new`]).
    pub fn get(uri: &str) -> Self {
        Self::new(Method::GET, uri)
    }

    /// `POST uri`, made by hand ([`Request::new`]).
    pub fn post(uri: &str) -> Self {
        Self::new(Method::POST, uri)
    }

    /// With one more header, for a request made by hand.
    ///
    /// # Panics
    /// When the name or the value cannot be a header's.
    pub fn with_header(mut self, name: &str, value: &str) -> Self {
        let name = HeaderName::from_bytes(name.as_bytes()).unwrap_or_else(|err| panic!("{name:?} is no header name: {err}"));
        let value = HeaderValue::from_str(value).unwrap_or_else(|err| panic!("{value:?} is no header value: {err}"));
        self.headers.append(name, value);
        self
    }

    /// With `body` as its JSON body, for a request made by hand.
    pub fn with_json(mut self, body: &(impl Serialize + ?Sized)) -> Self {
        self.headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        self.raw = Bytes::from(js::json_bytes(body));
        self
    }

    /// With these bytes as its body, for a request made by hand. They say nothing of
    /// their kind: add a `Content-Type`.
    pub fn with_body(mut self, body: impl Into<Bytes>) -> Self {
        self.raw = body.into();
        self
    }

    /// As if it had come from `peer`, for a request made by hand.
    pub fn with_peer(mut self, peer: IpAddr) -> Self {
        self.peer = peer;
        self
    }

    /// The method (`req.method`).
    pub fn method(&self) -> &Method {
        &self.method
    }

    /// The path, without the query, as it was sent (still encoded).
    pub fn path(&self) -> &str {
        self.uri.path()
    }

    /// The path with its query (`req.originalUrl`).
    pub fn original_url(&self) -> &str {
        self.uri.path_and_query().map_or_else(|| self.uri.path(), |all| all.as_str())
    }

    /// The query (`req.query`).
    pub fn query(&self) -> Query<'_> {
        Query::new(self.uri.query().unwrap_or(""))
    }

    /// The headers (`req.headers`).
    pub fn headers(&self) -> &HeaderMap {
        &self.headers
    }

    /// The value of a header (`req.get(name)`): `None` when it was not sent, or holds
    /// what is no text.
    pub fn header(&self, name: impl AsHeaderName) -> Option<&str> {
        self.headers.get(name)?.to_str().ok()
    }

    /// The part of the path the route's pattern names `name` (`req.params.name`), decoded.
    pub fn param(&self, name: &str) -> Option<Cow<'_, str>> {
        let params = self.params.as_ref()?;
        let at = params.names.iter().position(|known| &**known == name)?;
        let (start, end) = *params.spans.get(at)?;
        let raw = self.uri.path().get(usize::from(start)..usize::from(end))?;
        Some(match js::decode_uri_component(raw) {
            Some(decoded) if raw.contains('%') => Cow::Owned(decoded),
            _ => Cow::Borrowed(raw),
        })
    }

    /// The parameters of the path, for a rule to read (`req.params`).
    pub fn params(&self) -> Input<'_> {
        Input::Params(self)
    }

    pub(crate) fn set_params(&mut self, params: Params) {
        self.params = Some(params);
    }

    /// The body (`req.body`): what a JSON body or a form holds, and an empty object when
    /// the request has neither.
    pub fn body(&self) -> &Value {
        &self.body
    }

    pub(crate) fn with_body_limit(mut self, body_limit: usize) -> Self {
        self.body_limit = body_limit;
        self
    }

    pub(crate) const fn body_limit(&self) -> usize {
        self.body_limit
    }

    /// The body as it was sent.
    pub fn body_bytes(&self) -> &Bytes {
        &self.raw
    }

    pub(crate) fn set_body(&mut self, body: Value) {
        self.body = body;
    }

    /// The address of the connection.
    pub fn peer(&self) -> IpAddr {
        self.peer
    }

    pub(crate) fn set_trust(&mut self, trust: Rc<Trust>) {
        self.trust = Some(trust);
    }

    pub(crate) fn trusts_peer(&self) -> bool {
        self.trust.as_ref().is_some_and(|trust| trust.trusts(Some(self.peer), 0))
    }

    /// The client's address (`req.ip`): the connection's, or what the trusted proxies say
    /// ([`Trust`]).
    pub fn ip(&self) -> ClientAddr<'_> {
        match &self.trust {
            Some(trust) => trust.client(self.peer, &self.headers),
            None => ClientAddr::Addr(self.peer),
        }
    }

    /// "http", or what a trusted proxy says the client used (`req.protocol`).
    pub fn protocol(&self) -> &str {
        match &self.trust {
            Some(trust) => trust.protocol(self.peer, &self.headers),
            None => "http",
        }
    }

    /// The host the request names (`req.get('host')`); empty when it names none.
    pub fn host(&self) -> &str {
        self.header(HOST).or_else(|| self.uri.authority().map(|authority| authority.as_str())).unwrap_or("")
    }

    /// Where the client reached the service: the protocol and the host
    /// ("https://fragrance.example.com").
    pub fn origin(&self) -> String {
        format!("{}://{}", self.protocol(), self.host())
    }

    /// Headers for the answer, whoever gives it: what a middleware sets before it lets
    /// the request on (`res.setHeader` before `next()`). The answer's own headers of the
    /// same name come first.
    pub fn answer_headers_mut(&mut self) -> &mut HeaderMap {
        &mut self.answer_headers
    }

    pub(crate) fn take_answer_headers(&mut self) -> HeaderMap {
        std::mem::take(&mut self.answer_headers)
    }
}
