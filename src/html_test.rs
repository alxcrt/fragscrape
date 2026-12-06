use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::*;
use crate::js;

// ---------- against the oracle: tests/golden/html, made by tools/golden/html.cjs ----------

/// The cases of a golden file. With `HTML_GOLDEN` set to a folder, the file of that name
/// there is read instead: tools/golden/html.cjs writes a far larger set than is kept here
/// when asked (see its head).
fn golden(name: &str, kept: &str) -> Vec<Value> {
    let text = std::env::var("HTML_GOLDEN")
        .map_or_else(|_| kept.to_owned(), |folder| std::fs::read_to_string(format!("{folder}/{name}")).expect("the golden file of that folder"));
    serde_json::from_str(&text).expect("the golden file is JSON")
}

fn load(input: &Value) -> Document {
    let html = input["html"].as_str().expect("html");
    if input["fragment"].as_bool().expect("fragment") { Document::parse_fragment(html) } else { Document::parse(html) }
}

/// The tree as tools/golden/html.cjs writes it: a line for each node.
fn tree(doc: &Document) -> Vec<String> {
    let mut depths: Vec<usize> = Vec::with_capacity(doc.nodes.len());
    let mut lines = Vec::with_capacity(doc.nodes.len());
    for (id, node) in doc.nodes.iter().enumerate() {
        let id = u32::try_from(id).expect("a node number");
        let depth = if node.parent == NONE { 0 } else { depths[node.parent as usize] + 1 };
        depths.push(depth);
        let line = match node.kind {
            Kind::Document => "document".to_owned(),
            Kind::Fragment => "fragment".to_owned(),
            Kind::Text => format!("text {}", json!(doc.text_of(id))),
            Kind::Comment => format!("comment {}", json!(doc.value(node.range))),
            Kind::Doctype => format!("doctype {}", json!(doc.value(node.range))),
            Kind::Element => {
                let ns = match node.ns {
                    Ns::Html => "html",
                    Ns::Svg => "svg",
                    Ns::MathMl => "math",
                    Ns::Other => "other",
                };
                let attrs: Vec<(String, &str)> = doc
                    .attrs_of(id)
                    .iter()
                    .map(|attr| {
                        let prefix = match attr.ns {
                            AttrNs::None => "",
                            AttrNs::Xlink => "xlink:",
                            AttrNs::Xml => "xml:",
                            AttrNs::Xmlns if &*attr.name == "xmlns" => "",
                            AttrNs::Xmlns => "xmlns:",
                        };
                        (format!("{prefix}{}", &*attr.name), doc.value(attr.value))
                    })
                    .collect();
                format!("{ns} {} {}", &*node.name, json!(attrs))
            }
        };
        lines.push(format!("{depth} {line}"));
    }
    lines
}

/// Fails with the first differences found, and how many there were.
fn report(what: &str, total: usize, differences: &[String]) {
    if let Ok(path) = std::env::var("HTML_DIFFERENCES") {
        std::fs::write(format!("{path}.{}", what), differences.join("\n")).expect("written");
    }
    assert!(
        differences.is_empty(),
        "{} of {total} {what} differ; the first:\n{}",
        differences.len(),
        differences.iter().take(12).cloned().collect::<Vec<_>>().join("\n")
    );
}

#[test]
fn every_text_becomes_the_tree_parse5_makes_of_it() {
    let cases = golden("trees.json", include_str!("../tests/golden/html/trees.json"));
    assert!(cases.len() > 600);
    let mut differences = Vec::new();
    for case in &cases {
        let (input, output) = (&case["input"], &case["output"]);
        let doc = load(input);
        let want: Vec<&str> = output["tree"].as_array().expect("tree").iter().map(|line| line.as_str().expect("line")).collect();
        let got = tree(&doc);
        if got != want {
            let at = got.iter().zip(&want).position(|(got, want)| got != want).unwrap_or(got.len().min(want.len()));
            differences.push(format!(
                "{} [tree]\n  html: {:?}\n  line {at}: got {:?}, want {:?}",
                input["name"],
                input["html"].as_str().unwrap_or_default(),
                got.get(at),
                want.get(at)
            ));
            continue;
        }
        if doc.text() != output["text"].as_str().expect("text") {
            differences.push(format!("{} [text]: got {:?}, want {}", input["name"], doc.text(), output["text"]));
        }
        if doc.html() != output["html"].as_str().expect("html") {
            differences.push(format!("{} [html]:\n  got  {:?}\n  want {}", input["name"], doc.html(), output["html"]));
        }
    }
    report("pages", cases.len(), &differences);
}

/// A chain of calls as tools/golden/html.cjs writes them (`$ div.a => find span => text`)
/// and its answer; `{"refused": true}` when a selector in it is refused.
fn run(doc: &Document, chain: &str) -> Value {
    let refused = json!({ "refused": true });
    let ids = |selection: &Selection| Value::from(selection.iter().map(|node| node.id.to_string()).collect::<Vec<_>>().join(" "));
    let mut at = doc.root().selection();
    for call in chain.split(" => ") {
        let (name, arg) = call.split_once(' ').unwrap_or((call, ""));
        let selector = || Selector::parse(arg);
        at = match name {
            "$" => match selector() {
                Ok(selector) => doc.select(&selector),
                Err(_) => return refused,
            },
            "root" => doc.root().selection(),
            "find" | "filter" | "not" | "closest" | "has" => match (name, selector()) {
                (_, Err(_)) => return refused,
                ("find", Ok(selector)) => at.find(&selector),
                ("filter", Ok(selector)) => at.filter(&selector),
                ("not", Ok(selector)) => at.not(&selector),
                ("closest", Ok(selector)) => at.closest(&selector),
                (_, Ok(selector)) => at.has(&selector),
            },
            "children" => at.children(),
            "contents" => at.contents(),
            "parent" => at.parent(),
            "parents" => at.parents(),
            "next" => at.next(),
            "prev" => at.prev(),
            "nextAll" => at.next_all(),
            "prevAll" => at.prev_all(),
            "siblings" => at.siblings(),
            "first" => at.first(),
            "last" => at.last(),
            "eq" => at.eq(arg.parse().expect("a place")),
            "slice" => {
                let (from, to) = arg.split_once(' ').expect("two places");
                at.slice(from.parse::<usize>().expect("from")..to.parse::<usize>().expect("to"))
            }
            "texts" => at.filter_by(Node::is_text),
            "ids" => return ids(&at),
            "len" => return json!(at.len()),
            "text" => return json!(at.text()),
            "html" => return json!(at.html()),
            "outer" => return json!(at.outer_html()),
            "attr" => return json!(at.attr(arg)),
            "hasClass" => return json!(at.has_class(arg)),
            "is" => {
                return match selector() {
                    Ok(selector) => json!(at.is(&selector)),
                    Err(_) => refused,
                };
            }
            "names" => return json!(at.iter().map(Node::name).collect::<Vec<_>>().join(" ")),
            "data" => return json!(at.iter().map(|node| (node.is_text() || node.is_comment()).then(|| node.data())).collect::<Vec<_>>()),
            "each" => return json!(at.iter().map(|node| json!([node.text(), node.attr("class"), node.html()]).to_string()).collect::<Vec<_>>()),
            "without" => {
                return match selector() {
                    Ok(selector) => json!(at.text_without(&selector)),
                    Err(_) => refused,
                };
            }
            _ => panic!("no call named {name}"),
        };
    }
    panic!("the chain {chain:?} ends without an answer")
}

#[test]
fn every_chain_of_calls_answers_as_cheerio_does() {
    let cases = golden("queries.json", include_str!("../tests/golden/html/queries.json"));
    let mut differences = Vec::new();
    let mut total = 0;
    for case in &cases {
        let (input, output) = (&case["input"], case["output"].as_array().expect("answers"));
        let doc = load(input);
        let chains = input["chains"].as_array().expect("chains");
        assert_eq!(chains.len(), output.len());
        for (chain, want) in chains.iter().zip(output) {
            total += 1;
            let chain = chain.as_str().expect("a chain");
            let got = run(&doc, chain);
            if got != *want {
                differences.push(format!("{} | {chain}\n  html: {:?}\n  got  {got}\n  want {want}", input["name"], input["html"].as_str().unwrap_or_default()));
            }
        }
    }
    assert!(total > 20_000, "{total} chains");
    report("chains", total, &differences);
}

#[test]
fn the_start_tags_of_a_text_are_those_htmlparser2_reports() {
    let cases = golden("tags.json", include_str!("../tests/golden/html/tags.json"));
    assert!(cases.len() > 1500);
    let mut differences = Vec::new();
    for case in &cases {
        let html = case["input"].as_str().expect("html");
        // Each tag: its name, then its attributes' names and values in turn
        let want: Vec<(String, BTreeMap<String, String>)> = case["output"]
            .as_array()
            .expect("tags")
            .iter()
            .map(|tag| {
                let parts: Vec<String> = serde_json::from_str(tag.as_str().expect("a tag")).expect("a tag's parts");
                (parts[0].clone(), parts[1..].chunks(2).map(|pair| (pair[0].clone(), pair[1].clone())).collect())
            })
            .collect();
        let mut got: Vec<(String, BTreeMap<String, String>)> = Vec::new();
        let mut asked_alike = true;
        open_tags(html, |tag| {
            let mut attrs = BTreeMap::new();
            for (name, value) in tag.attrs() {
                // Asking for one attribute gives the first of that name
                attrs.entry(name.into_owned()).or_insert_with(|| value.into_owned());
            }
            asked_alike &= attrs.iter().all(|(name, value)| tag.attr(name).as_deref() == Some(value.as_str()))
                && tag.attr("no-such-attribute").is_none()
                && tag.is(&tag.name());
            got.push((tag.name().into_owned(), attrs));
        });
        if got != want || !asked_alike {
            let at = got.iter().zip(&want).position(|(got, want)| got != want).unwrap_or(got.len().min(want.len()));
            differences.push(format!(
                "{html:?}\n  tag {at}: got {:?}, want {:?} ({} and {} tags; attr() alike: {asked_alike})",
                got.get(at),
                want.get(at),
                got.len(),
                want.len()
            ));
        }
    }
    report("texts", cases.len(), &differences);
}

/// Where html5ever and parse5 7 build different trees: six cases, all of markup that is
/// wrong or rare, found by comparing 45 000 random pages. Pinned here so that a change is
/// noticed; the comment after each is what parse5 makes of it.
#[test]
fn the_known_differences_from_parse5_are_these() {
    let body = |html: &str| Document::parse(html).select(selector!("body")).html().expect("a body");
    // 1. Inside <select>, the standard since 2025 (and html5ever) keeps the tags the older
    //    rules dropped
    assert_eq!(body("<select><div>x</div><option>a<b>b</b></select>"), "<select><div>x</div><option>a<b>b</b></option></select>");
    //    parse5: <select>x<option>ab</option></select>
    // 2. A CDATA section directly in an SVG <title>, <desc> or <foreignObject> or a MathML
    //    text element: text by the standard, a comment for parse5
    assert_eq!(body("<svg><title><![CDATA[x]]></title></svg>"), "<svg><title>x</title></svg>");
    //    parse5: <svg><title><!--[CDATA[x]]--></title></svg>
    // 3. The end tag of such an element while an HTML element opened inside it is still
    //    open: ignored by the standard, obeyed by parse5
    assert_eq!(body("<svg><title><b>x</title>y</svg>"), "<svg><title><b>xy</b></title></svg>");
    //    parse5: <svg><title><b>x</b></title>y</svg>
    assert_eq!(body("<math><mi><span>x</mi>y</math>"), "<math><mi><span>xy</span></mi></math>");
    //    parse5: <math><mi><span>x</span></mi>y</math>
    // 4. </tbody>, </thead> or </tfoot> that closes no open section, inside an open row:
    //    ignored by the standard, parse5 closes the row
    assert_eq!(body("<table><tr><td>x</td></tfoot><!--c--></table>"), "<table><tbody><tr><td>x</td><!--c--></tr></tbody></table>");
    //    parse5: <table><tbody><tr><td>x</td></tr><!--c--></tbody></table>
    // 5. html5ever's own slip: with no <table> around (in a template, or a fragment), a
    //    section that follows an unclosed <thead> is dropped
    assert_eq!(
        Document::parse_fragment("<thead><tr><td>h</td></tr><tbody><tr><td>b</td></tr>").html(),
        "<thead><tr><td>h</td></tr><tr><td>b</td></tr></thead>"
    );
    //    parse5: <thead><tr><td>h</td></tr></thead><tbody><tr><td>b</td></tr></tbody>
    // 6. html5ever's own slip: an end tag reaches across an open MathML <annotation-xml>
    assert_eq!(body("<marquee><math><annotation-xml></marquee>x"), "<marquee><math><annotation-xml></annotation-xml></math></marquee>x");
    //    parse5: <marquee><math><annotation-xml>x</annotation-xml></math></marquee>
}

// ---------- the helper used as the readers use it ----------

const CARDS: &str = r#"<html><head><title>Dior » Fragrances</title></head><body>
<div class="pgrid">
  <div class="col"><div class="name"><a href="/Perfumes/Dior/Sauvage">Sauvage <span class="label_a">Eau de Parfum</span></a> <i class="fa fa-mars blue"></i></div>
    <div class="av_scent">8.1 <span class="tv">1234</span></div></div>
  <div class="col"><div class="name"><a href="/Perfumes/Dior/Fahrenheit">Fahrenheit</a></div></div>
  <div class="col"><div class="name"><a href="/other">Not a perfume</a></div></div>
</div>
<p id="notes">Top <b>Bergamot</b>, <!-- and --> heart <b>Rose</b></p>
<script type="application/ld+json">{"name":"A &amp; B"}</script>
</body></html>"#;

#[test]
fn a_selector_in_the_code_is_compiled_once_and_kept() {
    let again = || selector!(".pgrid .col") as *const Selector;
    assert_eq!(again(), again());
    assert_eq!(selector!(".pgrid .col").as_str(), ".pgrid .col");
}

#[test]
fn a_listing_is_read_card_by_card() {
    // source.ts: $('.pgrid .col').each(...), .find(...).first(), .attr(), .clone()...remove()...text()
    let doc = Document::parse(CARDS);
    let mut cards = Vec::new();
    for card in doc.select(selector!(".pgrid .col, .pgrid-small .col")).iter() {
        let link = card.find_first(selector!(".name > a[href*=\"/Perfumes/\"]"));
        let Some(href) = link.attr("href") else { continue };
        let variant = js::trim(&link.find(selector!(".label_a")).text()).to_owned();
        let name = js::trim(&link.text_without(selector!("span"))).to_owned();
        let icons: Vec<&str> = card.find(selector!(".name i.fa")).iter().map(|icon| icon.attr("class").unwrap_or("")).collect();
        cards.push((href, name, variant, icons.join(" ")));
    }
    assert_eq!(
        cards,
        [
            ("/Perfumes/Dior/Sauvage", "Sauvage".to_owned(), "Eau de Parfum".to_owned(), "fa fa-mars blue".to_owned()),
            ("/Perfumes/Dior/Fahrenheit", "Fahrenheit".to_owned(), String::new(), String::new())
        ]
    );
    // The score without its count of votes, the count by itself
    let score = doc.select_first(selector!(".av_scent"));
    assert_eq!(js::trim(&score.text_without(selector!(".tv"))), "8.1");
    assert_eq!(score.find(selector!(".tv")).text(), "1234");
    assert_eq!(score.text(), "8.1 1234", "nothing was removed from the page");
}

#[test]
fn text_is_a_slice_of_the_page_and_scripts_keep_their_words() {
    let doc = Document::parse(CARDS);
    let notes = doc.select(selector!("#notes"));
    assert!(matches!(notes.text(), Cow::Borrowed("Top Bergamot,  heart Rose")));
    assert!(matches!(doc.select(selector!("#notes b")).text(), Cow::Owned(text) if text == "BergamotRose"));
    assert_eq!(doc.select(selector!("script[type=\"application/ld+json\"]")).text(), r#"{"name":"A &amp; B"}"#);
    assert_eq!(doc.select(selector!("title")).first().text(), "Dior » Fragrances");
    assert!(doc.text().contains("Bergamot") && doc.text().contains(r#"{"name""#));
    assert_eq!(doc.select(selector!(".nothing")).text(), "");
}

#[test]
fn nodes_are_walked_and_compared_as_cheerio_s_are() {
    let doc = Document::parse(CARDS);
    let notes = doc.select(selector!("#notes")).get(0).expect("the paragraph");
    // .contents().filter(text), el.type, el.data
    let kinds: Vec<Kind> = notes.contents().map(Node::kind).collect();
    assert_eq!(kinds, [Kind::Text, Kind::Element, Kind::Text, Kind::Comment, Kind::Text, Kind::Element]);
    let texts: Vec<&str> = notes.contents().filter(|node| node.is_text()).map(Node::data).collect();
    assert_eq!(texts, ["Top ", ", ", " heart "]);
    assert_eq!(notes.contents().find(|node| node.is_comment()).map(Node::data), Some(" and "));
    assert_eq!(notes.selection().contents().filter_by(Node::is_text).len(), 3);
    // .children(), .next(), .prev(), .parent(), .parents(sel), .closest(sel)
    let bold: Vec<Node> = notes.children().collect();
    assert_eq!(bold.len(), 2);
    assert_eq!(bold[0].next(), Some(bold[1]));
    assert_eq!(bold[1].prev(), Some(bold[0]));
    assert_eq!(bold[1].next(), None);
    assert_eq!(bold[0].parent(), Some(notes));
    assert_eq!(bold[0].parents().map(Node::name).collect::<Vec<_>>(), ["p", "body", "html"]);
    assert_eq!(bold[0].parents().find(|parent| parent.is(selector!("[id]"))), Some(notes));
    assert_eq!(bold[0].closest(selector!("p")), Some(notes));
    assert_eq!(bold[0].closest(selector!("b")), Some(bold[0]));
    assert_eq!(bold[0].closest(selector!("table")), None);
    // $(child).parents('[itemscope]').first()[0] !== el: nodes compare by identity
    assert_ne!(bold[0], bold[1]);
    assert_eq!(doc.select(selector!("#notes b")).get(1), Some(bold[1]));
    assert_ne!(Document::parse(CARDS).select(selector!("#notes")).get(0), Some(notes), "the same place in another page is another node");
    // .find('*'), .each with a break, .slice(0, n), .length
    assert_eq!(notes.descendants().map(Node::name).collect::<Vec<_>>(), ["b", "b"]);
    assert_eq!(doc.root().descendants().count(), doc.select(selector!("*")).len());
    let cols = doc.select(selector!(".col"));
    assert_eq!((cols.len(), cols.slice(..2).len(), cols.slice(1..).len(), cols.slice(5..).len(), cols.slice(..100).len()), (3, 2, 2, 0, 3));
    let mut seen = 0;
    for col in &cols {
        seen += 1;
        if col.has(selector!("i.fa")) {
            break;
        }
    }
    assert_eq!(seen, 1);
    assert!(!notes.has_class("") && cols.has_class("col") && !cols.has_class("co"));
    assert_eq!(notes.attrs().collect::<Vec<_>>(), [("id", "notes")]);
    assert_eq!(notes.outer_html(), "<p id=\"notes\">Top <b>Bergamot</b>, <!-- and --> heart <b>Rose</b></p>");
    assert_eq!(notes.html().as_deref(), Some("Top <b>Bergamot</b>, <!-- and --> heart <b>Rose</b>"));
    assert_eq!(bold[0].contents().next().and_then(Node::html), None);
}

#[test]
fn a_fragment_has_nothing_made_up_around_it() {
    let doc = Document::parse_fragment("<li>one</li><li>two</li>");
    assert_eq!(doc.html(), "<li>one</li><li>two</li>");
    assert_eq!(doc.root().children().map(Node::text).collect::<Vec<_>>(), ["one", "two"]);
    assert_eq!(Document::parse("<li>one</li>").html(), "<html><head></head><body><li>one</li></body></html>");
    assert_eq!(doc.root().kind(), Kind::Document);
    assert!(doc.root().parent().is_none() && doc.root().name().is_empty());
}

#[test]
fn a_page_is_read_as_deep_as_a_page_may_be_and_no_further() {
    let nested = |divs: usize| format!("{}x{}", "<div>".repeat(divs), "</div>".repeat(divs));
    // As deep as a page may be (the document, <html>, <body>, and the rest): all of it is read and written
    let most = build::MAX_DEPTH as usize - 2;
    let html = nested(most);
    let doc = Document::parse(&html);
    assert_eq!(doc.select(selector!("div")).len(), most);
    assert_eq!(doc.select(selector!("div div:empty")).len(), 0);
    assert_eq!(doc.select(selector!("body > div")).text(), "x");
    assert_eq!(doc.select(selector!("body")).html().expect("a body").len(), html.len());
    assert_eq!(doc.select(selector!("div")).last().parents().len(), most + 1);
    // 20 000 elements, one inside the other: what is read ends with the piece of the text
    // that went too deep (a piece is 8 kB: 1638 of these), and what is there is closed
    let doc = Document::parse(&nested(20_000));
    let read = doc.select(selector!("div")).len();
    assert!((most + 1..=1638).contains(&read), "{read}");
    assert_eq!(doc.select(selector!("div")).last().parents().len(), read + 1);
    assert_eq!(doc.select(selector!("body")).html().expect("a body").len(), read * "<div></div>".len());
    // A fragment is held to the same
    assert!(Document::parse_fragment(&nested(20_000)).select(selector!("div")).len() <= 1638);
    // What a template holds lies as deep as the template: templates in each other are no way around it
    let templates = Document::parse(&"<template><div>".repeat(10_000));
    assert!(templates.select(selector!("template")).len() <= 1638);
}

/// The parser is given a page in pieces (so that its depth can be looked at between them).
/// A page in pieces is the page: wherever the pieces part, in the middle of a tag, of an
/// entity, of a character of several bytes, of a line end.
#[test]
fn a_page_given_in_pieces_is_the_same_page() {
    // Every kind of thing a piece's end may fall into, at every place near the end of the first piece
    let middle = "<p class=\"né\" title='a&amp;b'>caf\u{e9} &eacute;&#x1F600; \u{1F600}\r\n<!-- c\u{e9} --><script>if (a<b) x='</p>'</script><b>\u{4e2d}\u{6587}</b></p>";
    let whole = Document::parse(&format!("<div>{middle}</div>")).select(selector!("div")).html().expect("a div");
    for lead in 8192 - middle.len() - 8..8192 + 8 {
        // (Letters before it move it across the end of the first piece, byte by byte)
        let page = format!("<div>{}{middle}</div>", "a".repeat(lead));
        let doc = Document::parse(&page);
        let read = doc.select(selector!("div")).html().expect("a div");
        assert_eq!(read.len(), lead + whole.len(), "with {lead} letters before");
        assert!(read.starts_with("aaaa") && read.ends_with(whole.as_str()), "with {lead} letters before");
    }
}

/// No page of the corpus is near as deep as a page may be.
#[test]
fn the_pages_of_the_sources_are_far_from_as_deep_as_a_page_may_be() {
    let mut deepest = 0;
    let corpus = format!("{}/tests/golden/scrapers/pages", env!("CARGO_MANIFEST_DIR"));
    for page in std::fs::read_dir(&corpus).expect("the corpus of pages") {
        let doc = Document::parse(&std::fs::read_to_string(page.expect("a page").path()).expect("a page's text"));
        // How many nodes are open around each node: the nodes lie in document order, each with where it ends
        let mut open: Vec<u32> = Vec::new();
        for (id, node) in doc.nodes.iter().enumerate() {
            while open.last().is_some_and(|&end| end <= id as u32) {
                open.pop();
            }
            deepest = deepest.max(open.len());
            open.push(node.end);
        }
    }
    assert!((10..build::MAX_DEPTH as usize / 4).contains(&deepest), "the deepest page of the corpus is {deepest} deep");
}
