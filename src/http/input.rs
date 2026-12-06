//! What a request carries for a route to read: the values of its JSON body, of its query
//! and of its path, under one type ([`Input`]) so one rule can check any of them.
//!
//! A query is read where it lies ([`Query`]): asking for a name scans the string, and a
//! plain `name=value` costs no memory unless it has to be decoded. Names given several
//! times or with brackets (`a=1&a=2`, `a[]=1`, `a[b]=1`) are read as Express reads them
//! (qs) in every form a caller would write on purpose; the corner cases of qs are not
//! copied (see [`Query::get`]).

use std::borrow::Cow;

use indexmap::IndexMap;
use serde_json::{Map, Value};

use super::request::Request;
use crate::js;

/// How many `name=value` pairs of a query or a form are read (qs's `parameterLimit`)
pub const PARAMETER_LIMIT: usize = 1000;
/// A list of a query longer than this, or with a place beyond it, is an object (qs's `arrayLimit`)
const ARRAY_LIMIT: usize = 20;
/// The same for a form, which may be longer than that again when it has more pairs
/// (body-parser's choice)
const FORM_ARRAY_LIMIT: usize = 100;
/// How many brackets deep a name is read (qs's `depth`)
const DEPTH: usize = 5;

/// A value as a request carries it.
#[derive(Debug, Clone)]
pub enum Input<'a> {
    /// Nothing was sent under this name (`undefined`)
    Absent,
    /// A text of the query or of the path
    Text(Cow<'a, str>),
    /// A value of a JSON body; also what a query gives under a name it has several times
    /// or with brackets
    Json(Cow<'a, Value>),
    /// The whole query (`req.query`)
    Query(Query<'a>),
    /// The parameters of the path (`req.params`)
    Params(&'a Request),
}

/// What kind of value an [`Input`] is, by JavaScript's names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Nothing was sent
    Undefined,
    /// JSON's `null`
    Null,
    /// A text
    String,
    /// A number of a JSON body
    Number,
    /// `true` or `false` of a JSON body
    Boolean,
    /// A list
    Array,
    /// An object: of a JSON body, or a whole query, or the parameters of a path
    Object,
}

impl Kind {
    /// The name, as a fault says it ("expected string, received number").
    pub const fn name(self) -> &'static str {
        match self {
            Self::Undefined => "undefined",
            Self::Null => "null",
            Self::String => "string",
            Self::Number => "number",
            Self::Boolean => "boolean",
            Self::Array => "array",
            Self::Object => "object",
        }
    }
}

impl<'a> Input<'a> {
    /// A value of a JSON body.
    pub const fn json(value: &'a Value) -> Self {
        Self::Json(Cow::Borrowed(value))
    }

    /// Whether nothing was sent (`=== undefined`).
    pub const fn is_absent(&self) -> bool {
        matches!(self, Self::Absent)
    }

    /// What kind of value this is (`typeof`, with arrays and `null` told apart).
    pub fn kind(&self) -> Kind {
        match self {
            Self::Absent => Kind::Undefined,
            Self::Text(_) => Kind::String,
            Self::Query(_) | Self::Params(_) => Kind::Object,
            Self::Json(value) => match value.as_ref() {
                Value::Null => Kind::Null,
                Value::Bool(_) => Kind::Boolean,
                Value::Number(_) => Kind::Number,
                Value::String(_) => Kind::String,
                Value::Array(_) => Kind::Array,
                Value::Object(_) => Kind::Object,
            },
        }
    }

    /// The text, when this is one.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            Self::Json(value) => value.as_str(),
            _ => None,
        }
    }

    /// The number, when this is one. A text is never a number, whatever it reads as.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Json(value) => value.as_f64(),
            _ => None,
        }
    }

    /// The elements, when this is a list.
    pub fn elements(&self) -> Option<impl ExactSizeIterator<Item = Input<'_>>> {
        match self {
            Self::Json(value) => value.as_array().map(|list| list.iter().map(Input::json)),
            _ => None,
        }
    }

    /// Whether this has fields to ask for (`typeof x === 'object'`, and neither null nor a list).
    pub fn is_object(&self) -> bool {
        self.kind() == Kind::Object
    }

    /// What the object has under `name`; nothing when this is no object.
    pub fn field(&self, name: &str) -> Input<'_> {
        match self {
            Self::Json(value) => value.as_object().and_then(|fields| fields.get(name)).map_or(Input::Absent, Input::json),
            Self::Query(query) => query.get(name),
            Self::Params(request) => request.param(name).map_or(Input::Absent, Input::Text),
            Self::Absent | Self::Text(_) => Input::Absent,
        }
    }

    /// The element of a list at `index`; nothing when there is none.
    pub fn element(&self, index: usize) -> Input<'_> {
        match self {
            Self::Json(value) => value.as_array().and_then(|list| list.get(index)).map_or(Input::Absent, Input::json),
            _ => Input::Absent,
        }
    }
}

/// A query string, read as Express reads it into `req.query`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Query<'a>(&'a str);

impl<'a> Query<'a> {
    /// `raw` is what follows the `?`, still encoded.
    pub const fn new(raw: &'a str) -> Self {
        Self(raw)
    }

    /// The query as it was sent.
    pub const fn raw(&self) -> &'a str {
        self.0
    }

    /// The pairs as they were sent, at most [`PARAMETER_LIMIT`] of them. A pair without
    /// `=` has an empty value.
    fn raw_pairs(&self) -> impl Iterator<Item = (&'a str, &'a str)> {
        self.0.split('&').take(PARAMETER_LIMIT).filter(|part| !part.is_empty()).map(|part| {
            // "a[b=c]=d" is split after the bracket, as qs does
            match part.find("]=").map(|at| at + 1).or_else(|| part.find('=')) {
                Some(at) => (&part[..at], &part[at + 1..]),
                None => (part, ""),
            }
        })
    }

    /// Every name with its value, decoded, in the order sent. A name with brackets is
    /// given as it was written.
    pub fn pairs(&self) -> impl Iterator<Item = (Cow<'a, str>, Cow<'a, str>)> {
        self.raw_pairs().map(|(key, value)| (decode(key), decode(value)))
    }

    /// The text under `name` when the query gives it once and plainly
    /// (`typeof req.query.name === 'string'`).
    pub fn text(&self, name: &str) -> Option<Cow<'a, str>> {
        match self.get(name) {
            Input::Text(text) => Some(text),
            _ => None,
        }
    }

    /// What the query gives under `name` (`req.query[name]`): a text for `name=x`; a list
    /// for `name=x&name=y`, `name[]=x` and `name[0]=x`; an object for `name[field]=x`;
    /// lists and objects inside each other for more brackets.
    ///
    /// Where qs does something a caller could not mean, this does not follow: a name that
    /// starts with a bracket (`[a]=1`) is not read, and a name given in two forms at once
    /// (`a[2]=x&a[]=y`) keeps the order sent.
    pub fn get(&self, name: &str) -> Input<'a> {
        let mut plain = None;
        let mut several = false;
        for (key, value) in self.raw_pairs() {
            let key = decode(key);
            let rest = match key.strip_prefix(name) {
                Some(rest) if rest.is_empty() || rest.starts_with('[') => rest,
                _ => continue,
            };
            if !rest.is_empty() || plain.is_some() {
                several = true;
                break;
            }
            plain = Some(value);
        }
        if !several {
            return plain.map_or(Input::Absent, |value| Input::Text(decode(value)));
        }
        let mut found = None;
        for (key, value) in self.pairs() {
            if let Some((named, chain)) = split_key(&key, ARRAY_LIMIT)
                && named == name
            {
                put(&mut found, &chain, value.into_owned());
            }
        }
        found.map_or(Input::Absent, |node| Input::Json(Cow::Owned(node.into_value(ARRAY_LIMIT))))
    }

    /// The whole query as one object (`req.query`).
    pub fn to_value(&self) -> Value {
        self.value(ARRAY_LIMIT)
    }

    /// The pairs of a form as one object (the `req.body` of `express.urlencoded({ extended: true })`).
    pub(crate) fn form(&self) -> Value {
        self.value(FORM_ARRAY_LIMIT.max(self.0.split('&').count()))
    }

    fn value(&self, array_limit: usize) -> Value {
        let mut names: IndexMap<String, Option<Node>> = IndexMap::new();
        for (key, value) in self.pairs() {
            if let Some((name, chain)) = split_key(&key, array_limit) {
                if !names.contains_key(name) {
                    names.insert(name.to_owned(), None);
                }
                if let Some(slot) = names.get_mut(name) {
                    put(slot, &chain, value.into_owned());
                }
            }
        }
        Value::Object(names.into_iter().filter_map(|(name, node)| Some((name, node?.into_value(array_limit)))).collect::<Map<_, _>>())
    }
}

/// A name or a value as it was meant: `+` is a space, `%XX` the byte. What cannot be
/// decoded stays as it was sent (but for its `+`).
fn decode(raw: &str) -> Cow<'_, str> {
    if !raw.bytes().any(|byte| byte == b'+' || byte == b'%') {
        return Cow::Borrowed(raw);
    }
    let spaced = raw.replace('+', " ");
    Cow::Owned(js::decode_uri_component(&spaced).unwrap_or(spaced))
}

/// One pair of brackets after a name
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seg<'k> {
    /// `[]`: one more of a list
    Push,
    /// `[3]`: the place in a list
    Index(usize),
    /// `[field]`
    Name(&'k str),
}

/// The name a key starts with and the brackets after it: `a[b][]` is `a`, the field `b`,
/// one more of a list. `None` for a key without a name, and for one that would reach
/// into an object's prototype.
fn split_key(key: &str, array_limit: usize) -> Option<(&str, Vec<Seg<'_>>)> {
    let Some(first) = key.find('[') else {
        return (!key.is_empty() && key != "__proto__").then(|| (key, Vec::new()));
    };
    let name = &key[..first];
    if name.is_empty() || name == "__proto__" {
        return None;
    }
    let mut chain = Vec::new();
    let mut open = Some(first);
    while let Some(start) = open {
        // Deeper than qs reads, or a bracket that never closes: the rest is one field's name
        let close = if chain.len() < DEPTH { matching_bracket(key, start) } else { None };
        let Some(close) = close else {
            chain.push(Seg::Name(&key[start..]));
            break;
        };
        let inside = &key[start + 1..close];
        chain.push(match inside.parse::<usize>() {
            _ if inside.is_empty() => Seg::Push,
            // "05" and "+5" are names; a place beyond the limit is one too
            Ok(index) if index < array_limit && index.to_string() == inside => Seg::Index(index),
            _ if inside == "__proto__" => return None,
            _ => Seg::Name(inside),
        });
        open = key[close + 1..].find('[').map(|at| close + 1 + at);
    }
    Some((name, chain))
}

/// Where the bracket that opens at `open` closes, brackets inside it counted.
fn matching_bracket(key: &str, open: usize) -> Option<usize> {
    let mut level = 0usize;
    for (at, byte) in key.bytes().enumerate().skip(open) {
        match byte {
            b'[' => level += 1,
            b']' => {
                level -= 1;
                if level == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

/// What a name has gathered so far
#[derive(Debug)]
enum Node {
    Text(String),
    /// The elements, each with the place it was given, if any
    List(Vec<(Option<usize>, Node)>),
    Fields(Fields),
}

/// The fields of an object in the order they came, found by name without a search (a
/// body may name a thousand).
#[derive(Debug, Default)]
struct Fields {
    named: IndexMap<String, Node>,
    /// No place below this one is free: what `a[]` looks from. Fields are only ever
    /// added, so the first free place never comes down
    free: usize,
}

impl Fields {
    fn of(fields: impl IntoIterator<Item = (String, Node)>) -> Self {
        Self { named: fields.into_iter().collect(), free: 0 }
    }

    /// The first place no field has, as a name.
    fn first_free(&mut self) -> String {
        loop {
            let place = self.free.to_string();
            if !self.named.contains_key(&place) {
                return place;
            }
            self.free += 1;
        }
    }
}

/// What a first pair makes under its name.
fn make(chain: &[Seg<'_>], text: String) -> Node {
    match chain.split_first() {
        None => Node::Text(text),
        Some((Seg::Push, rest)) => Node::List(vec![(None, make(rest, text))]),
        Some((Seg::Index(index), rest)) => Node::List(vec![(Some(*index), make(rest, text))]),
        Some((Seg::Name(name), rest)) => Node::Fields(Fields::of([((*name).to_owned(), make(rest, text))])),
    }
}

fn put(slot: &mut Option<Node>, chain: &[Seg<'_>], text: String) {
    match slot {
        Some(node) => put_in(node, chain, text),
        None => *slot = Some(make(chain, text)),
    }
}

/// One more pair under a name that has a value already.
fn put_in(node: &mut Node, chain: &[Seg<'_>], text: String) {
    match (&mut *node, chain.split_first()) {
        (Node::List(list), None) => list.push((None, Node::Text(text))),
        (Node::List(list), Some((Seg::Push, rest))) => list.push((None, make(rest, text))),
        (Node::List(list), Some((Seg::Index(index), rest))) => match list.iter_mut().find(|(at, _)| *at == Some(*index)) {
            Some((_, element)) => put_in(element, rest, text),
            None => list.push((Some(*index), make(rest, text))),
        },
        // A list of which a field is named is an object, its elements under their places
        (Node::List(list), Some((Seg::Name(_), _))) => {
            *node = Node::Fields(Fields::of(std::mem::take(list).into_iter().enumerate().map(|(place, (_, element))| (place.to_string(), element))));
            put_in(node, chain, text);
        }
        (Node::Fields(fields), Some((seg, rest))) => {
            let name = match seg {
                Seg::Name(name) => Cow::Borrowed(*name),
                Seg::Index(index) => Cow::Owned(index.to_string()),
                Seg::Push => Cow::Owned(fields.first_free()),
            };
            match fields.named.get_mut(&*name) {
                Some(field) => put_in(field, rest, text),
                None => {
                    fields.named.insert(name.into_owned(), make(rest, text));
                }
            }
        }
        // A text and one more of the same name, with or without brackets: a list of both
        (Node::Text(_), Some((Seg::Push | Seg::Index(_), rest))) => {
            let first = std::mem::replace(node, Node::List(Vec::new()));
            *node = Node::List(vec![(None, first), (None, make(rest, text))]);
        }
        // A text and a field of the same name, or an object and a plain value: a list of both
        (Node::Text(_), _) | (Node::Fields(_), None) => {
            let first = std::mem::replace(node, Node::List(Vec::new()));
            *node = Node::List(vec![(None, first), (None, make(chain, text))]);
        }
    }
}

impl Node {
    fn into_value(self, array_limit: usize) -> Value {
        match self {
            Self::Text(text) => Value::String(text),
            Self::List(mut list) => {
                // Places that were all given decide the order ("a[1]=x&a[0]=y")
                if list.iter().all(|(at, _)| at.is_some()) {
                    list.sort_by_key(|(at, _)| *at);
                }
                if list.len() > array_limit {
                    return Value::Object(
                        list.into_iter().enumerate().map(|(place, (_, element))| (place.to_string(), element.into_value(array_limit))).collect(),
                    );
                }
                Value::Array(list.into_iter().map(|(_, element)| element.into_value(array_limit)).collect())
            }
            Self::Fields(fields) => Value::Object(fields.named.into_iter().map(|(name, field)| (name, field.into_value(array_limit))).collect()),
        }
    }
}

#[cfg(test)]
#[path = "input_test.rs"]
mod tests;
