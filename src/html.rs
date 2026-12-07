//! Reading HTML: a parsed page and the few jQuery-like questions the readers ask of it.
//!
//! This is the one way the service reads HTML. The readers were written against cheerio
//! (parse5 underneath), and everything here answers as cheerio answers:
//!
//! - [`Document::parse`] builds the tree browsers build (html5ever follows the same
//!   algorithm as parse5), once; every question after that reads the finished tree.
//! - [`Selector`] is a CSS selector compiled once ([`selector!`] keeps one per place of
//!   use) and matched by css-select's rules, which differ from a browser's in small ways
//!   the readers may lean on without knowing: `.find` lets the first part of a selector be
//!   the element searched from, a class is delimited by any JavaScript white space, the
//!   values of a few attributes (`type`, `rel`, `lang`, ...) compare without regard to case.
//! - [`Selection`] is a cheerio object (an ordered list of nodes with cheerio's methods)
//!   and [`Node`] one node of it (`el` in an `each` callback, or `$(el)`: it has the same
//!   methods where they make sense for one node).
//! - [`open_tags`] reads a page as a stream of start tags without building anything, as
//!   htmlparser2's `Parser` does, for the listings that are tens of megabytes.
//!
//! The tree is laid out in document order: a node's descendants are the nodes right after
//! it, and all text stands in one buffer in the same order. So the text of any element is
//! a slice of that buffer, handed out without copying, and a search below an element is a
//! walk over a contiguous run of nodes.
//!
//! Nothing here changes a document. Where the TypeScript cloned a node and removed parts
//! of the copy before reading its text, ask for [`Node::text_without`].

mod build;
mod css;
mod serialize;
mod tags;

use std::borrow::Cow;
use std::ops::{Bound, RangeBounds};

use html5ever::LocalName;

pub use css::{Selector, SelectorError};
pub use tags::{OpenTag, open_tags, open_tags_while};

/// A [`Selector`] compiled the first time it is used and kept for the life of the
/// process: `doc.select(selector!(".notes_list"))`.
///
/// Panics at that first use when the text is no selector this module reads; every place
/// of use is a constant, so a test that reaches it proves it.
#[macro_export]
macro_rules! selector {
    ($css:expr) => {{
        static SELECTOR: ::std::sync::LazyLock<$crate::html::Selector> = ::std::sync::LazyLock::new(|| $crate::html::Selector::new($css));
        &*SELECTOR
    }};
}
pub use selector;

/// "No node", where a node's number is expected.
const NONE: u32 = u32::MAX;

/// What a node is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The document itself (cheerio: `root`)
    Document,
    /// The contents of a `<template>`, a document of their own inside it (cheerio: `root`)
    Fragment,
    /// An element (cheerio: `tag`, `script`, `style`)
    Element,
    /// Text (cheerio: `text`)
    Text,
    /// A comment (cheerio: `comment`)
    Comment,
    /// `<!DOCTYPE ...>` (cheerio: `directive`)
    Doctype,
}

/// The namespace of an element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ns {
    Html,
    Svg,
    MathMl,
    Other,
}

/// The namespace an attribute of an SVG or MathML element was moved to (`xlink:href`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AttrNs {
    None,
    Xlink,
    Xml,
    Xmlns,
}

#[derive(Debug, Clone)]
struct NodeData {
    kind: Kind,
    ns: Ns,
    /// Conservative Bloom filter of attribute names present on this element (uses existing padding)
    attr_bits: u16,
    /// Conservative Bloom filter of ASCII class tokens present on this element (uses existing padding)
    class_bits: u32,
    parent: u32,
    /// The sibling before this node
    prev: u32,
    /// One past the last node below this one
    end: u32,
    /// How much text stands before this node in the document
    text_at: u32,
    /// An element's tag name
    name: LocalName,
    /// An element's attributes (in `attrs`); a comment's or doctype's words (in `values`)
    range: (u32, u32),
}

const _: () = assert!(std::mem::size_of::<NodeData>() == 40);

#[inline]
pub(super) fn attr_bit(name: &str) -> u16 {
    let mut h: u32 = 2_166_136_261;
    for &b in name.as_bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(16_777_619);
    }
    1u16 << ((h ^ (h >> 16)) & 15)
}

#[inline]
pub(super) fn class_bit(word: &[u8]) -> u32 {
    let mut h: u32 = 2_166_136_261;
    for &b in word {
        h ^= u32::from(b);
        h = h.wrapping_mul(16_777_619);
    }
    1u32 << ((h ^ (h >> 16)) & 31)
}

#[derive(Debug, Clone)]
struct AttrData {
    name: LocalName,
    ns: AttrNs,
    /// Where the value stands in `values`
    value: (u32, u32),
}

/// A parsed page: `$` after `cheerio.load(html)`.
#[derive(Debug, Clone)]
pub struct Document {
    /// Every node, in document order; the first is the document itself
    nodes: Vec<NodeData>,
    /// Every attribute; an element's own are together
    attrs: Vec<AttrData>,
    /// The data of every text node, in document order
    text: String,
    /// Attribute values, comments, doctype names
    values: String,
    /// Whether there is a `<template>` (selectors do not see across its edge)
    fragments: bool,
}

impl Document {
    /// `cheerio.load(html)`: the page as a browser would build it, `<html>`, `<head>` and
    /// `<body>` made up where the text has none.
    pub fn parse(html: &str) -> Self {
        build::document(html)
    }

    /// `cheerio.load(html, null, false)`: the nodes the text stands for, nothing made up
    /// around them.
    pub fn parse_fragment(html: &str) -> Self {
        build::fragment(html)
    }

    /// `$.root()`: the document itself, whose children are the doctype and `<html>`.
    pub fn root(&self) -> Node<'_> {
        Node { doc: self, id: 0 }
    }

    /// `$(selector)`: every element that matches, in document order.
    pub fn select(&self, selector: &Selector) -> Selection<'_> {
        Selection { doc: self, ids: find(self, &[0], selector, usize::MAX) }
    }

    /// `$(selector).first()`, without looking further than the first match.
    pub fn select_first(&self, selector: &Selector) -> Selection<'_> {
        Selection { doc: self, ids: find(self, &[0], selector, 1) }
    }

    /// `$.text()`: all text of the page, scripts and styles included.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// `$.html()`: the page written out again.
    pub fn html(&self) -> String {
        serialize::inner(self, 0)
    }

    fn node(&self, id: u32) -> &NodeData {
        &self.nodes[id as usize]
    }

    fn is_element(&self, id: u32) -> bool {
        self.nodes[id as usize].kind == Kind::Element
    }

    /// The parent, when it is an element.
    fn parent_element(&self, id: u32) -> u32 {
        let parent = self.nodes[id as usize].parent;
        if parent != NONE && self.is_element(parent) { parent } else { NONE }
    }

    fn first_child(&self, id: u32) -> u32 {
        if id + 1 < self.nodes[id as usize].end { id + 1 } else { NONE }
    }

    /// The nodes directly inside the node `id`.
    fn child_ids(&self, id: u32) -> impl Iterator<Item = u32> + '_ {
        let first = self.first_child(id);
        std::iter::successors((first != NONE).then_some(first), move |&at| {
            let next = self.next_sibling(at);
            (next != NONE).then_some(next)
        })
    }

    fn next_sibling(&self, id: u32) -> u32 {
        let node = &self.nodes[id as usize];
        if node.parent != NONE && node.end < self.nodes[node.parent as usize].end { node.end } else { NONE }
    }

    fn prev_element(&self, id: u32) -> u32 {
        let mut at = self.nodes[id as usize].prev;
        while at != NONE && !self.is_element(at) {
            at = self.nodes[at as usize].prev;
        }
        at
    }

    fn next_element(&self, id: u32) -> u32 {
        let mut at = self.next_sibling(id);
        while at != NONE && !self.is_element(at) {
            at = self.next_sibling(at);
        }
        at
    }

    /// How much text stands before the node numbered `id` (which may be one past the last).
    fn text_at(&self, id: u32) -> usize {
        self.nodes.get(id as usize).map_or(self.text.len(), |node| node.text_at as usize)
    }

    /// The text of a node and everything below it: `textContent`.
    fn text_of(&self, id: u32) -> &str {
        let node = &self.nodes[id as usize];
        &self.text[node.text_at as usize..self.text_at(node.end)]
    }

    fn attrs_of(&self, id: u32) -> &[AttrData] {
        let node = &self.nodes[id as usize];
        if node.kind == Kind::Element { &self.attrs[node.range.0 as usize..node.range.1 as usize] } else { &[] }
    }

    fn value(&self, range: (u32, u32)) -> &str {
        &self.values[range.0 as usize..range.1 as usize]
    }

    /// An attribute's value as written (entities decoded).
    fn attribute(&self, id: u32, name: &str) -> Option<&str> {
        self.attrs_of(id).iter().find(|attr| &*attr.name == name).map(|attr| self.value(attr.value))
    }

    /// The same, for a name already made into the form the tree keeps names in.
    fn attribute_named(&self, id: u32, name: &LocalName) -> Option<&str> {
        self.attrs_of(id).iter().find(|attr| attr.name == *name).map(|attr| self.value(attr.value))
    }
}

/// The names for which cheerio's `.attr()` answers the name itself, whatever the value.
const BOOLEAN_ATTRIBUTES: [&str; 15] = [
    "autofocus",
    "autoplay",
    "async",
    "checked",
    "controls",
    "defer",
    "disabled",
    "hidden",
    "loop",
    "multiple",
    "open",
    "readonly",
    "required",
    "scoped",
    "selected",
];

/// One node of a [`Document`]: `el` in a cheerio callback, and `$(el)`.
#[derive(Debug, Clone, Copy)]
pub struct Node<'a> {
    doc: &'a Document,
    id: u32,
}

/// The same node of the same document (`a === b` on cheerio's nodes).
impl PartialEq for Node<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id && std::ptr::eq(self.doc, other.doc)
    }
}

impl Eq for Node<'_> {}

impl<'a> Node<'a> {
    fn at(self, id: u32) -> Option<Self> {
        (id != NONE).then_some(Self { doc: self.doc, id })
    }

    /// What the node is: `el.type`.
    pub fn kind(self) -> Kind {
        self.doc.node(self.id).kind
    }

    pub fn is_element(self) -> bool {
        self.kind() == Kind::Element
    }

    /// `el.type === 'text'`
    pub fn is_text(self) -> bool {
        self.kind() == Kind::Text
    }

    pub fn is_comment(self) -> bool {
        self.kind() == Kind::Comment
    }

    /// `el.name`: an element's tag name, in lower case for HTML elements; empty for any
    /// other node.
    pub fn name(self) -> &'a str {
        let node = self.doc.node(self.id);
        if node.kind == Kind::Element { &node.name } else { "" }
    }

    /// `el.data`: the words of a text node, a comment or a doctype's name; empty for any
    /// other node.
    pub fn data(self) -> &'a str {
        let node = self.doc.node(self.id);
        match node.kind {
            Kind::Text => self.doc.text_of(self.id),
            Kind::Comment | Kind::Doctype => self.doc.value(node.range),
            _ => "",
        }
    }

    /// `$(el).text()`: the text of the node and of everything below it, as written (no
    /// white space touched), the contents of scripts and styles included, comments not.
    /// A slice of the document: nothing is copied.
    pub fn text(self) -> &'a str {
        self.doc.text_of(self.id)
    }

    /// `$(el).clone()`, then `.find(removed).remove()` on the copy, then its `.text()`:
    /// the text without what stands in the elements below this one that match `removed`.
    ///
    /// As on a copy, the selector sees nothing above this node.
    pub fn text_without(self, removed: &Selector) -> Cow<'a, str> {
        let doc = self.doc;
        let node = doc.node(self.id);
        let (from, to) = (node.text_at as usize, doc.text_at(node.end));
        let scope = css::Scope { contexts: None, top: self.id };
        let mut out: Option<String> = None;
        let mut kept_from = from;
        let mut id = self.id + 1;
        while id < node.end {
            let at = doc.node(id);
            if at.kind == Kind::Fragment && at.parent == self.id {
                // A copied template's contents are no children to search from
                break;
            }
            if at.kind == Kind::Element && removed.matches(doc, id, &scope) {
                let out = out.get_or_insert_with(|| String::with_capacity(to - from));
                out.push_str(&doc.text[kept_from..at.text_at as usize]);
                kept_from = doc.text_at(at.end);
                id = at.end;
            } else {
                id += 1;
            }
        }
        match out {
            Some(mut out) => {
                out.push_str(&doc.text[kept_from..to]);
                Cow::Owned(out)
            }
            None => Cow::Borrowed(&doc.text[from..to]),
        }
    }

    /// `$(el).attr(name)`, with cheerio's own rules: the value as written (entities
    /// decoded); for a boolean attribute that is there (`hidden`, `checked`, ...) its name;
    /// for an `<option>` without a `value` its text; for a checkbox or radio button without
    /// one, "on". `None` when there is no such attribute, or the node is no element.
    pub fn attr(self, name: &str) -> Option<&'a str> {
        let doc = self.doc;
        let node = doc.node(self.id);
        if node.kind != Kind::Element {
            return None;
        }
        if let Some(attr) = doc.attrs_of(self.id).iter().find(|attr| &*attr.name == name) {
            return Some(if BOOLEAN_ATTRIBUTES.contains(&name) { &attr.name } else { doc.value(attr.value) });
        }
        if name == "value" {
            if &*node.name == "option" {
                return Some(doc.text_of(self.id));
            }
            if &*node.name == "input" && matches!(doc.attribute(self.id, "type"), Some("radio" | "checkbox")) {
                return Some("on");
            }
        }
        None
    }

    /// `el.attribs`: every attribute as written, in cheerio's order.
    pub fn attrs(self) -> impl Iterator<Item = (&'a str, &'a str)> {
        let doc = self.doc;
        doc.attrs_of(self.id).iter().map(move |attr| (&*attr.name, doc.value(attr.value)))
    }

    /// `$(el).hasClass(class)`
    pub fn has_class(self, class: &str) -> bool {
        !class.is_empty() && self.doc.attribute(self.id, "class").is_some_and(|classes| css::has_word(classes, class))
    }

    /// `$(el).html()`: what stands inside the node, written out as parse5 writes it.
    /// `None` for a node that can hold nothing (text, a comment, the doctype).
    pub fn html(self) -> Option<String> {
        matches!(self.kind(), Kind::Element | Kind::Document | Kind::Fragment).then(|| serialize::inner(self.doc, self.id))
    }

    /// `$.html(el)`: the node itself written out.
    pub fn outer_html(self) -> String {
        serialize::outer(self.doc, self.id)
    }

    /// `$(el).parent()`: the element this node is in. The document is nobody's parent
    /// here, as in cheerio, nor is a template the parent of its contents.
    pub fn parent(self) -> Option<Self> {
        self.at(self.doc.parent_element(self.id))
    }

    /// `$(el).parents()`: the elements this node is in, the nearest first.
    pub fn parents(self) -> impl Iterator<Item = Self> {
        std::iter::successors(self.parent(), |node| node.parent())
    }

    /// `$(el).closest(selector)`: the node itself or the nearest element it is in that
    /// matches.
    pub fn closest(self, selector: &Selector) -> Option<Self> {
        // Text and comments start from the element they are in
        let start = if matches!(self.kind(), Kind::Element | Kind::Document | Kind::Fragment) { Some(self) } else { self.at(self.doc.node(self.id).parent) };
        std::iter::successors(start.filter(|node| node.is_element()), |node| node.parent()).find(|node| node.is(selector))
    }

    /// `$(el).contents()`: the nodes directly inside, text and comments too.
    pub fn contents(self) -> impl Iterator<Item = Self> {
        let doc = self.doc;
        std::iter::successors(self.at(doc.first_child(self.id)), move |node| node.at(doc.next_sibling(node.id)))
    }

    /// `$(el).children()`: the elements directly inside.
    pub fn children(self) -> impl Iterator<Item = Self> {
        self.contents().filter(|node| node.is_element())
    }

    /// `$(el).next()`: the element after this node under the same parent.
    pub fn next(self) -> Option<Self> {
        self.at(self.doc.next_element(self.id))
    }

    /// `$(el).prev()`: the element before this node under the same parent.
    pub fn prev(self) -> Option<Self> {
        self.at(self.doc.prev_element(self.id))
    }

    /// `$(el).nextAll()`: the elements after this node under the same parent.
    pub fn next_all(self) -> impl Iterator<Item = Self> {
        std::iter::successors(self.next(), |node| node.next())
    }

    /// `$(el).prevAll()`: the elements before this node under the same parent, the nearest
    /// first.
    pub fn prev_all(self) -> impl Iterator<Item = Self> {
        std::iter::successors(self.prev(), |node| node.prev())
    }

    /// `$(el).siblings()`: the other elements under the same parent, in document order.
    pub fn siblings(self) -> impl Iterator<Item = Self> {
        let parent = self.doc.node(self.id).parent;
        let first = if parent == NONE { None } else { self.at(self.doc.first_child(parent)) };
        let doc = self.doc;
        std::iter::successors(first, move |node| node.at(doc.next_sibling(node.id))).filter(move |node| node.is_element() && *node != self)
    }

    /// `$(el).find('*')` as an iterator: every element below this node, in document order.
    pub fn descendants(self) -> impl Iterator<Item = Self> {
        let doc = self.doc;
        let end = doc.node(self.id).end;
        // A template's contents are not below it for `.find`, as its children are no elements
        let start = if doc.first_child(self.id) != NONE && doc.node(self.id + 1).kind == Kind::Fragment && self.is_element() { end } else { self.id + 1 };
        (start..end).filter(move |&id| doc.is_element(id)).map(move |id| Self { doc, id })
    }

    /// `$(el).find(selector)`: the elements below this node that match, in document order.
    pub fn find(self, selector: &Selector) -> Selection<'a> {
        Selection { doc: self.doc, ids: find(self.doc, &[self.id], selector, usize::MAX) }
    }

    /// `$(el).find(selector).first()`, without looking further than the first match.
    pub fn find_first(self, selector: &Selector) -> Selection<'a> {
        Selection { doc: self.doc, ids: find(self.doc, &[self.id], selector, 1) }
    }

    /// `$(el).is(selector)`: whether the node is an element that matches.
    pub fn is(self, selector: &Selector) -> bool {
        self.is_element() && selector.matches(self.doc, self.id, &css::Scope::NONE)
    }

    /// `$(el).has(selector).length > 0`: whether an element below this one matches.
    pub fn has(self, selector: &Selector) -> bool {
        self.is_element() && css::has(self.doc, self.id, selector, NONE)
    }

    /// `$(el)`: the node as a selection of one.
    pub fn selection(self) -> Selection<'a> {
        Selection { doc: self.doc, ids: Ids::One(self.id) }
    }
}

/// The nodes of a [`Selection`]: most hold none or one, which need no list.
#[derive(Debug, Clone)]
enum Ids {
    Empty,
    One(u32),
    Many(Vec<u32>),
}

impl Ids {
    fn as_slice(&self) -> &[u32] {
        match self {
            Self::Empty => &[],
            Self::One(id) => std::slice::from_ref(id),
            Self::Many(ids) => ids,
        }
    }

    #[inline]
    fn len(&self) -> usize {
        match self {
            Self::Empty => 0,
            Self::One(_) => 1,
            Self::Many(ids) => ids.len(),
        }
    }

    #[inline]
    fn push(&mut self, id: u32) {
        match self {
            Self::Empty => *self = Self::One(id),
            Self::One(first) => *self = Self::Many(vec![*first, id]),
            Self::Many(ids) => ids.push(id),
        }
    }

    fn from_slice(slice: &[u32]) -> Self {
        match slice {
            [] => Self::Empty,
            [id] => Self::One(*id),
            _ => Self::Many(slice.to_vec()),
        }
    }
}

impl FromIterator<u32> for Ids {
    fn from_iter<I: IntoIterator<Item = u32>>(iter: I) -> Self {
        let mut ids = Self::Empty;
        for id in iter {
            ids.push(id);
        }
        ids
    }
}

impl From<Vec<u32>> for Ids {
    fn from(ids: Vec<u32>) -> Self {
        match ids.as_slice() {
            [] => Self::Empty,
            [id] => Self::One(*id),
            _ => Self::Many(ids),
        }
    }
}

impl From<Option<u32>> for Ids {
    fn from(id: Option<u32>) -> Self {
        id.map_or(Self::Empty, Self::One)
    }
}

/// An ordered list of nodes of one [`Document`] with cheerio's methods: what `$(...)` and
/// every traversal give.
#[derive(Debug, Clone)]
pub struct Selection<'a> {
    doc: &'a Document,
    ids: Ids,
}

impl<'a> Selection<'a> {
    fn ids(&self) -> &[u32] {
        self.ids.as_slice()
    }

    fn of(&self, ids: Vec<u32>) -> Self {
        Self { doc: self.doc, ids: Ids::from(ids) }
    }

    fn of_ids(&self, ids: Ids) -> Self {
        Self { doc: self.doc, ids }
    }

    /// The nodes of every member, by `each`, one list after the other; without repeats
    /// when there are several members (cheerio's `_removeDuplicates`).
    fn gather<I: Iterator<Item = Node<'a>>>(&self, each: impl Fn(Node<'a>) -> I) -> Ids {
        let mut out = Ids::Empty;
        for node in self.iter() {
            for found in each(node) {
                out.push(found.id);
            }
        }
        if self.len() > 1
            && let Ids::Many(ids) = &mut out
        {
            unique(ids);
            if ids.len() == 1 {
                return Ids::One(ids[0]);
            }
        }
        out
    }

    /// `.length`
    pub fn len(&self) -> usize {
        self.ids().len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids().is_empty()
    }

    /// `.each(...)`, `.map(...)`, `.toArray()`, `.get()`: the nodes in order. (cheerio's
    /// `.map` drops `null` and `undefined` results and flattens arrays: a port that leans
    /// on that says so with `filter_map` or `flat_map`.)
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = Node<'a>> + ExactSizeIterator + '_ {
        let doc = self.doc;
        self.ids().iter().map(move |&id| Node { doc, id })
    }

    /// `[i]`, `.get(i)`: the node at a place, `None` past the end.
    pub fn get(&self, index: usize) -> Option<Node<'a>> {
        self.ids().get(index).map(|&id| Node { doc: self.doc, id })
    }

    /// `.first()`
    pub fn first(&self) -> Self {
        Self { doc: self.doc, ids: Ids::from(self.ids().first().copied()) }
    }

    /// `.last()`
    pub fn last(&self) -> Self {
        Self { doc: self.doc, ids: Ids::from(self.ids().last().copied()) }
    }

    /// `.eq(i)`: the member at a place, counted from the end when negative; empty when
    /// there is none.
    pub fn eq(&self, index: isize) -> Self {
        let at = if index < 0 { self.len().checked_sub(index.unsigned_abs()) } else { Some(index.unsigned_abs()) };
        Self { doc: self.doc, ids: Ids::from(at.and_then(|at| self.ids().get(at).copied())) }
    }

    /// `.slice(start, end)` for places counted from the start: `.slice(0, 100)` is
    /// `slice(..100)`.
    pub fn slice(&self, range: impl RangeBounds<usize>) -> Self {
        let len = self.len();
        let start = match range.start_bound() {
            Bound::Included(&start) => start,
            Bound::Excluded(&start) => start.saturating_add(1),
            Bound::Unbounded => 0,
        }
        .min(len);
        let end = match range.end_bound() {
            Bound::Included(&end) => end.saturating_add(1),
            Bound::Excluded(&end) => end,
            Bound::Unbounded => len,
        }
        .clamp(start, len);
        self.of_ids(Ids::from_slice(&self.ids()[start..end]))
    }

    /// `.text()`: the text of every member, one after the other (a member inside another
    /// is read twice, as in cheerio). Borrowed from the document unless there are several
    /// members.
    pub fn text(&self) -> Cow<'a, str> {
        match self.ids() {
            [] => Cow::Borrowed(""),
            [id] => Cow::Borrowed(self.doc.text_of(*id)),
            ids => Cow::Owned(ids.iter().map(|&id| self.doc.text_of(id)).collect()),
        }
    }

    /// `.clone()`, `.find(removed).remove()` on the copy, then `.text()`: see
    /// [`Node::text_without`]. Each member is copied by itself.
    pub fn text_without(&self, removed: &Selector) -> Cow<'a, str> {
        match self.ids() {
            [] => Cow::Borrowed(""),
            [id] => Node { doc: self.doc, id: *id }.text_without(removed),
            _ => Cow::Owned(self.iter().map(|node| node.text_without(removed)).collect()),
        }
    }

    /// `.attr(name)`: the attribute of the first member (see [`Node::attr`]).
    pub fn attr(&self, name: &str) -> Option<&'a str> {
        self.get(0).and_then(|node| node.attr(name))
    }

    /// `.hasClass(class)`: whether any member has the class.
    pub fn has_class(&self, class: &str) -> bool {
        self.iter().any(|node| node.has_class(class))
    }

    /// `.html()`: what stands inside the first member; `None` when there is none.
    pub fn html(&self) -> Option<String> {
        self.get(0).and_then(Node::html)
    }

    /// `.toString()`, `$.html(selection)`: the members written out, one after the other.
    pub fn outer_html(&self) -> String {
        self.iter().map(Node::outer_html).collect()
    }

    /// `.find(selector)`: the elements below any member that match, in document order.
    pub fn find(&self, selector: &Selector) -> Self {
        self.of_ids(find(self.doc, self.ids(), selector, usize::MAX))
    }

    /// `.find(selector).first()`, without looking further than the first match.
    pub fn find_first(&self, selector: &Selector) -> Self {
        self.of_ids(find(self.doc, self.ids(), selector, 1))
    }

    /// `.children()`: the elements directly inside the members. `.children(selector)` is
    /// `.children().filter(selector)`.
    pub fn children(&self) -> Self {
        self.of_ids(self.gather(Node::children))
    }

    /// `.contents()`: the nodes directly inside the members, text and comments too.
    pub fn contents(&self) -> Self {
        let mut out = Ids::Empty;
        for node in self.iter() {
            for child in node.contents() {
                out.push(child.id);
            }
        }
        self.of_ids(out)
    }

    /// `.parent()`: the element each member is in. `.parent(selector)` is
    /// `.parent().filter(selector)`.
    pub fn parent(&self) -> Self {
        self.of_ids(self.gather(|node| node.parent().into_iter()))
    }

    /// `.parents()`: the elements the members are in; for one member the nearest first,
    /// for several from the end of the document backwards, each once. `.parents(selector)`
    /// is `.parents().filter(selector)`.
    pub fn parents(&self) -> Self {
        let mut out: Vec<u32> = Vec::new();
        for node in self.iter() {
            out.extend(node.parents().map(|parent| parent.id));
        }
        if self.len() > 1 && out.len() > 1 {
            out.sort_unstable();
            out.dedup();
            out.reverse();
        }
        self.of(out)
    }

    /// `.closest(selector)`: for each member, itself or the nearest element it is in that
    /// matches; each once.
    pub fn closest(&self, selector: &Selector) -> Self {
        let mut out: Vec<u32> = Vec::new();
        for found in self.iter().filter_map(|node| node.closest(selector)) {
            if !out.contains(&found.id) {
                out.push(found.id);
            }
        }
        self.of(out)
    }

    /// `.next()`: the element after each member under the same parent.
    pub fn next(&self) -> Self {
        self.of_ids(self.iter().filter_map(|node| node.next()).map(|node| node.id).collect())
    }

    /// `.prev()`: the element before each member under the same parent.
    pub fn prev(&self) -> Self {
        self.of_ids(self.iter().filter_map(|node| node.prev()).map(|node| node.id).collect())
    }

    /// `.nextAll()`
    pub fn next_all(&self) -> Self {
        self.of_ids(self.gather(Node::next_all))
    }

    /// `.prevAll()`
    pub fn prev_all(&self) -> Self {
        self.of_ids(self.gather(Node::prev_all))
    }

    /// `.siblings()`: the other elements under each member's parent; in document order,
    /// each once, when there are several members.
    pub fn siblings(&self) -> Self {
        let mut out: Vec<u32> = Vec::new();
        for node in self.iter() {
            out.extend(node.siblings().map(|sibling| sibling.id));
        }
        if self.len() > 1 && out.len() > 1 {
            out.sort_unstable();
            out.dedup();
        }
        self.of(out)
    }

    /// `.filter(selector)`: the members that are elements and match.
    pub fn filter(&self, selector: &Selector) -> Self {
        self.of_ids(self.iter().filter(|node| node.is(selector)).map(|node| node.id).collect())
    }

    /// `.filter((_, el) => ...)`: the members the test keeps.
    pub fn filter_by(&self, mut keep: impl FnMut(Node<'a>) -> bool) -> Self {
        self.of_ids(self.iter().filter(|node| keep(*node)).map(|node| node.id).collect())
    }

    /// `.not(selector)`: the members that do not match (text and comments stay).
    pub fn not(&self, selector: &Selector) -> Self {
        self.of_ids(self.iter().filter(|node| !node.is(selector)).map(|node| node.id).collect())
    }

    /// `.is(selector)`: whether any member matches.
    pub fn is(&self, selector: &Selector) -> bool {
        self.iter().any(|node| node.is(selector))
    }

    /// `.has(selector)`: the members with an element below them that matches.
    pub fn has(&self, selector: &Selector) -> Self {
        self.of_ids(self.iter().filter(|node| node.has(selector)).map(|node| node.id).collect())
    }
}

/// Zero-allocation iterator over a [`Selection`]'s nodes.
pub struct Nodes<'a, 's> {
    doc: &'a Document,
    ids: std::slice::Iter<'s, u32>,
}

impl<'a> Iterator for Nodes<'a, '_> {
    type Item = Node<'a>;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        self.ids.next().map(|&id| Node { doc: self.doc, id })
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.ids.size_hint()
    }
}

impl DoubleEndedIterator for Nodes<'_, '_> {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        self.ids.next_back().map(|&id| Node { doc: self.doc, id })
    }
}

impl ExactSizeIterator for Nodes<'_, '_> {}

impl<'a, 's> IntoIterator for &'s Selection<'a> {
    type Item = Node<'a>;
    type IntoIter = Nodes<'a, 's>;

    fn into_iter(self) -> Self::IntoIter {
        Nodes { doc: self.doc, ids: self.ids().iter() }
    }
}

/// Keeps the first of each number, in place and in order.
fn unique(ids: &mut Vec<u32>) {
    if ids.len() < 16 {
        let mut kept = 0;
        for at in 0..ids.len() {
            if !ids[..kept].contains(&ids[at]) {
                ids[kept] = ids[at];
                kept += 1;
            }
        }
        ids.truncate(kept);
    } else {
        let mut seen = std::collections::HashSet::with_capacity(ids.len());
        ids.retain(|id| seen.insert(*id));
    }
}

/// `.find(selector)` from `contexts`: the elements below them that match, at most `limit`.
///
/// As in cheerio, the search goes through the members in their order, a member inside
/// another adds nothing, and when every member is an element inside an element, the
/// selector is read from the members: its first part has to be a member or below one.
/// (From the document, or from `<html>`, a selector is read from the top.)
fn find(doc: &Document, contexts: &[u32], selector: &Selector, limit: usize) -> Ids {
    let mut out = Ids::Empty;
    let simple_single = !doc.fragments && contexts.len() == 1 && selector.is_simple();
    let scoped = !simple_single && contexts.iter().all(|&context| doc.is_element(context) && doc.parent_element(context) != NONE);
    let sorted = contexts.is_sorted_by(|a, b| a < b);
    let scope = css::Scope { contexts: scoped.then_some((contexts, sorted)), top: NONE };
    // A template has no element children to search from: its contents are a document of
    // their own, reached only from a member that stands inside them
    let template = |id: u32| doc.is_element(id) && doc.first_child(id) != NONE && doc.node(id + 1).kind == Kind::Fragment;
    let mut covered = 0;
    for (place, &context) in contexts.iter().enumerate() {
        let node = doc.node(context);
        if !matches!(node.kind, Kind::Element | Kind::Document | Kind::Fragment) || template(context) {
            continue;
        }
        // Below another member, or the same member again: already searched
        let again = if sorted {
            context < covered
        } else {
            contexts.iter().enumerate().any(|(other, &at)| (at < context && context < doc.node(at).end && !template(at)) || (at == context && other < place))
        };
        if again {
            continue;
        }
        covered = node.end;
        for id in context + 1..node.end {
            if doc.is_element(id) && selector.matches(doc, id, &scope) {
                out.push(id);
                if out.len() >= limit {
                    return out;
                }
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "html_test.rs"]
mod tests;
