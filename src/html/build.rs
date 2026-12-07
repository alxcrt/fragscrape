//! From HTML text to a [`Document`]: html5ever builds the tree (the same algorithm parse5
//! follows, the one browsers use), and the finished tree is laid out in document order.

use std::borrow::Cow;
use std::cell::{Cell, Ref, RefCell};

use html5ever::driver::Parser;
use html5ever::tendril::{StrTendril, TendrilSink};
use html5ever::tokenizer::TokenizerOpts;
use html5ever::tree_builder::{ElementFlags, NodeOrText, QuirksMode, TreeBuilderOpts, TreeSink};
use html5ever::{Attribute, LocalName, ParseOpts, QualName, local_name, ns};

use super::{AttrData, AttrNs, Document, Kind, NONE, NodeData, Ns, attr_bit, class_bit};

/// What a node is while the tree is being built.
enum Content {
    Document,
    /// The contents of a `<template>`
    Fragment,
    Element {
        name: QualName,
        attrs: Vec<Attribute>,
        /// The node holding a template's contents
        template: u32,
        /// A MathML `annotation-xml` whose contents are read as HTML
        integration_point: bool,
    },
    Text(StrTendril),
    Comment(StrTendril),
    Doctype(StrTendril),
}

/// A node while the tree is being built: the parser moves nodes about (misplaced table
/// contents, wrongly nested formatting), so the children are a linked list.
struct Raw {
    content: Content,
    /// How far below the document the node was put (not kept up when the parser moves it)
    depth: u32,
    parent: u32,
    prev: u32,
    next: u32,
    first: u32,
    last: u32,
}

/// The tree html5ever builds into.
struct Sink {
    nodes: RefCell<Vec<Raw>>,
    /// The deepest any node was put
    deepest: Cell<u32>,
    /// Running totals used to preallocate `Document` buffers to near-exact capacity
    attr_count: Cell<usize>,
    text_bytes: Cell<usize>,
    value_bytes: Cell<usize>,
}

impl Sink {
    fn new(html_len: usize) -> Self {
        let cap = (html_len / 64).clamp(32, 1 << 20);
        let sink = Self {
            nodes: RefCell::new(Vec::with_capacity(cap)),
            deepest: Cell::new(0),
            attr_count: Cell::new(0),
            text_bytes: Cell::new(0),
            value_bytes: Cell::new(0),
        };
        sink.create(Content::Document);
        sink
    }

    fn create(&self, content: Content) -> u32 {
        let mut nodes = self.nodes.borrow_mut();
        push_raw(&mut nodes, content)
    }

    /// Note how deep `id` lies, now that it is under `parent`.
    fn placed(&self, nodes: &mut [Raw], parent: u32, id: u32) {
        let depth = if parent == NONE { 0 } else { nodes[parent as usize].depth + 1 };
        nodes[id as usize].depth = depth;
        // What a template holds lies as deep as the template itself
        let holds = match &nodes[id as usize].content {
            Content::Element { template, .. } => *template,
            _ => NONE,
        };
        if holds != NONE {
            nodes[holds as usize].depth = depth;
        }
        self.deepest.set(self.deepest.get().max(depth));
    }
}

/// A page nested deeper than this is read no further. The parser asks of every tag what is
/// open around it, so a page costs its tags times its depth to read: a page of 6 MB that is
/// one `<div>` inside another all the way took most of an hour. No page of a source is a
/// tenth as deep (browsers stop nesting at 512 themselves).
pub(super) const MAX_DEPTH: u32 = 256;

/// The parser is given the page in pieces of this size, and after each it is looked at how
/// deep the tree has become: a piece can add only so much depth before that is seen.
const PIECE: usize = 8 * 1024;

/// What the parser builds of `html`: all of it, or as far as [`MAX_DEPTH`] lets it be read.
fn built(mut parser: Parser<Sink>, html: &str) -> (Vec<Raw>, Sizes) {
    let mut rest = html;
    while !rest.is_empty() {
        let mut cut = rest.len().min(PIECE);
        while !rest.is_char_boundary(cut) {
            cut += 1;
        }
        let (piece, after) = rest.split_at(cut);
        parser.process(StrTendril::from_slice(piece));
        if parser.tokenizer.sink.sink.deepest.get() > MAX_DEPTH {
            break;
        }
        rest = after;
    }
    let sizes = Sizes {
        attrs: parser.tokenizer.sink.sink.attr_count.get(),
        text: parser.tokenizer.sink.sink.text_bytes.get(),
        values: parser.tokenizer.sink.sink.value_bytes.get(),
    };
    (parser.finish(), sizes)
}

#[derive(Clone, Copy)]
struct Sizes {
    attrs: usize,
    text: usize,
    values: usize,
}

#[inline]
fn push_raw(nodes: &mut Vec<Raw>, content: Content) -> u32 {
    nodes.push(Raw { content, depth: 0, parent: NONE, prev: NONE, next: NONE, first: NONE, last: NONE });
    (nodes.len() - 1) as u32
}

fn detach(nodes: &mut [Raw], id: u32) {
    let (parent, prev, next) = {
        let node = &nodes[id as usize];
        (node.parent, node.prev, node.next)
    };
    if parent == NONE {
        return;
    }
    if prev == NONE {
        nodes[parent as usize].first = next;
    } else {
        nodes[prev as usize].next = next;
    }
    if next == NONE {
        nodes[parent as usize].last = prev;
    } else {
        nodes[next as usize].prev = prev;
    }
    let node = &mut nodes[id as usize];
    node.parent = NONE;
    node.prev = NONE;
    node.next = NONE;
}

fn append_node(nodes: &mut [Raw], parent: u32, id: u32) {
    detach(nodes, id);
    let last = nodes[parent as usize].last;
    {
        let node = &mut nodes[id as usize];
        node.parent = parent;
        node.prev = last;
    }
    if last == NONE {
        nodes[parent as usize].first = id;
    } else {
        nodes[last as usize].next = id;
    }
    nodes[parent as usize].last = id;
}

fn insert_before(nodes: &mut [Raw], sibling: u32, id: u32) {
    detach(nodes, id);
    let (parent, prev) = {
        let at = &nodes[sibling as usize];
        (at.parent, at.prev)
    };
    {
        let node = &mut nodes[id as usize];
        node.parent = parent;
        node.prev = prev;
        node.next = sibling;
    }
    if prev == NONE {
        nodes[parent as usize].first = id;
    } else {
        nodes[prev as usize].next = id;
    }
    nodes[sibling as usize].prev = id;
}

/// Adds to the text node `at`, when it is one.
fn merged(nodes: &mut [Raw], at: u32, text: &StrTendril) -> bool {
    if at == NONE {
        return false;
    }
    match &mut nodes[at as usize].content {
        Content::Text(existing) => {
            existing.push_tendril(text);
            true
        }
        _ => false,
    }
}

impl TreeSink for Sink {
    type Handle = u32;
    type Output = Vec<Raw>;
    type ElemName<'a> = Ref<'a, QualName>;

    fn finish(self) -> Vec<Raw> {
        self.nodes.into_inner()
    }

    fn parse_error(&self, _msg: Cow<'static, str>) {}

    fn get_document(&self) -> u32 {
        0
    }

    fn elem_name<'a>(&'a self, target: &'a u32) -> Ref<'a, QualName> {
        Ref::map(self.nodes.borrow(), |nodes| match &nodes[*target as usize].content {
            Content::Element { name, .. } => name,
            _ => unreachable!("the parser asks for the name of elements only"),
        })
    }

    fn create_element(&self, name: QualName, attrs: Vec<Attribute>, flags: ElementFlags) -> u32 {
        self.attr_count.set(self.attr_count.get() + attrs.len());
        let val_bytes: usize = attrs.iter().map(|a| a.value.len()).sum();
        self.value_bytes.set(self.value_bytes.get() + val_bytes);
        let mut nodes = self.nodes.borrow_mut();
        let id = push_raw(&mut nodes, Content::Element { name, attrs, template: NONE, integration_point: flags.mathml_annotation_xml_integration_point });
        if flags.template {
            // As cheerio's tree has it: the contents are a node of their own under the template
            let contents = push_raw(&mut nodes, Content::Fragment);
            append_node(&mut nodes, id, contents);
            if let Content::Element { template, .. } = &mut nodes[id as usize].content {
                *template = contents;
            }
        }
        id
    }

    fn create_comment(&self, text: StrTendril) -> u32 {
        self.value_bytes.set(self.value_bytes.get() + text.len());
        self.create(Content::Comment(text))
    }

    fn create_pi(&self, _target: StrTendril, data: StrTendril) -> u32 {
        // HTML has no processing instructions (`<?x?>` is read as a comment before it gets here)
        self.value_bytes.set(self.value_bytes.get() + data.len());
        self.create(Content::Comment(data))
    }

    fn append(&self, parent: &u32, child: NodeOrText<u32>) {
        let mut nodes = self.nodes.borrow_mut();
        match child {
            NodeOrText::AppendNode(id) => {
                append_node(&mut nodes, *parent, id);
                self.placed(&mut nodes, *parent, id);
            }
            NodeOrText::AppendText(text) => {
                self.text_bytes.set(self.text_bytes.get() + text.len());
                let last = nodes[*parent as usize].last;
                if !merged(&mut nodes, last, &text) {
                    let id = push_raw(&mut nodes, Content::Text(text));
                    append_node(&mut nodes, *parent, id);
                }
            }
        }
    }

    fn append_based_on_parent_node(&self, element: &u32, prev_element: &u32, child: NodeOrText<u32>) {
        let has_parent = self.nodes.borrow()[*element as usize].parent != NONE;
        if has_parent {
            self.append_before_sibling(element, child);
        } else {
            self.append(prev_element, child);
        }
    }

    fn append_doctype_to_document(&self, name: StrTendril, _public_id: StrTendril, _system_id: StrTendril) {
        self.value_bytes.set(self.value_bytes.get() + name.len());
        let mut nodes = self.nodes.borrow_mut();
        let id = push_raw(&mut nodes, Content::Doctype(name));
        append_node(&mut nodes, 0, id);
    }

    fn get_template_contents(&self, target: &u32) -> u32 {
        match &self.nodes.borrow()[*target as usize].content {
            Content::Element { template, .. } if *template != NONE => *template,
            _ => *target,
        }
    }

    fn same_node(&self, x: &u32, y: &u32) -> bool {
        x == y
    }

    fn set_quirks_mode(&self, _mode: QuirksMode) {}

    fn append_before_sibling(&self, sibling: &u32, new_node: NodeOrText<u32>) {
        let mut nodes = self.nodes.borrow_mut();
        if nodes[*sibling as usize].parent == NONE {
            return;
        }
        match new_node {
            NodeOrText::AppendNode(id) => {
                insert_before(&mut nodes, *sibling, id);
                let parent = nodes[id as usize].parent;
                self.placed(&mut nodes, parent, id);
            }
            NodeOrText::AppendText(text) => {
                self.text_bytes.set(self.text_bytes.get() + text.len());
                let prev = nodes[*sibling as usize].prev;
                if !merged(&mut nodes, prev, &text) {
                    let id = push_raw(&mut nodes, Content::Text(text));
                    insert_before(&mut nodes, *sibling, id);
                }
            }
        }
    }

    fn add_attrs_if_missing(&self, target: &u32, attrs: Vec<Attribute>) {
        if let Content::Element { attrs: existing, .. } = &mut self.nodes.borrow_mut()[*target as usize].content {
            for attr in attrs {
                if !existing.iter().any(|have| have.name == attr.name) {
                    self.attr_count.set(self.attr_count.get() + 1);
                    self.value_bytes.set(self.value_bytes.get() + attr.value.len());
                    existing.push(attr);
                }
            }
        }
    }

    fn remove_from_parent(&self, target: &u32) {
        detach(&mut self.nodes.borrow_mut(), *target);
    }

    fn reparent_children(&self, node: &u32, new_parent: &u32) {
        let mut nodes = self.nodes.borrow_mut();
        let mut child = nodes[*node as usize].first;
        while child != NONE {
            let next = nodes[child as usize].next;
            append_node(&mut nodes, *new_parent, child);
            child = next;
        }
    }

    fn is_mathml_annotation_xml_integration_point(&self, handle: &u32) -> bool {
        matches!(&self.nodes.borrow()[*handle as usize].content, Content::Element { integration_point: true, .. })
    }

    /// parse5 reads `<template shadowrootmode>` as any other template.
    fn allow_declarative_shadow_roots(&self, _intended_parent: &u32) -> bool {
        false
    }
}

fn options() -> ParseOpts {
    // Scripting counts as enabled, as cheerio sets it: the contents of `<noscript>` are text
    ParseOpts {
        // parse5 keeps a byte order mark at the start as text
        tokenizer: TokenizerOpts { discard_bom: false, ..TokenizerOpts::default() },
        tree_builder: TreeBuilderOpts { scripting_enabled: true, ..TreeBuilderOpts::default() },
    }
}

/// `cheerio.load(html)`
pub(super) fn document(html: &str) -> Document {
    let (raw, sizes) = built(html5ever::parse_document(Sink::new(html.len()), options()), html);
    layout(raw, 0, sizes)
}

/// `cheerio.load(html, null, false)`: the nodes the text stands for inside a `<template>`,
/// which takes any content.
pub(super) fn fragment(html: &str) -> Document {
    let context = QualName::new(None, ns!(html), local_name!("template"));
    let (raw, sizes) = built(html5ever::parse_fragment(Sink::new(html.len()), options(), context, Vec::new(), true), html);
    // The parser hangs what it read under an `html` element of its own making
    let holder = {
        let mut child = raw[0].first;
        while child != NONE && !matches!(raw[child as usize].content, Content::Element { .. }) {
            child = raw[child as usize].next;
        }
        child
    };
    layout(raw, if holder == NONE { 0 } else { holder }, sizes)
}

/// Whether `name` is a key JavaScript keeps before all others in an object: "0", "7", "42".
fn is_array_index(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 10
        && name.bytes().all(|b| b.is_ascii_digit())
        && (name == "0" || !name.starts_with('0'))
        && name.parse::<u64>().is_ok_and(|n| n < 4_294_967_295)
}

/// Lay the built tree out in document order, with the children of `holder` as the
/// document's own.
fn layout(mut raw: Vec<Raw>, holder: u32, sizes: Sizes) -> Document {
    let mut doc = Document {
        nodes: Vec::with_capacity(raw.len()),
        attrs: Vec::with_capacity(sizes.attrs),
        text: String::with_capacity(sizes.text),
        values: String::with_capacity(sizes.values),
        fragments: false,
    };
    doc.nodes.push(NodeData {
        kind: Kind::Document,
        ns: Ns::Html,
        attr_bits: 0,
        class_bits: 0,
        parent: NONE,
        prev: NONE,
        end: 1,
        text_at: 0,
        name: LocalName::default(),
        range: (0, 0),
    });
    // The nodes whose children are being laid out, and the last child laid out for each
    let mut open: Vec<u32> = vec![0];
    let mut last_child: Vec<u32> = vec![NONE];
    let mut cursor = raw[holder as usize].first;
    while cursor != NONE {
        let id = doc.nodes.len() as u32;
        let parent = *open.last().expect("the document stays open until the end");
        let prev = last_child.last_mut().expect("as deep as `open`");
        let mut node = NodeData {
            kind: Kind::Comment,
            ns: Ns::Html,
            attr_bits: 0,
            class_bits: 0,
            parent,
            prev: *prev,
            end: id + 1,
            text_at: doc.text.len() as u32,
            name: LocalName::default(),
            range: (0, 0),
        };
        *prev = id;
        match std::mem::replace(&mut raw[cursor as usize].content, Content::Document) {
            Content::Element { name, attrs, .. } => {
                node.kind = Kind::Element;
                node.ns = namespace_of(&name);
                let (range, attr_bits, class_bits) = lay_attrs(&mut doc, attrs);
                node.range = range;
                node.attr_bits = attr_bits;
                node.class_bits = class_bits;
                node.name = name.local;
            }
            Content::Text(text) => {
                node.kind = Kind::Text;
                doc.text.push_str(&text);
            }
            Content::Comment(text) => {
                node.range = stored(&mut doc.values, &text);
            }
            Content::Doctype(name) => {
                node.kind = Kind::Doctype;
                node.range = stored(&mut doc.values, &name);
            }
            Content::Fragment => {
                node.kind = Kind::Fragment;
                doc.fragments = true;
            }
            Content::Document => node.kind = Kind::Fragment,
        }
        doc.nodes.push(node);
        let first = raw[cursor as usize].first;
        if first != NONE {
            open.push(id);
            last_child.push(NONE);
            cursor = first;
            continue;
        }
        // The next node in document order: a sibling, or a sibling of the nearest parent that has one
        loop {
            let next = raw[cursor as usize].next;
            if next != NONE {
                cursor = next;
                break;
            }
            cursor = raw[cursor as usize].parent;
            if cursor == holder || cursor == NONE {
                cursor = NONE;
                break;
            }
            let closed = open.pop().expect("a parent was opened before its children");
            last_child.pop();
            doc.nodes[closed as usize].end = doc.nodes.len() as u32;
        }
    }
    let end = doc.nodes.len() as u32;
    for closed in open {
        doc.nodes[closed as usize].end = end;
    }
    // Only shrink if actual usage is substantially smaller than tracked capacity (e.g. truncated parse)
    if doc.text.capacity() > doc.text.len() + (doc.text.len() >> 2) + 4096 {
        doc.text.shrink_to_fit();
    }
    if doc.values.capacity() > doc.values.len() + (doc.values.len() >> 2) + 4096 {
        doc.values.shrink_to_fit();
    }
    doc
}

fn namespace_of(name: &QualName) -> Ns {
    if name.ns == ns!(html) {
        Ns::Html
    } else if name.ns == ns!(svg) {
        Ns::Svg
    } else if name.ns == ns!(mathml) {
        Ns::MathMl
    } else {
        Ns::Other
    }
}

fn stored(values: &mut String, text: &str) -> (u32, u32) {
    let start = values.len() as u32;
    values.push_str(text);
    (start, values.len() as u32)
}

#[inline]
const fn ascii_space(b: u8) -> bool {
    matches!(b, b'\t' | b'\n' | 0x0B | 0x0C | b'\r' | b' ')
}

#[inline]
fn class_bloom(value: &str) -> u32 {
    if !value.is_ascii() {
        return u32::MAX;
    }
    let mut bits = 0u32;
    for part in value.as_bytes().split(|&b| ascii_space(b)) {
        if !part.is_empty() {
            bits |= class_bit(part);
        }
    }
    bits
}

/// An element's attributes, in the order cheerio keeps them: as written, a name that
/// came twice under different prefixes (`xlink:href` and `href` on an SVG element) once,
/// in its first place with its last value, and names that are whole numbers first.
fn lay_attrs(doc: &mut Document, attrs: Vec<Attribute>) -> ((u32, u32), u16, u32) {
    let start = doc.attrs.len();
    let mut prefixed = false;
    let mut numbered = false;
    let mut attr_bits = 0u16;
    let mut class_bits = 0u32;
    for attr in attrs {
        let ns = if attr.name.ns == ns!() {
            AttrNs::None
        } else if attr.name.ns == ns!(xlink) {
            AttrNs::Xlink
        } else if attr.name.ns == ns!(xml) {
            AttrNs::Xml
        } else {
            AttrNs::Xmlns
        };
        let value = stored(&mut doc.values, &attr.value);
        let is_class = attr.name.local == local_name!("class");
        attr_bits |= attr_bit(&attr.name.local);
        prefixed |= ns != AttrNs::None;
        if prefixed && let Some(same) = doc.attrs[start..].iter_mut().find(|have| have.name == attr.name.local) {
            same.value = value;
            same.ns = ns;
            if is_class {
                class_bits = u32::MAX;
            }
            continue;
        }
        if is_class {
            class_bits |= class_bloom(&attr.value);
        }
        numbered |= attr.name.local.as_bytes().first().is_some_and(u8::is_ascii_digit);
        doc.attrs.push(AttrData { name: attr.name.local, ns, value });
    }
    if numbered {
        let own = &mut doc.attrs[start..];
        // Stable: the others keep their order after the numbers
        own.sort_by_key(|attr| if is_array_index(&attr.name) { (0, attr.name.parse::<u64>().unwrap_or(0)) } else { (1, 0) });
    }
    ((start as u32, doc.attrs.len() as u32), attr_bits, class_bits)
}
