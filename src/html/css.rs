//! CSS selectors, read as css-what reads them and matched as css-select matches them
//! (the two libraries under cheerio).
//!
//! What is read: tag names and `*`; `.class`, `#id`; every attribute form (`[a]`, `=`,
//! `~=`, `|=`, `^=`, `$=`, `*=`, `!=`, with the `i` and `s` flags); the four combinators
//! (white space, `>`, `+`, `~`); lists with `,`; and the pseudo-classes `:not`, `:is`
//! (`:matches`, `:where`), `:has`, `:contains`, `:icontains`, `:empty`, `:root`,
//! `:first-child`, `:last-child`, `:only-child`, `:first-of-type`, `:last-of-type`,
//! `:only-of-type`, `:nth-child`, `:nth-last-child`, `:nth-of-type`, `:nth-last-of-type`.
//!
//! What is refused, with an error that says so: jQuery's positional forms (`:first`,
//! `:last`, `:eq`, `:gt`, `:lt`, `:even`, `:odd`, `:nth`: use the methods of
//! [`super::Selection`] instead), a selector that starts with a combinator (other than
//! inside `:has(...)`), namespaces, pseudo-elements, comments, and any other pseudo-class.
//! No reader uses one.

use std::fmt;

use html5ever::LocalName;

use super::{Document, Kind, NONE, attr_bit, class_bit};
use crate::js;

/// A selector that could not be read, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectorError(String);

impl fmt::Display for SelectorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SelectorError {}

/// A compiled CSS selector. Compile once ([`crate::selector!`]), match any number of
/// times.
#[derive(Debug, Clone)]
pub struct Selector {
    source: Box<str>,
    list: Vec<Complex>,
}

/// One alternative of a list: compounds joined by combinators, kept from the right, since
/// matching starts at the element in question and walks towards the root.
#[derive(Debug, Clone)]
struct Complex {
    subject: Compound,
    /// What stands to the left of the subject, the nearest first, each with the combinator
    /// that joins it to its right-hand neighbour
    left: Vec<(Combinator, Compound)>,
    /// Inside `:has(...)` only: the combinator the alternative starts with (`:has(> b)`),
    /// which joins its leftmost part to the element `:has` is asked of
    lead: Option<Combinator>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Combinator {
    Descendant,
    Child,
    Adjacent,
    Sibling,
}

/// Everything asked of one element.
#[derive(Debug, Clone, Default)]
struct Compound {
    tag: Option<LocalName>,
    /// Required bits in `NodeData::attr_bits` (conservative prefilter)
    attr_bits: u16,
    /// Required bits in `NodeData::class_bits` (conservative prefilter)
    class_bits: u32,
    tests: Vec<Test>,
}

impl Compound {
    fn push_test(&mut self, test: Test) {
        if let Test::Attr(attr) = &test
            && attr.op != Op::Not
        {
            self.attr_bits |= attr_bit(&attr.name);
            if attr.op == Op::Word && !attr.fold && &*attr.name == "class" && !attr.value.is_empty() && !attr.spaced && attr.value.is_ascii() {
                self.class_bits |= class_bit(attr.value.as_bytes());
            }
        }
        self.tests.push(test);
    }
}

#[derive(Debug, Clone)]
enum Test {
    Attr(Attr),
    Is(Vec<Complex>),
    Not(Vec<Complex>),
    Has(Vec<Complex>),
    Contains(Box<str>),
    IContains(Box<str>),
    Empty,
    Root,
    FirstChild,
    LastChild,
    OnlyChild,
    FirstOfType,
    LastOfType,
    OnlyOfType,
    Nth { rule: Nth, of_type: bool, from_end: bool },
}

#[derive(Debug, Clone)]
struct Attr {
    name: LocalName,
    op: Op,
    value: Box<str>,
    /// Compare without regard to case
    fold: bool,
    /// The value has white space in it: no word (`~=`) is ever that
    spaced: bool,
}

impl Attr {
    fn new(name: &str, op: Op, value: &str, fold: bool) -> Self {
        Self { name: LocalName::from(name), op, value: value.into(), fold, spaced: value.contains(js::is_space) }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Exists,
    Equals,
    /// `~=`, and what `.class` stands for
    Word,
    /// `|=`
    Hyphen,
    Start,
    End,
    Any,
    /// `!=` (jQuery's)
    Not,
}

/// An `an+b` rule, already as css-select's nth-check compiles it.
#[derive(Debug, Clone, Copy)]
enum Nth {
    Never,
    /// Every element that has an element for a parent
    Always,
    /// The places (counted from 0) with `place <= b`
    UpTo(i64),
    Exactly(i64),
    From(i64),
    /// `place >= b` (or `<= b` when `down`) and `place % step == rest`
    Step {
        step: i64,
        rest: i64,
        b: i64,
        down: bool,
    },
}

impl Nth {
    fn holds(self, place: i64) -> bool {
        match self {
            Self::Never => false,
            Self::Always => true,
            Self::UpTo(b) => place <= b,
            Self::Exactly(b) => place == b,
            Self::From(b) => place >= b,
            Self::Step { step, rest, b, down } => (if down { place <= b } else { place >= b }) && place % step == rest,
        }
    }
}

/// The attributes whose values HTML compares without regard to case (css-select's list).
const CASE_INSENSITIVE_ATTRIBUTES: [&str; 46] = [
    "accept",
    "accept-charset",
    "align",
    "alink",
    "axis",
    "bgcolor",
    "charset",
    "checked",
    "clear",
    "codetype",
    "color",
    "compact",
    "declare",
    "defer",
    "dir",
    "direction",
    "disabled",
    "enctype",
    "face",
    "frame",
    "hreflang",
    "http-equiv",
    "lang",
    "language",
    "link",
    "media",
    "method",
    "multiple",
    "nohref",
    "noresize",
    "noshade",
    "nowrap",
    "readonly",
    "rel",
    "rev",
    "rules",
    "scope",
    "scrolling",
    "selected",
    "shape",
    "target",
    "text",
    "type",
    "valign",
    "valuetype",
    "vlink",
];

/// From where a selector is read.
#[derive(Clone, Copy)]
pub(super) struct Scope<'s> {
    /// The elements searched from, and whether they stand in document order: the leftmost
    /// part of the selector has to be one of them or below one. `None` reads the selector
    /// from the top of the document.
    pub contexts: Option<(&'s [u32], bool)>,
    /// A node nothing above which is seen (the root of a "copy"), or `NONE`
    pub top: u32,
}

impl Scope<'_> {
    pub const NONE: Scope<'static> = Scope { contexts: None, top: NONE };

    fn parent(&self, doc: &Document, id: u32) -> u32 {
        if id == self.top { NONE } else { doc.parent_element(id) }
    }

    fn prev(&self, doc: &Document, id: u32) -> u32 {
        if id == self.top { NONE } else { doc.prev_element(id) }
    }

    fn next(&self, doc: &Document, id: u32) -> u32 {
        if id == self.top { NONE } else { doc.next_element(id) }
    }

    /// Whether `id` is one of the elements searched from, or inside one with only
    /// elements between (css-select's "flexible descendant").
    fn holds(&self, doc: &Document, id: u32) -> bool {
        let Some((contexts, sorted)) = self.contexts else { return true };
        if let [only] = contexts
            && !doc.fragments
        {
            return *only <= id && id < doc.node(*only).end;
        }
        let mut at = id;
        while at != NONE {
            if if sorted { contexts.binary_search(&at).is_ok() } else { contexts.contains(&at) } {
                return true;
            }
            at = doc.parent_element(at);
        }
        false
    }
}

impl Selector {
    /// Compiles `css`; panics when it is no selector this module reads. For selectors
    /// written in the code (use [`crate::selector!`], which also keeps the result).
    pub fn new(css: &str) -> Self {
        match Self::parse(css) {
            Ok(selector) => selector,
            Err(err) => panic!("selector `{css}`: {err}"),
        }
    }

    /// Compiles `css`.
    pub fn parse(css: &str) -> Result<Self, SelectorError> {
        let mut parser = Parser { text: css, at: 0, depth: 0 };
        let list = parser.list(false)?;
        if parser.at < css.len() {
            return Err(SelectorError(format!("Unmatched selector: {}", &css[parser.at..])));
        }
        Ok(Self { source: css.into(), list })
    }

    /// The selector as it was written.
    pub fn as_str(&self) -> &str {
        &self.source
    }

    /// Whether no alternative in this selector (including nested `:is`/`:not`) uses combinators.
    pub(super) fn is_simple(&self) -> bool {
        self.list.iter().all(complex_is_simple)
    }

    /// Whether the element `id` matches, the selector read from `scope`.
    pub(super) fn matches(&self, doc: &Document, id: u32, scope: &Scope) -> bool {
        any_matches(&self.list, doc, id, scope)
    }
}

impl fmt::Display for Selector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.source)
    }
}

/// `:has(selector)` on the element `id`: whether an element below it matches. A selector
/// with a combinator is read from `id` (its first part is `id` or below it); one without
/// is asked of each element by itself.
pub(super) fn has(doc: &Document, id: u32, selector: &Selector, top: u32) -> bool {
    has_any(&selector.list, doc, id, top)
}

fn has_any(list: &[Complex], doc: &Document, id: u32, top: u32) -> bool {
    let own = [id];
    let relative = list.iter().any(|complex| complex.lead.is_some() || !complex.left.is_empty());
    let scope = Scope { contexts: relative.then_some((&own[..], true)), top };
    // The elements below `root`, those of a template's contents among them (domutils'
    // `existsOne` goes into whatever has children)
    let below = |root: u32| (root + 1..doc.node(root).end).any(|at| doc.is_element(at) && any_matches(list, doc, at, &scope));
    if below(id) {
        return true;
    }
    // `:has(+ b)`, `:has(~ b)`: what follows the element is looked at as well
    if list.iter().any(|complex| matches!(complex.lead, Some(Combinator::Adjacent | Combinator::Sibling))) {
        let mut at = scope.next(doc, id);
        while at != NONE {
            if any_matches(list, doc, at, &scope) || below(at) {
                return true;
            }
            at = doc.next_element(at);
        }
    }
    false
}

fn complex_is_simple(complex: &Complex) -> bool {
    complex.left.is_empty()
        && complex.lead.is_none()
        && complex.subject.tests.iter().all(|test| match test {
            Test::Is(list) | Test::Not(list) => list.iter().all(complex_is_simple),
            _ => true,
        })
}

fn any_matches(list: &[Complex], doc: &Document, id: u32, scope: &Scope) -> bool {
    list.iter().any(|complex| complex_matches(complex, doc, id, scope))
}

fn complex_matches(complex: &Complex, doc: &Document, id: u32, scope: &Scope) -> bool {
    compound_matches(&complex.subject, doc, id, scope) && complex_matches_left(complex, 0, doc, id, scope)
}

/// Assuming `id` already matches the compound `from` places left of the subject, check
/// whether what stands further left matches around it.
fn complex_matches_left(complex: &Complex, from: usize, doc: &Document, id: u32, scope: &Scope) -> bool {
    let Some((combinator, next_compound)) = complex.left.get(from) else {
        return match (complex.lead, scope.contexts) {
            // The leftmost part stands in that place to the element `:has` is asked of
            (Some(lead), Some((&[asked], _))) => match lead {
                Combinator::Child => scope.parent(doc, id) == asked,
                Combinator::Adjacent => scope.prev(doc, id) == asked,
                Combinator::Sibling => {
                    let mut at = scope.prev(doc, id);
                    while at != NONE && at != asked {
                        at = doc.prev_element(at);
                    }
                    at == asked
                }
                Combinator::Descendant => scope.holds(doc, id),
            },
            _ => scope.holds(doc, id),
        };
    };
    match combinator {
        Combinator::Child => {
            let parent = scope.parent(doc, id);
            parent != NONE && compound_matches(next_compound, doc, parent, scope) && complex_matches_left(complex, from + 1, doc, parent, scope)
        }
        Combinator::Descendant => {
            // When the remaining chain is monotone up the ancestor axis, failing on the
            // nearest matching ancestor guarantees every higher ancestor fails too.
            let monotone = match complex.left.get(from + 1) {
                Some((Combinator::Descendant, _)) => true,
                None => matches!(complex.lead, None | Some(Combinator::Descendant)),
                _ => false,
            };
            let mut at = scope.parent(doc, id);
            while at != NONE {
                if compound_matches(next_compound, doc, at, scope) {
                    if complex_matches_left(complex, from + 1, doc, at, scope) {
                        return true;
                    }
                    if monotone {
                        return false;
                    }
                }
                at = scope.parent(doc, at);
            }
            false
        }
        Combinator::Adjacent => {
            let prev = scope.prev(doc, id);
            prev != NONE && compound_matches(next_compound, doc, prev, scope) && complex_matches_left(complex, from + 1, doc, prev, scope)
        }
        Combinator::Sibling => {
            let monotone = matches!(complex.left.get(from + 1), Some((Combinator::Sibling | Combinator::Child | Combinator::Descendant, _)));
            let mut at = scope.prev(doc, id);
            while at != NONE {
                if compound_matches(next_compound, doc, at, scope) {
                    if complex_matches_left(complex, from + 1, doc, at, scope) {
                        return true;
                    }
                    if monotone && at != scope.top {
                        return false;
                    }
                }
                at = scope.prev(doc, at);
            }
            false
        }
    }
}

fn compound_matches(compound: &Compound, doc: &Document, id: u32, scope: &Scope) -> bool {
    let node = doc.node(id);
    if (node.attr_bits & compound.attr_bits) != compound.attr_bits || (node.class_bits & compound.class_bits) != compound.class_bits {
        return false;
    }
    if let Some(tag) = &compound.tag
        && node.name != *tag
    {
        return false;
    }
    compound.tests.iter().all(|test| test_holds(test, doc, id, scope))
}

fn test_holds(test: &Test, doc: &Document, id: u32, scope: &Scope) -> bool {
    match test {
        Test::Attr(attr) => attr_holds(attr, doc.attribute_named(id, &attr.name)),
        Test::Is(list) => any_matches(list, doc, id, scope),
        Test::Not(list) => !any_matches(list, doc, id, scope),
        Test::Has(list) => has_any(list, doc, id, scope.top),
        Test::Contains(text) => inner_text(doc, id).contains(&**text),
        Test::IContains(text) => inner_text(doc, id).to_lowercase().contains(&**text),
        // Comments and a template's contents do not count
        Test::Empty => doc.child_ids(id).all(|child| !matches!(doc.node(child).kind, Kind::Element | Kind::Text)),
        Test::Root => scope.parent(doc, id) == NONE,
        Test::FirstChild => scope.prev(doc, id) == NONE,
        Test::LastChild => scope.next(doc, id) == NONE,
        Test::OnlyChild => scope.prev(doc, id) == NONE && scope.next(doc, id) == NONE,
        Test::FirstOfType => !has_same_type(doc, id, scope, false),
        Test::LastOfType => !has_same_type(doc, id, scope, true),
        Test::OnlyOfType => !has_same_type(doc, id, scope, false) && !has_same_type(doc, id, scope, true),
        Test::Nth { rule, of_type, from_end } => match rule {
            Nth::Never => false,
            Nth::Always => scope.parent(doc, id) != NONE,
            _ => rule.holds(match (of_type, from_end) {
                (false, false) => count(doc, id, scope, false, false),
                (false, true) => count(doc, id, scope, true, false),
                (true, false) => same_type_before(doc, id, scope),
                (true, true) => same_type_after(doc, id, scope),
            }),
        },
    }
}

/// How many element siblings stand before (or `after`) `id`, of the same tag name only
/// when `same_type`.
fn count(doc: &Document, id: u32, scope: &Scope, after: bool, same_type: bool) -> i64 {
    let name = &doc.node(id).name;
    let step = |at: u32| if after { scope.next(doc, at) } else { scope.prev(doc, at) };
    let mut found = 0;
    let mut at = step(id);
    while at != NONE {
        if !same_type || doc.node(at).name == *name {
            found += 1;
        }
        at = if after { doc.next_element(at) } else { doc.prev_element(at) };
    }
    found
}

fn has_same_type(doc: &Document, id: u32, scope: &Scope, after: bool) -> bool {
    let name = &doc.node(id).name;
    let mut at = if after { scope.next(doc, id) } else { scope.prev(doc, id) };
    while at != NONE {
        if doc.node(at).name == *name {
            return true;
        }
        at = if after { doc.next_element(at) } else { doc.prev_element(at) };
    }
    false
}

fn same_type_before(doc: &Document, id: u32, scope: &Scope) -> i64 {
    count(doc, id, scope, false, true)
}

fn same_type_after(doc: &Document, id: u32, scope: &Scope) -> i64 {
    count(doc, id, scope, true, true)
}

/// domutils' `getText`, which `:contains` reads: the text below an element with a line
/// break for each `<br>`, and nothing of a template's contents.
fn inner_text(doc: &Document, id: u32) -> std::borrow::Cow<'_, str> {
    let node = doc.node(id);
    let plain = (id..node.end).all(|at| {
        let at = doc.node(at);
        at.kind != Kind::Fragment && !(at.kind == Kind::Element && &*at.name == "br")
    });
    if plain {
        return std::borrow::Cow::Borrowed(doc.text_of(id));
    }
    let mut out = String::new();
    let mut at = id;
    while at < node.end {
        let here = doc.node(at);
        match here.kind {
            Kind::Element if &*here.name == "br" => {
                out.push('\n');
                at = here.end;
            }
            Kind::Fragment => at = here.end,
            Kind::Text => {
                out.push_str(doc.text_of(at));
                at += 1;
            }
            _ => at += 1,
        }
    }
    std::borrow::Cow::Owned(out)
}

/// The white space of JavaScript that is ASCII.
const fn ascii_space(b: u8) -> bool {
    matches!(b, b'\t' | b'\n' | 0x0B | 0x0C | b'\r' | b' ')
}

/// Whether `text` has `word` standing between white space (or the ends), as JavaScript
/// counts white space: css-select's test for `.class` and `~=`, and cheerio's `hasClass`.
/// (An empty word is found where two ends or spaces meet, as css-select's pattern finds it.)
pub(super) fn has_word(text: &str, word: &str) -> bool {
    if text.len() < word.len() {
        return false;
    }
    // Nearly always: ASCII text asked for one word. Its words are what ASCII white space parts
    if text.is_ascii() && !word.is_empty() && !word.bytes().any(ascii_space) {
        return text.as_bytes().split(|b| ascii_space(*b)).any(|part| part == word.as_bytes());
    }
    let mut from = 0;
    while let Some(found) = text[from..].find(word) {
        let start = from + found;
        let end = start + word.len();
        let before = text[..start].chars().next_back().is_none_or(js::is_space);
        let after = text[end..].chars().next().is_none_or(js::is_space);
        if before && after {
            return true;
        }
        // The next place a match could start
        from = start + text[start..].chars().next().map_or(1, char::len_utf8);
        if from > text.len() {
            break;
        }
    }
    false
}

/// What a JavaScript pattern with the `i` flag (and no `u`) compares instead of a
/// character: its upper-case form when that is a single UTF-16 unit, except that nothing
/// outside ASCII is taken for an ASCII letter.
fn canonical(unit: u16) -> u16 {
    let Some(c) = char::from_u32(u32::from(unit)) else { return unit };
    if c.is_ascii() {
        return c.to_ascii_uppercase() as u16;
    }
    let mut upper = c.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some(only), None) if (only as u32) <= 0xFFFF && !only.is_ascii() => only as u16,
        _ => unit,
    }
}

fn canonical_units(text: &str) -> Vec<u16> {
    text.encode_utf16().map(canonical).collect()
}

/// `new RegExp(escaped(word), 'i').test(text)`
fn contains_folded(text: &str, word: &str) -> bool {
    if text.is_ascii() && word.is_ascii() {
        let (text, word) = (text.as_bytes(), word.as_bytes());
        return word.is_empty() || text.windows(word.len()).any(|window| window.eq_ignore_ascii_case(word));
    }
    let (text, word) = (canonical_units(text), canonical_units(word));
    word.is_empty() || text.windows(word.len()).any(|window| window == word)
}

/// `new RegExp('(?:^|\\s)' + escaped(word) + '(?:$|\\s)', 'i').test(text)`
fn has_word_folded(text: &str, word: &str) -> bool {
    if text.is_ascii() && word.is_ascii() {
        let (t, w) = (text.as_bytes(), word.as_bytes());
        if t.len() < w.len() {
            return false;
        }
        if !w.is_empty() && !w.iter().any(|&b| ascii_space(b)) {
            return t.split(|&b| ascii_space(b)).any(|part| part.eq_ignore_ascii_case(w));
        }
        return (0..=t.len() - w.len()).any(|start| {
            let end = start + w.len();
            t[start..end].eq_ignore_ascii_case(w) && (start == 0 || ascii_space(t[start - 1])) && (end == t.len() || ascii_space(t[end]))
        });
    }
    let units: Vec<u16> = text.encode_utf16().collect();
    let folded: Vec<u16> = units.iter().copied().map(canonical).collect();
    let word = canonical_units(word);
    let space = |unit: u16| char::from_u32(u32::from(unit)).is_some_and(js::is_space);
    (0..=folded.len().saturating_sub(word.len())).any(|start| {
        let end = start + word.len();
        end <= folded.len() && folded[start..end] == word[..] && (start == 0 || space(units[start - 1])) && (end == units.len() || space(units[end]))
    })
}

/// `text.substr(0, units)` when that cuts between characters (a cut through the middle of
/// one can equal nothing a selector says).
fn prefix_units(text: &str, units: usize) -> Option<&str> {
    let mut seen = 0;
    for (at, c) in text.char_indices() {
        if seen == units {
            return Some(&text[..at]);
        }
        seen += c.len_utf16();
        if seen > units {
            return None;
        }
    }
    (seen == units).then_some(text)
}

/// `text.substr(-units)`, likewise.
fn suffix_units(text: &str, units: usize) -> Option<&str> {
    let total = js::len(text);
    if units >= total {
        return Some(text);
    }
    prefix_units(text, total - units).map(|head| &text[head.len()..])
}

/// One attribute test against the attribute's value (`None`: the element has no such
/// attribute), by css-select's rules to the letter.
fn attr_holds(attr: &Attr, have: Option<&str>) -> bool {
    let value = &*attr.value;
    if attr.op == Op::Not {
        return match have {
            _ if value.is_empty() => have.is_some_and(|have| !have.is_empty()),
            None => true,
            Some(have) if attr.fold => {
                if have.is_ascii() && value.is_ascii() {
                    !have.eq_ignore_ascii_case(value)
                } else {
                    let lowered = value.to_lowercase();
                    !(js::len(have) == js::len(&lowered) && have.to_lowercase() == lowered)
                }
            }
            Some(have) => have != value,
        };
    }
    let Some(have) = have else { return false };
    if !attr.fold {
        return match attr.op {
            Op::Exists => true,
            Op::Equals => have == value,
            Op::Word => !attr.spaced && has_word(have, value),
            Op::Hyphen => have.strip_prefix(value).is_some_and(|rest| rest.is_empty() || rest.starts_with('-')),
            Op::Start => !value.is_empty() && have.starts_with(value),
            Op::End => !value.is_empty() && have.ends_with(value),
            Op::Any => !value.is_empty() && have.contains(value),
            Op::Not => unreachable!("answered above"),
        };
    }
    if have.is_ascii() && value.is_ascii() {
        let (h, v) = (have.as_bytes(), value.as_bytes());
        return match attr.op {
            Op::Exists => true,
            Op::Equals => h.eq_ignore_ascii_case(v),
            Op::Word => !attr.spaced && has_word_folded(have, value),
            Op::Hyphen => h.len() >= v.len() && h[..v.len()].eq_ignore_ascii_case(v) && (h.len() == v.len() || h[v.len()] == b'-'),
            Op::Start => !v.is_empty() && h.len() >= v.len() && h[..v.len()].eq_ignore_ascii_case(v),
            Op::End => !v.is_empty() && h.len() >= v.len() && h[h.len() - v.len()..].eq_ignore_ascii_case(v),
            Op::Any => !v.is_empty() && contains_folded(have, value),
            Op::Not => unreachable!("answered above"),
        };
    }
    // css-select compares lower-cased text, measured in UTF-16 units of the selector's value as written
    let lowered = value.to_lowercase();
    let units = js::len(value);
    match attr.op {
        Op::Exists => true,
        Op::Equals => js::len(have) == js::len(&lowered) && have.to_lowercase() == lowered,
        Op::Word => !attr.spaced && js::len(have) >= units && has_word_folded(have, value),
        Op::Hyphen => {
            let total = js::len(have);
            (total == units || have.encode_utf16().nth(units) == Some(u16::from(b'-')))
                && prefix_units(have, units.min(total)).is_some_and(|head| head.to_lowercase() == lowered)
        }
        Op::Start => units > 0 && js::len(have) >= units && prefix_units(have, units).is_some_and(|head| head.to_lowercase() == lowered),
        Op::End => units > 0 && suffix_units(have, units).is_some_and(|tail| tail.to_lowercase() == lowered),
        Op::Any => !value.is_empty() && js::len(have) >= units && contains_folded(have, value),
        Op::Not => unreachable!("answered above"),
    }
}

// ---------- reading a selector ----------

const MAX_SELECTOR_DEPTH: usize = 64;

struct Parser<'t> {
    text: &'t str,
    at: usize,
    depth: usize,
}

fn error<T>(message: impl Into<String>) -> Result<T, SelectorError> {
    Err(SelectorError(message.into()))
}

const fn is_css_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | 0x0C | b'\r')
}

/// The positional pseudo-classes of jQuery, which cheerio answers by itself.
const POSITIONAL: [&str; 8] = ["first", "last", "eq", "gt", "nth", "lt", "even", "odd"];

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    fn rest(&self) -> &str {
        &self.text[self.at..]
    }

    fn skip_space(&mut self) {
        while self.peek().is_some_and(is_css_space) {
            self.at += 1;
        }
    }

    /// A list of alternatives, up to the end or to a `)` that closes it. `relative`: each
    /// may start with a combinator (inside `:has`).
    fn list(&mut self, relative: bool) -> Result<Vec<Complex>, SelectorError> {
        let mut list = Vec::new();
        self.skip_space();
        loop {
            list.push(self.complex(relative)?);
            self.skip_space();
            if self.peek() == Some(b',') {
                self.at += 1;
                self.skip_space();
            } else {
                return Ok(list);
            }
        }
    }

    /// One alternative: compounds and the combinators between them.
    fn complex(&mut self, relative: bool) -> Result<Complex, SelectorError> {
        let lead = match self.peek() {
            Some(b'<') => return error("the parent combinator `<` is not read here"),
            Some(sign @ (b'>' | b'+' | b'~')) => {
                if !relative {
                    return error(format!("a selector that starts with a combinator is read only inside :has(): {}", self.rest()));
                }
                self.at += 1;
                self.skip_space();
                if matches!(self.peek(), Some(b'>' | b'+' | b'~')) {
                    return error("Did not expect successive traversals.");
                }
                Some(match sign {
                    b'>' => Combinator::Child,
                    b'+' => Combinator::Adjacent,
                    _ => Combinator::Sibling,
                })
            }
            _ => None,
        };
        // From the left, as written
        let mut parts: Vec<(Combinator, Compound)> = vec![(Combinator::Descendant, self.compound()?)];
        loop {
            let spaced = self.peek().is_some_and(is_css_space);
            self.skip_space();
            let combinator = match self.peek() {
                Some(b'>') => Combinator::Child,
                Some(b'+') => Combinator::Adjacent,
                Some(b'~') => Combinator::Sibling,
                Some(b'<') => return error("the parent combinator `<` is not read here"),
                Some(b',' | b')') | None => break,
                Some(_) if spaced => Combinator::Descendant,
                Some(_) => break,
            };
            if combinator != Combinator::Descendant {
                self.at += 1;
                self.skip_space();
                if matches!(self.peek(), Some(b'>' | b'+' | b'~')) {
                    return error("Did not expect successive traversals.");
                }
            }
            parts.push((combinator, self.compound()?));
        }
        // Turned round: the subject first, each part to its left with the combinator between
        let (mut combinator, subject) = parts.pop().expect("at least one compound was read");
        let mut left = Vec::with_capacity(parts.len());
        while let Some((next, compound)) = parts.pop() {
            left.push((combinator, compound));
            combinator = next;
        }
        Ok(Complex { subject, left, lead })
    }

    fn compound(&mut self) -> Result<Compound, SelectorError> {
        let mut compound = Compound::default();
        let start = self.at;
        match self.peek() {
            Some(b'*') => {
                self.at += 1;
                if self.peek() == Some(b'|') {
                    return error("Namespaced tag names are not read here");
                }
            }
            Some(b'|') => return error("Namespaced tag names are not read here"),
            Some(b'.' | b'#' | b'[' | b':') | None => {}
            Some(_) => {
                if self.rest().starts_with("/*") {
                    return error("comments in selectors are not read here");
                }
                let name = self.name(0).map_err(|_| SelectorError(format!("Unmatched selector: {}", self.rest())))?;
                if self.peek() == Some(b'|') {
                    return error("Namespaced tag names are not read here");
                }
                compound.tag = Some(LocalName::from(name.to_lowercase()));
            }
        }
        loop {
            match self.peek() {
                Some(b'.') => {
                    let value = self.name(1)?;
                    compound.push_test(Test::Attr(Attr::new("class", Op::Word, &value, false)));
                }
                Some(b'#') => {
                    let value = self.name(1)?;
                    compound.push_test(Test::Attr(Attr::new("id", Op::Equals, &value, false)));
                }
                Some(b'[') => compound.push_test(Test::Attr(self.attribute()?)),
                Some(b':') => compound.push_test(self.pseudo()?),
                _ => break,
            }
        }
        if self.at == start {
            return if self.at >= self.text.len() || matches!(self.peek(), Some(b',' | b')')) {
                error("Empty sub-selector")
            } else {
                error(format!("Unmatched selector: {}", self.rest()))
            };
        }
        Ok(compound)
    }

    /// A name `skip` bytes on, as css-what's `reName` reads one: letters, digits, `_`, `-`,
    /// anything from U+00B0 on, and escapes.
    fn name(&mut self, skip: usize) -> Result<String, SelectorError> {
        let text = &self.text[self.at + skip..];
        let mut end = 0;
        let mut chars = text.char_indices().peekable();
        while let Some((_, c)) = chars.next() {
            if c == '\\' {
                // `\` and up to six (lower-case) hex digits with one white space after, or any one character
                let mut digits = 0;
                while digits < 6 && chars.peek().is_some_and(|(_, c)| matches!(c, '0'..='9' | 'a'..='f')) {
                    chars.next();
                    digits += 1;
                }
                if digits > 0 {
                    if chars.peek().is_some_and(|(_, c)| js::is_space(*c)) {
                        chars.next();
                    }
                } else if chars.peek().is_some_and(|(_, c)| !matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')) {
                    chars.next();
                } else {
                    break;
                }
            } else if !(c.is_ascii_alphanumeric() || c == '_' || c == '-' || c >= '\u{b0}') {
                break;
            }
            end = chars.peek().map_or(text.len(), |(next, _)| *next);
        }
        if end == 0 {
            return error(format!("Expected name, found {}", self.rest()));
        }
        self.at += skip + end;
        unescape(&text[..end])
    }

    fn escaped(&self, at: usize) -> bool {
        let bytes = self.text.as_bytes();
        let mut slashes = 0;
        let mut at = at;
        while at > 0 && bytes[at - 1] == b'\\' {
            slashes += 1;
            at -= 1;
        }
        slashes % 2 == 1
    }

    fn attribute(&mut self) -> Result<Attr, SelectorError> {
        self.at += 1;
        self.skip_space();
        if self.peek() == Some(b'|') || self.rest().starts_with("*|") {
            return error("Namespaced attributes are not read here");
        }
        let name = self.name(0)?;
        if self.peek() == Some(b'|') && self.text.as_bytes().get(self.at + 1) != Some(&b'=') {
            return error("Namespaced attributes are not read here");
        }
        let name = name.to_lowercase();
        self.skip_space();
        let op = match self.peek() {
            Some(b'=') => {
                self.at += 1;
                Op::Equals
            }
            Some(sign @ (b'~' | b'^' | b'$' | b'*' | b'!' | b'|')) => {
                if self.text.as_bytes().get(self.at + 1) != Some(&b'=') {
                    return error("Expected `=`");
                }
                self.at += 2;
                match sign {
                    b'~' => Op::Word,
                    b'^' => Op::Start,
                    b'$' => Op::End,
                    b'*' => Op::Any,
                    b'!' => Op::Not,
                    _ => Op::Hyphen,
                }
            }
            _ => Op::Exists,
        };
        let mut value = String::new();
        let mut flag = None;
        if op != Op::Exists {
            self.skip_space();
            let bytes = self.text.as_bytes();
            if let Some(quote @ (b'"' | b'\'')) = self.peek() {
                let mut end = self.at + 1;
                while end < bytes.len() && (bytes[end] != quote || self.escaped(end)) {
                    end += 1;
                }
                if end >= bytes.len() {
                    return error("Attribute value didn't end");
                }
                value = unescape(&self.text[self.at + 1..end])?;
                self.at = end + 1;
            } else {
                let start = self.at;
                while self.at < bytes.len() && ((!is_css_space(bytes[self.at]) && bytes[self.at] != b']') || self.escaped(self.at)) {
                    self.at += 1;
                }
                value = unescape(&self.text[start..self.at])?;
            }
            self.skip_space();
            match self.peek().map(|byte| byte | 0x20) {
                Some(b's') => flag = Some(false),
                Some(b'i') => flag = Some(true),
                _ => {}
            }
            if flag.is_some() {
                self.at += 1;
                self.skip_space();
            }
        }
        if self.peek() != Some(b']') {
            return error("Attribute selector didn't terminate");
        }
        self.at += 1;
        let fold = flag.unwrap_or_else(|| CASE_INSENSITIVE_ATTRIBUTES.contains(&name.as_str()));
        Ok(Attr::new(&name, op, &value, fold))
    }

    /// What stands between the parentheses that open at the cursor, which may hold
    /// parentheses of its own.
    fn parenthesised(&mut self) -> Result<String, SelectorError> {
        let bytes = self.text.as_bytes();
        let start = self.at + 1;
        let mut depth = 1;
        let mut at = start;
        while depth > 0 && at < bytes.len() {
            match bytes[at] {
                b'(' if !self.escaped(at) => depth += 1,
                b')' if !self.escaped(at) => depth -= 1,
                _ => {}
            }
            at += 1;
        }
        if depth > 0 {
            return error("Parenthesis not matched");
        }
        self.at = at;
        unescape(&self.text[start..at - 1])
    }

    fn pseudo(&mut self) -> Result<Test, SelectorError> {
        if self.text.as_bytes().get(self.at + 1) == Some(&b':') {
            return error("Pseudo-elements are not supported by css-select");
        }
        let name = self.name(1)?.to_lowercase();
        let argument = self.peek() == Some(b'(');
        if matches!(name.as_str(), "is" | "matches" | "where" | "not" | "has") {
            if !argument {
                return error(format!("Pseudo-class :{name} requires an argument"));
            }
            if matches!(self.text.as_bytes().get(self.at + 1), Some(b'"' | b'\'')) {
                return error(format!("Pseudo-selector {name} cannot be quoted"));
            }
            if self.depth >= MAX_SELECTOR_DEPTH {
                return error("Selector nesting is too deep");
            }
            self.at += 1;
            self.depth += 1;
            let list = self.list(name == "has");
            self.depth -= 1;
            let list = list?;
            if self.peek() != Some(b')') {
                return error(format!("Missing closing parenthesis in :{name} ({})", self.text));
            }
            self.at += 1;
            return Ok(match name.as_str() {
                "not" => Test::Not(list),
                "has" => Test::Has(list),
                _ => Test::Is(list),
            });
        }
        let data = if argument { Some(self.parenthesised()?) } else { None };
        let no_argument = |test: Test| if data.is_some() { error(format!("Pseudo-class :{name} doesn't have any arguments")) } else { Ok(test) };
        match name.as_str() {
            "contains" | "icontains" => {
                let Some(mut text) = data else { return error(format!("Pseudo-class :{name} requires an argument")) };
                // Quotes around the words are dropped, and escapes read a second time, as css-what does
                if let (Some(first), Some(last)) = (text.chars().next(), text.chars().next_back())
                    && first == last
                    && matches!(first, '"' | '\'')
                    && text.len() >= 2
                {
                    text = text[1..text.len() - 1].to_owned();
                }
                let text = unescape(&text)?;
                Ok(if name == "contains" { Test::Contains(text.into()) } else { Test::IContains(text.to_lowercase().into()) })
            }
            "nth-child" | "nth-last-child" | "nth-of-type" | "nth-last-of-type" => {
                let Some(formula) = data else { return error(format!("Pseudo-class :{name} requires an argument")) };
                Ok(Test::Nth { rule: nth(&formula)?, of_type: name.ends_with("of-type"), from_end: name.starts_with("nth-last") })
            }
            "empty" => no_argument(Test::Empty),
            "root" => no_argument(Test::Root),
            "first-child" => no_argument(Test::FirstChild),
            "last-child" => no_argument(Test::LastChild),
            "only-child" => no_argument(Test::OnlyChild),
            "first-of-type" => no_argument(Test::FirstOfType),
            "last-of-type" => no_argument(Test::LastOfType),
            "only-of-type" => no_argument(Test::OnlyOfType),
            positional if POSITIONAL.contains(&positional) => error(format!(
                "the positional pseudo-class :{positional} is not read here: select without it and use .first(), .last(), .eq() or .slice() on the result"
            )),
            other => error(format!("Unknown pseudo-class :{other}")),
        }
    }
}

/// css-what's `unescapeCSS`: `\` with up to six hex digits (and one white space after) is
/// the character of that number, `\` with anything else is that thing itself.
fn unescape(text: &str) -> Result<String, SelectorError> {
    if !text.contains('\\') {
        return Ok(text.to_owned());
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let mut code: u32 = 0;
        let mut digits = 0;
        while digits < 6
            && let Some(digit) = chars.peek().and_then(|c| c.to_digit(16))
        {
            code = code * 16 + digit;
            digits += 1;
            chars.next();
        }
        if digits > 0 {
            if chars.peek().is_some_and(|c| js::is_space(*c)) {
                chars.next();
            }
            match char::from_u32(code) {
                Some(c) => out.push(c),
                None => return error(format!("the escape \\{code:x} is no character")),
            }
        } else if let Some(next) = chars.next() {
            out.push(next);
        } else {
            // A lone `\` at the end stays
            out.push('\\');
        }
    }
    Ok(out)
}

/// nth-check's `parse` and `compile`: an `an+b` formula as the test css-select makes of it.
fn nth(formula: &str) -> Result<Nth, SelectorError> {
    let formula = js::trim(formula).to_lowercase();
    let bytes = formula.as_bytes();
    let (a, b) = match formula.as_str() {
        "even" => (2, 0),
        "odd" => (2, 1),
        _ => {
            let mut at = 0;
            let sign = |at: &mut usize| match bytes.get(*at) {
                Some(b'-') => {
                    *at += 1;
                    -1
                }
                Some(b'+') => {
                    *at += 1;
                    1
                }
                _ => 1,
            };
            let number = |at: &mut usize| {
                let start = *at;
                let mut value: i64 = 0;
                while let Some(digit) = bytes.get(*at).filter(|byte| byte.is_ascii_digit()) {
                    value = value.saturating_mul(10).saturating_add(i64::from(digit - b'0'));
                    *at += 1;
                }
                (*at > start).then_some(value)
            };
            let mut a = 0;
            let mut signed = sign(&mut at);
            let mut value = number(&mut at);
            if bytes.get(at) == Some(&b'n') {
                at += 1;
                a = signed * value.unwrap_or(1);
                let skip = |at: &mut usize| {
                    while bytes.get(*at).is_some_and(|byte| is_css_space(*byte)) {
                        *at += 1;
                    }
                };
                skip(&mut at);
                if at < bytes.len() {
                    signed = sign(&mut at);
                    skip(&mut at);
                    value = number(&mut at);
                } else {
                    signed = 0;
                    value = Some(0);
                }
            }
            match value {
                Some(value) if at >= bytes.len() => (a, signed * value),
                _ => return error(format!("n-th rule couldn't be parsed ('{formula}')")),
            }
        }
    };
    // Places are counted from 0 when matching
    let b = b - 1;
    Ok(if b < 0 && a <= 0 {
        Nth::Never
    } else if a == -1 {
        Nth::UpTo(b)
    } else if a == 0 {
        Nth::Exactly(b)
    } else if a == 1 {
        if b < 0 { Nth::Always } else { Nth::From(b) }
    } else {
        let step = a.abs();
        Nth::Step { step, rest: b.rem_euclid(step), b, down: a < 0 }
    })
}

#[cfg(test)]
#[path = "css_test.rs"]
mod tests;
