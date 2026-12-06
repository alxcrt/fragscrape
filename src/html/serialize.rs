//! Writing a tree out as HTML again, as parse5 writes it (cheerio's `.html()`).

use super::{AttrNs, Document, Kind, Ns};

/// Elements that have no end tag.
const VOID: [&str; 18] =
    ["area", "base", "basefont", "bgsound", "br", "col", "embed", "frame", "hr", "img", "input", "keygen", "link", "meta", "param", "source", "track", "wbr"];

/// Elements whose text is written as it is (`noscript` because scripting counts as enabled).
const RAW_TEXT: [&str; 8] = ["style", "script", "xmp", "iframe", "noembed", "noframes", "plaintext", "noscript"];

/// What stands inside the node `id`.
pub(super) fn inner(doc: &Document, id: u32) -> String {
    let mut out = String::new();
    write(doc, id + 1, doc.node(id).end, &mut out);
    out
}

/// The node `id` itself.
pub(super) fn outer(doc: &Document, id: u32) -> String {
    let mut out = String::new();
    write(doc, id, doc.node(id).end, &mut out);
    out
}

fn end_tag(doc: &Document, id: u32, out: &mut String) {
    out.push_str("</");
    out.push_str(&doc.node(id).name);
    out.push('>');
}

/// The nodes numbered `from` up to `to`, which are whole trees one after the other. A
/// loop, not a function calling itself: a page may nest as deep as it likes.
fn write(doc: &Document, from: u32, to: u32, out: &mut String) {
    // The elements whose end tags are still to come
    let mut open: Vec<u32> = Vec::new();
    let mut id = from;
    while id < to {
        while let Some(&last) = open.last()
            && doc.node(last).end <= id
        {
            end_tag(doc, last, out);
            open.pop();
        }
        let data = doc.node(id);
        match data.kind {
            // A document inside the tree (a template's contents) is written as its children
            Kind::Document | Kind::Fragment => {}
            Kind::Element => {
                let name = &*data.name;
                out.push('<');
                out.push_str(name);
                for attr in doc.attrs_of(id) {
                    out.push(' ');
                    match attr.ns {
                        AttrNs::None => {}
                        AttrNs::Xml => out.push_str("xml:"),
                        AttrNs::Xlink => out.push_str("xlink:"),
                        AttrNs::Xmlns => {
                            if &*attr.name != "xmlns" {
                                out.push_str("xmlns:");
                            }
                        }
                    }
                    out.push_str(&attr.name);
                    out.push_str("=\"");
                    escape(doc.value(attr.value), true, out);
                    out.push('"');
                }
                out.push('>');
                if data.ns == Ns::Html && VOID.contains(&name) {
                    id = data.end;
                    continue;
                }
                open.push(id);
            }
            Kind::Text => {
                let parent = doc.node(data.parent);
                let text = doc.text_of(id);
                if parent.kind == Kind::Element && parent.ns == Ns::Html && RAW_TEXT.contains(&&*parent.name) {
                    out.push_str(text);
                } else {
                    escape(text, false, out);
                }
            }
            Kind::Comment => {
                out.push_str("<!--");
                out.push_str(doc.value(data.range));
                out.push_str("-->");
            }
            Kind::Doctype => {
                out.push_str("<!DOCTYPE ");
                out.push_str(doc.value(data.range));
                out.push('>');
            }
        }
        id += 1;
    }
    while let Some(last) = open.pop() {
        end_tag(doc, last, out);
    }
}

/// `&`, the no-break space, and `"` in an attribute or `<` and `>` in text, as entities.
fn escape(text: &str, attribute: bool, out: &mut String) {
    let mut from = 0;
    for (at, c) in text.char_indices() {
        let entity = match c {
            '&' => "&amp;",
            '\u{a0}' => "&nbsp;",
            '"' if attribute => "&quot;",
            '<' if !attribute => "&lt;",
            '>' if !attribute => "&gt;",
            _ => continue,
        };
        out.push_str(&text[from..at]);
        out.push_str(entity);
        from = at + c.len_utf8();
    }
    out.push_str(&text[from..]);
}
