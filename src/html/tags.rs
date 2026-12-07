//! A page read as a stream of start tags, never built as a document: what htmlparser2's
//! `Parser` with an `onopentag` handler does.
//!
//! The largest listings are over 20 MB. Building such a page took the TypeScript service
//! over a second and a gigabyte; reading its tags is one pass over the text that keeps
//! nothing.
//!
//! The states and their quirks are htmlparser2's tokenizer's (version 10), not the HTML
//! standard's, so that what was a tag there is a tag here: `<tmp>` starts an `<xmp>`-like
//! run of raw text, `<!x>` runs to the next `>`, an unquoted value ends only at white
//! space or `>`.

use std::borrow::Cow;

use html5ever::data::NAMED_ENTITIES;
use memchr::memchr;

/// An attribute as it stands in the text.
#[derive(Clone, Copy)]
struct RawAttr {
    name: (usize, usize),
    /// `None`: the attribute was written without a value
    value: Option<(usize, usize)>,
}

/// A start tag (`<a href="...">`), read on demand: nothing is copied, lower-cased or
/// decoded until asked for.
pub struct OpenTag<'h, 't> {
    html: &'h str,
    name: (usize, usize),
    attrs: &'t [RawAttr],
}

impl<'h> OpenTag<'h, '_> {
    /// The tag's name in lower case, as `onopentag` receives it.
    pub fn name(&self) -> Cow<'h, str> {
        lower(&self.html[self.name.0..self.name.1])
    }

    /// Whether the tag's name is `name` (given in lower case).
    pub fn is(&self, name: &str) -> bool {
        same_name(&self.html[self.name.0..self.name.1], name)
    }

    /// `attrs[name]`: the value of the attribute of that name (given in lower case), with
    /// its entities decoded; an empty text when it was written without a value; `None`
    /// when the tag has no such attribute. Of two with one name the first counts.
    pub fn attr(&self, name: &str) -> Option<Cow<'h, str>> {
        let attr = self.attrs.iter().find(|attr| same_name(&self.html[attr.name.0..attr.name.1], name))?;
        Some(attr.value.map_or(Cow::Borrowed(""), |(start, end)| decode_attribute(&self.html[start..end])))
    }

    /// Every attribute, name in lower case and value decoded, in the order written
    /// (a name written twice appears twice: the first is the one that counts).
    pub fn attrs(&self) -> impl Iterator<Item = (Cow<'h, str>, Cow<'h, str>)> + '_ {
        self.attrs.iter().map(|attr| {
            (lower(&self.html[attr.name.0..attr.name.1]), attr.value.map_or(Cow::Borrowed(""), |(start, end)| decode_attribute(&self.html[start..end])))
        })
    }
}

/// `text.toLowerCase()`
fn lower(text: &str) -> Cow<'_, str> {
    if text.is_ascii() {
        if text.bytes().any(|byte| byte.is_ascii_uppercase()) { Cow::Owned(text.to_ascii_lowercase()) } else { Cow::Borrowed(text) }
    } else {
        Cow::Owned(text.to_lowercase())
    }
}

/// `written.toLowerCase() === name`
fn same_name(written: &str, name: &str) -> bool {
    if written.len() == name.len() && written.bytes().zip(name.bytes()).all(|(have, want)| have.is_ascii() && have.to_ascii_lowercase() == want) {
        return true;
    }
    !written.is_ascii() && written.to_lowercase() == name
}

const fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\n' | b'\t' | 0x0C | b'\r')
}

const fn ends_tag_section(byte: u8) -> bool {
    matches!(byte, b'/' | b'>') || is_space(byte)
}

/// The tokenizer's states that matter for finding tags.
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Text,
    BeforeTagName,
    InTagName,
    InSelfClosingTag,
    BeforeClosingTagName,
    InClosingTagName,
    AfterClosingTagName,
    BeforeAttributeName,
    InAttributeName,
    AfterAttributeName,
    BeforeAttributeValue,
    InAttributeValueDq,
    InAttributeValueSq,
    InAttributeValueNq,
    BeforeDeclaration,
    /// Also a processing instruction and a "special comment" (`</3>`): all run to the next `>`
    InDeclaration,
    BeforeComment,
    CdataSequence,
    InCommentLike,
    BeforeSpecialS,
    BeforeSpecialT,
    SpecialStartSequence,
    InSpecialTag,
}

const CDATA: &[u8] = b"CDATA[";
const CDATA_END: &[u8] = b"]]>";
const COMMENT_END: &[u8] = b"-->";
const SCRIPT_END: &[u8] = b"</script";
const STYLE_END: &[u8] = b"</style";
const TITLE_END: &[u8] = b"</title";
const TEXTAREA_END: &[u8] = b"</textarea";
const XMP_END: &[u8] = b"</xmp";

/// Calls `on_tag` for every start tag of `html`, in order, as htmlparser2's `Parser` calls
/// `onopentag` (self-closing tags included; a tag the text ends in the middle of is none).
///
/// Not reported: the `<p>` and `<br>` that parser makes up for a stray `</p>` or `</br>`
/// (they are written nowhere and have no attributes).
pub fn open_tags<'h>(html: &'h str, mut on_tag: impl FnMut(&OpenTag<'h, '_>)) {
    open_tags_while(html, |tag| {
        on_tag(tag);
        true
    });
}

/// Like [`open_tags`], stopping immediately once `on_tag` returns `false`.
pub fn open_tags_while<'h>(html: &'h str, mut on_tag: impl FnMut(&OpenTag<'h, '_>) -> bool) {
    let bytes = html.as_bytes();
    let len = bytes.len();
    let mut attrs: Vec<RawAttr> = Vec::with_capacity(16);
    let mut state = State::Text;
    // Where the tag name, attribute name or value being read began
    let mut section = 0;
    let mut name = (0, 0);
    let mut attr_name = (0, 0);
    // Inside <script>, <style>, <title>, <textarea>, <xmp>: text up to the matching end tag
    let mut special = false;
    let mut sequence: &[u8] = COMMENT_END;
    let mut matched = 0;
    let mut index = 0;
    // The first place at or after `from` where `byte` stands, or the end
    let seek = |from: usize, byte: u8| memchr(byte, &bytes[from.min(len)..]).map_or(len, |found| from + found);

    while index < len {
        let c = bytes[index];
        match state {
            State::Text => {
                index = seek(index, b'<');
                state = State::BeforeTagName;
            }
            State::BeforeTagName => match c {
                b'!' => state = State::BeforeDeclaration,
                b'?' => state = State::InDeclaration,
                b'/' => state = State::BeforeClosingTagName,
                _ if c.is_ascii_alphabetic() => {
                    section = index;
                    state = match c | 0x20 {
                        b's' => State::BeforeSpecialS,
                        b't' | b'x' => State::BeforeSpecialT,
                        _ => State::InTagName,
                    };
                }
                _ => {
                    state = State::Text;
                    continue;
                }
            },
            State::InTagName => {
                while index < len && !ends_tag_section(bytes[index]) {
                    index += 1;
                }
                if index < len {
                    name = (section, index);
                    attrs.clear();
                    state = State::BeforeAttributeName;
                    continue;
                }
            }
            State::BeforeSpecialS => {
                let (found, end) = match c | 0x20 {
                    b'c' => (true, SCRIPT_END),
                    b't' => (true, STYLE_END),
                    _ => (false, sequence),
                };
                if found {
                    special = true;
                    sequence = end;
                    matched = 4;
                    state = State::SpecialStartSequence;
                } else {
                    state = State::InTagName;
                    continue;
                }
            }
            State::BeforeSpecialT => {
                let (found, end) = match c | 0x20 {
                    b'i' => (true, TITLE_END),
                    b'e' => (true, TEXTAREA_END),
                    b'm' => (true, XMP_END),
                    _ => (false, sequence),
                };
                if found {
                    special = true;
                    sequence = end;
                    matched = 4;
                    state = State::SpecialStartSequence;
                } else {
                    state = State::InTagName;
                    continue;
                }
            }
            State::SpecialStartSequence => {
                let at_end = matched == sequence.len();
                let fits = if at_end { ends_tag_section(c) } else { (c | 0x20) == sequence[matched] };
                if fits && !at_end {
                    matched += 1;
                } else {
                    if !fits {
                        special = false;
                    }
                    matched = 0;
                    state = State::InTagName;
                    continue;
                }
            }
            State::InSpecialTag => {
                if matched == sequence.len() {
                    if c == b'>' || is_space(c) {
                        special = false;
                        state = State::InClosingTagName;
                        continue;
                    }
                    matched = 0;
                }
                if (c | 0x20) == sequence[matched] {
                    matched += 1;
                } else if matched == 0 {
                    // Inside <title> the tokenizer goes character by character (it decodes
                    // entities there); the result is the same as jumping to the next `<`
                    index = seek(index + 1, b'<');
                    if index < len {
                        matched = 1;
                    }
                } else {
                    matched = usize::from(c == b'<');
                }
            }
            State::BeforeAttributeName => match c {
                b'>' => {
                    if !on_tag(&OpenTag { html, name, attrs: &attrs }) {
                        return;
                    }
                    if special {
                        state = State::InSpecialTag;
                        matched = 0;
                    } else {
                        state = State::Text;
                    }
                }
                b'/' => state = State::InSelfClosingTag,
                _ if is_space(c) => {}
                _ => {
                    section = index;
                    state = State::InAttributeName;
                }
            },
            State::InSelfClosingTag => {
                if c == b'>' {
                    if !on_tag(&OpenTag { html, name, attrs: &attrs }) {
                        return;
                    }
                    state = State::Text;
                    special = false;
                } else if !is_space(c) {
                    state = State::BeforeAttributeName;
                    continue;
                }
            }
            State::InAttributeName => {
                while index < len && bytes[index] != b'=' && !ends_tag_section(bytes[index]) {
                    index += 1;
                }
                if index < len {
                    attr_name = (section, index);
                    state = State::AfterAttributeName;
                    continue;
                }
            }
            State::AfterAttributeName => match c {
                b'=' => state = State::BeforeAttributeValue,
                b'/' | b'>' => {
                    attrs.push(RawAttr { name: attr_name, value: None });
                    state = State::BeforeAttributeName;
                    continue;
                }
                _ if is_space(c) => {}
                _ => {
                    attrs.push(RawAttr { name: attr_name, value: None });
                    section = index;
                    state = State::InAttributeName;
                }
            },
            State::BeforeAttributeValue => match c {
                b'"' => {
                    section = index + 1;
                    state = State::InAttributeValueDq;
                }
                b'\'' => {
                    section = index + 1;
                    state = State::InAttributeValueSq;
                }
                _ if is_space(c) => {}
                _ => {
                    section = index;
                    state = State::InAttributeValueNq;
                    continue;
                }
            },
            State::InAttributeValueDq | State::InAttributeValueSq => {
                index = seek(index, if state == State::InAttributeValueDq { b'"' } else { b'\'' });
                if index < len {
                    attrs.push(RawAttr { name: attr_name, value: Some((section, index)) });
                    state = State::BeforeAttributeName;
                }
            }
            State::InAttributeValueNq => {
                while index < len && !is_space(bytes[index]) && bytes[index] != b'>' {
                    index += 1;
                }
                if index < len {
                    attrs.push(RawAttr { name: attr_name, value: Some((section, index)) });
                    state = State::BeforeAttributeName;
                    continue;
                }
            }
            State::BeforeClosingTagName => {
                if c == b'>' {
                    state = State::Text;
                } else if !is_space(c) {
                    state = if c.is_ascii_alphabetic() { State::InClosingTagName } else { State::InDeclaration };
                }
            }
            State::InClosingTagName => {
                if c == b'>' || is_space(c) {
                    state = State::AfterClosingTagName;
                    continue;
                }
            }
            State::AfterClosingTagName | State::InDeclaration => {
                index = seek(index, b'>');
                state = State::Text;
            }
            State::BeforeDeclaration => {
                if c == b'[' {
                    state = State::CdataSequence;
                    matched = 0;
                } else {
                    state = if c == b'-' { State::BeforeComment } else { State::InDeclaration };
                }
            }
            State::BeforeComment => {
                if c == b'-' {
                    state = State::InCommentLike;
                    sequence = COMMENT_END;
                    // `<!-->` is a whole comment
                    matched = 2;
                } else {
                    state = State::InDeclaration;
                }
            }
            State::CdataSequence => {
                if c == CDATA[matched] {
                    matched += 1;
                    if matched == CDATA.len() {
                        state = State::InCommentLike;
                        sequence = CDATA_END;
                        matched = 0;
                    }
                } else {
                    matched = 0;
                    state = State::InDeclaration;
                    continue;
                }
            }
            State::InCommentLike => {
                if c == sequence[matched] {
                    matched += 1;
                    if matched == sequence.len() {
                        matched = 0;
                        state = State::Text;
                    }
                } else if matched == 0 {
                    index = seek(index + 1, sequence[0]);
                    if index < len {
                        matched = 1;
                    }
                } else if c != sequence[matched - 1] {
                    matched = 0;
                }
            }
        }
        index += 1;
    }
}

// ---------- entities in attribute values ----------

/// What a numeric reference stands for (the `entities` package's `replaceCodePoint`).
fn replaced(code: u32) -> char {
    const C1: [u32; 32] = [
        8364, 129, 8218, 402, 8222, 8230, 8224, 8225, 710, 8240, 352, 8249, 338, 141, 381, 143, 144, 8216, 8217, 8220, 8221, 8226, 8211, 8212, 732, 8482, 353,
        8250, 339, 157, 382, 376,
    ];
    let code = match code {
        0 => 0xFFFD,
        128..=159 => C1[(code - 128) as usize],
        _ => code,
    };
    char::from_u32(code).unwrap_or('\u{fffd}')
}

/// An attribute value with its character references decoded, as htmlparser2 decodes them
/// (the `entities` package in its attribute mode, which is the HTML standard's rule: a
/// named reference without its `;` stays as written when a letter, a digit or `=` follows).
fn decode_attribute(raw: &str) -> Cow<'_, str> {
    let Some(first) = memchr(b'&', raw.as_bytes()) else { return Cow::Borrowed(raw) };
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut copied = 0;
    let mut at = first;
    loop {
        // `at` is at an `&`
        let (consumed, first_char, second_char) = reference(&raw[at + 1..]);
        if consumed > 0 {
            out.push_str(&raw[copied..at]);
            out.push(first_char);
            if let Some(second) = second_char {
                out.push(second);
            }
            at += 1 + consumed;
            copied = at;
        } else {
            at += 1;
        }
        match memchr(b'&', &bytes[at..]) {
            Some(next) => at += next,
            None => break,
        }
    }
    out.push_str(&raw[copied..]);
    Cow::Owned(out)
}

/// The character reference `rest` starts with (after the `&`): how many bytes it takes
/// (0 when there is none) and the one or two characters it stands for.
fn reference(rest: &str) -> (usize, char, Option<char>) {
    const NOTHING: (usize, char, Option<char>) = (0, '\0', None);
    let bytes = rest.as_bytes();
    if bytes.first() == Some(&b'#') {
        let hex = matches!(bytes.get(1), Some(b'x' | b'X'));
        let start = if hex { 2 } else { 1 };
        let mut at = start;
        let mut code: u32 = 0;
        while let Some(digit) = bytes.get(at).and_then(|&byte| (byte as char).to_digit(if hex { 16 } else { 10 })) {
            // Past the last code point every number is the same wrong one
            code = code.saturating_mul(if hex { 16 } else { 10 }).saturating_add(digit).min(0x11_0000);
            at += 1;
        }
        if at == start {
            return NOTHING;
        }
        if bytes.get(at) == Some(&b';') {
            at += 1;
        }
        return (at, replaced(code), None);
    }
    // The longest name that is a reference; every beginning of a name is in the table
    let mut found: Option<(usize, (u32, u32))> = None;
    let mut end = 0;
    while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b';') {
        end += 1;
        // Every inspected byte is ASCII, so `&rest[..end]` is always a valid UTF-8 slice
        let Some(&value) = NAMED_ENTITIES.get(&rest[..end]) else { break };
        if value.0 != 0 {
            found = Some((end, value));
        }
        if bytes[end - 1] == b';' {
            break;
        }
    }
    let Some((taken, (first, second))) = found else { return NOTHING };
    if bytes[taken - 1] != b';' && bytes.get(taken).is_some_and(|&next| next == b'=' || next.is_ascii_alphanumeric()) {
        return NOTHING;
    }
    let (Some(first), second) = (char::from_u32(first), char::from_u32(second).filter(|_| second != 0)) else { return NOTHING };
    (taken, first, second)
}

#[cfg(test)]
#[path = "tags_test.rs"]
mod tests;
