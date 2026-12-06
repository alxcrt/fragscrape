//! Which route a request belongs to.
//!
//! A pattern is a path whose parts between slashes are fixed (`/api/perfumes`) or name
//! what stands there: `:id` for a whole part, and several names with text between them
//! and, in brackets, the values a name may take (`/images/:id.:ext(webp|avif|png)`).
//! Fixed text matches ASCII case-insensitively and one trailing slash is optional.
//! Parameters retain the spelling sent by the client. A path without names is found in one look-up; the few patterns
//! with names are tried in the order they were added.

use std::collections::HashMap;
use std::rc::Rc;

use http::{HeaderValue, Method};

use super::app::{Handler, Middleware};
use super::request::{MAX_PARAMS, Params};
use crate::js;

/// One part of a pattern between two slashes
#[derive(Debug)]
enum Segment {
    Fixed(Box<str>),
    Named(Vec<Part>),
}

/// One piece of a part that names something
#[derive(Debug)]
enum Part {
    Text(Box<str>),
    /// A name, and the values it may take when the pattern lists them
    Param(Option<Vec<Box<str>>>),
}

#[derive(Debug)]
struct Pattern {
    segments: Vec<Segment>,
    names: Rc<[Box<str>]>,
}

impl Pattern {
    /// # Panics
    /// When the pattern cannot be read: a fault of the code that adds the route.
    fn parse(pattern: &str) -> Self {
        let Some(path) = pattern.strip_prefix('/') else { panic!("the route {pattern:?} does not start with a slash") };
        let mut names = Vec::new();
        let segments = path
            .split('/')
            .map(|segment| if segment.contains(':') { Segment::Named(Self::parts(pattern, segment, &mut names)) } else { Segment::Fixed(segment.into()) })
            .collect();
        assert!(names.len() <= MAX_PARAMS, "the route {pattern:?} names more than {MAX_PARAMS} parts");
        Self { segments, names: names.into() }
    }

    fn parts(pattern: &str, segment: &str, names: &mut Vec<Box<str>>) -> Vec<Part> {
        let mut parts = Vec::new();
        let mut rest = segment;
        while !rest.is_empty() {
            let Some(named) = rest.strip_prefix(':') else {
                let end = rest.find(':').unwrap_or(rest.len());
                parts.push(Part::Text(rest[..end].into()));
                rest = &rest[end..];
                continue;
            };
            let end = named.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(named.len());
            assert!(end > 0, "the route {pattern:?} has a colon without a name");
            names.push(named[..end].into());
            rest = &named[end..];
            let mut options = None;
            if let Some(listed) = rest.strip_prefix('(') {
                let Some(close) = listed.find(')') else { panic!("the route {pattern:?} has a bracket that does not close") };
                options = Some(listed[..close].split('|').map(Into::into).collect());
                rest = &listed[close + 1..];
            }
            parts.push(Part::Param(options));
        }
        parts
    }

    /// Where the named parts lie in `path`, when it fits the pattern.
    fn spans(&self, path: &str) -> Option<[(u16, u16); MAX_PARAMS]> {
        let mut spans = [(0, 0); MAX_PARAMS];
        let mut named = 0;
        let mut segments = self.segments.iter();
        let mut at = 1;
        for piece in path.get(1..)?.split('/') {
            match segments.next()? {
                Segment::Fixed(text) => {
                    if !text.eq_ignore_ascii_case(piece) {
                        return None;
                    }
                }
                Segment::Named(parts) => {
                    if !fit(parts, piece, at, &mut spans[named..]) {
                        return None;
                    }
                    named += parts.iter().filter(|part| matches!(part, Part::Param(_))).count();
                }
            }
            at += piece.len() + 1;
        }
        segments.next().is_none().then_some(spans)
    }
}

/// Whether `text`, which starts at `at` in the path, is made of `parts`; the places of the
/// named ones are written into `spans`. A name takes as little as will do, as the
/// `[^/]+?` of Express's patterns.
fn fit(parts: &[Part], text: &str, at: usize, spans: &mut [(u16, u16)]) -> bool {
    let span = |from: usize, to: usize| Some((u16::try_from(from).ok()?, u16::try_from(to).ok()?));
    match parts.split_first() {
        None => text.is_empty(),
        Some((Part::Text(fixed), rest)) => strip_prefix(text, fixed).is_some_and(|after| fit(rest, after, at + fixed.len(), spans)),
        Some((Part::Param(options), rest)) => {
            let Some((here, later)) = spans.split_first_mut() else { return false };
            let mut take = |length: usize| match span(at, at + length) {
                Some(found) => {
                    *here = found;
                    fit(rest, &text[length..], at + length, later)
                }
                None => false,
            };
            match options {
                Some(options) => options.iter().any(|option| strip_prefix(text, option).is_some() && take(option.len())),
                None if rest.is_empty() => !text.is_empty() && take(text.len()),
                None => (1..=text.len()).filter(|end| text.is_char_boundary(*end)).any(take),
            }
        }
    }
}

/// Remove a fixed path prefix without changing the rest of the URI.
pub(crate) fn strip_prefix<'a>(path: &'a str, prefix: &str) -> Option<&'a str> {
    let (fixed, rest) = path.split_at_checked(prefix.len())?;
    fixed.eq_ignore_ascii_case(prefix).then_some(rest)
}

/// A route: what answers, and what runs before it.
pub struct Route {
    pub(crate) handler: Handler,
    pub(crate) middleware: Vec<Middleware>,
}

impl Route {
    /// With `middleware` before the route, after those already there (the functions
    /// between the path and the handler of `router.get(path, a, b, handler)`).
    pub fn with(&mut self, middleware: Middleware) -> &mut Self {
        self.middleware.push(middleware);
        self
    }
}

/// The routes of one path, by method
struct Place {
    text: Box<str>,
    pattern: Pattern,
    routes: Vec<(Method, Route)>,
}

/// What a request's method and path lead to
pub(crate) enum Found<'r> {
    Route(&'r Route, Option<Params>),
    /// `OPTIONS` to a path that has routes: the methods it takes
    Options(HeaderValue),
    /// The path has routes, but none for this method: the methods it takes
    WrongMethod(HeaderValue),
    /// A named part of the path is not properly encoded ("%zz")
    Malformed,
    Nowhere,
}

#[derive(Default)]
pub(crate) struct Router {
    places: Vec<Place>,
    /// The places whose paths have no names, by path
    fixed: HashMap<Box<str>, usize>,
    /// The other places, in the order added
    named: Vec<usize>,
}

impl Router {
    /// # Panics
    /// When the pattern cannot be read, or has a route for the method already.
    pub(crate) fn add(&mut self, method: Method, pattern: &str, handler: Handler) -> &mut Route {
        let at = match self.places.iter().position(|place| place.text.eq_ignore_ascii_case(pattern)) {
            Some(at) => at,
            None => {
                let parsed = Pattern::parse(pattern);
                let at = self.places.len();
                if parsed.names.is_empty() {
                    self.fixed.insert(pattern.to_ascii_lowercase().into(), at);
                } else {
                    self.named.push(at);
                }
                self.places.push(Place { text: pattern.into(), pattern: parsed, routes: Vec::new() });
                at
            }
        };
        let routes = &mut self.places[at].routes;
        assert!(routes.iter().all(|(known, _)| *known != method), "{method} {pattern} has a route already");
        routes.push((method, Route { handler, middleware: Vec::new() }));
        let last = routes.len() - 1;
        &mut routes[last].1
    }

    pub(crate) fn find(&self, method: &Method, path: &str) -> Found<'_> {
        // One slash at the end is overlooked
        let path = match path.strip_suffix('/') {
            Some(shorter) if !shorter.is_empty() => shorter,
            _ => path,
        };
        let fixed = self
            .fixed
            .get(path)
            .or_else(|| path.bytes().any(|byte| byte.is_ascii_uppercase()).then(|| self.fixed.get(path.to_ascii_lowercase().as_str())).flatten());
        let (place, spans) = match fixed {
            Some(at) => (&self.places[*at], None),
            None => match self.named.iter().find_map(|at| self.places[*at].pattern.spans(path).map(|spans| (&self.places[*at], spans))) {
                Some((place, spans)) => (place, Some(spans)),
                None => return Found::Nowhere,
            },
        };
        let route = |wanted: &Method| place.routes.iter().find(|(known, _)| known == wanted).map(|(_, route)| route);
        // A route for GET answers HEAD too (without the body)
        let Some(route) = route(method).or_else(|| if method == Method::HEAD { route(&Method::GET) } else { None }) else {
            let allow = place.allow();
            return if method == Method::OPTIONS { Found::Options(allow) } else { Found::WrongMethod(allow) };
        };
        let Some(spans) = spans else { return Found::Route(route, None) };
        let names = &place.pattern.names;
        let encoded_wrongly = |(from, to): &(u16, u16)| {
            let part = path.get(usize::from(*from)..usize::from(*to)).unwrap_or("");
            part.contains('%') && js::decode_uri_component(part).is_none()
        };
        if spans.iter().take(names.len()).any(encoded_wrongly) {
            return Found::Malformed;
        }
        Found::Route(route, Some(Params { names: Rc::clone(names), spans }))
    }
}

impl Place {
    /// The methods the path takes, as an `Allow` header lists them.
    fn allow(&self) -> HeaderValue {
        let mut methods: Vec<&str> = Vec::new();
        for (method, _) in &self.routes {
            methods.push(method.as_str());
            if method == Method::GET && self.routes.iter().all(|(other, _)| other != Method::HEAD) {
                methods.push("HEAD");
            }
        }
        if !methods.contains(&"OPTIONS") {
            methods.push("OPTIONS");
        }
        HeaderValue::from_str(&methods.join(", ")).unwrap_or(HeaderValue::from_static("OPTIONS"))
    }
}

#[cfg(test)]
#[path = "router_test.rs"]
mod tests;
