use std::borrow::Cow;

use super::*;

/// Every start tag as its name and attributes.
fn tags(html: &str) -> Vec<(String, Vec<(String, String)>)> {
    let mut out = Vec::new();
    open_tags(html, |tag| out.push((tag.name().into_owned(), tag.attrs().map(|(name, value)| (name.into_owned(), value.into_owned())).collect())));
    out
}

fn names(html: &str) -> Vec<String> {
    tags(html).into_iter().map(|(name, _)| name).collect()
}

#[test]
fn a_listing_is_read_as_the_second_source_reads_it() {
    // What second.ts does with htmlparser2: the links to perfumes, by title and address
    let html = r#"<!DOCTYPE html><html><body><div class="cell"><a href="/perfume/Dior/sauvage-31861.html" title="Sauvage Dior for men">Sauvage</a></div>
        <A HREF="/perfume/Chanel/n-5-28711.html" TITLE="N&deg;5 Chanel &amp; more">N°5</A><a href="/designers/Dior.html" title="Dior">Dior</a><a href="/perfume/x.html">untitled</a></body></html>"#;
    let mut found = Vec::new();
    open_tags(html, |tag| {
        if !tag.is("a") {
            return;
        }
        if let (Some(title), Some(href)) = (tag.attr("title"), tag.attr("href"))
            && href.starts_with("/perfume/")
        {
            found.push((title.into_owned(), href.into_owned()));
        }
    });
    assert_eq!(
        found,
        [
            ("Sauvage Dior for men".to_owned(), "/perfume/Dior/sauvage-31861.html".to_owned()),
            ("N°5 Chanel & more".to_owned(), "/perfume/Chanel/n-5-28711.html".to_owned())
        ]
    );
}

#[test]
fn names_are_lower_case_and_nothing_is_copied_that_stands_as_written() {
    open_tags(r#"<a href="/x" title="plain">"#, |tag| {
        assert!(matches!(tag.name(), Cow::Borrowed("a")));
        assert!(matches!(tag.attr("href"), Some(Cow::Borrowed("/x"))));
        assert!(matches!(tag.attr("title"), Some(Cow::Borrowed("plain"))));
        assert!(tag.attr("class").is_none());
    });
    open_tags(r#"<DIV Class="A &amp; B" DATA-X=1>"#, |tag| {
        assert!(tag.is("div") && !tag.is("DIV") && !tag.is("di") && !tag.is("divs"));
        assert_eq!(tag.name(), "div");
        assert_eq!(tag.attr("class").as_deref(), Some("A & B"));
        assert_eq!(tag.attr("data-x").as_deref(), Some("1"));
        assert_eq!(tag.attr("Class"), None, "names are asked for in lower case");
    });
}

#[test]
fn an_attribute_without_a_value_is_empty_and_of_two_the_first_counts() {
    assert_eq!(tags("<input disabled value>"), [("input".to_owned(), vec![("disabled".to_owned(), String::new()), ("value".to_owned(), String::new())])]);
    open_tags(r#"<a title="one" title="two">"#, |tag| {
        assert_eq!(tag.attr("title").as_deref(), Some("one"));
        assert_eq!(tag.attrs().count(), 2);
    });
}

#[test]
fn the_tags_inside_comments_scripts_and_other_raw_text_are_no_tags() {
    assert_eq!(names("<!-- <a> --><b>"), ["b"]);
    assert_eq!(names("<script>if (a<b) document.write('<i>')</script><u>"), ["script", "u"]);
    assert_eq!(names("<style>a>b{}</style><title><p></title><textarea><p></textarea><xmp><p></xmp><s>"), ["style", "title", "textarea", "xmp", "s"]);
    assert_eq!(names("<![CDATA[<a>]]><b>"), ["b"]);
    assert_eq!(names("<?xml version='1.0'?><!DOCTYPE html><b>"), ["b"]);
    // Not raw text for this parser, whatever the HTML standard says
    assert_eq!(names("<noscript><a></noscript><iframe><b></iframe><plaintext><i>"), ["noscript", "a", "iframe", "b", "plaintext", "i"]);
}

#[test]
fn a_tag_the_text_ends_inside_is_not_reported() {
    assert_eq!(names("<a><b"), ["a"]);
    assert_eq!(names("<a><b "), ["a"]);
    assert_eq!(names("<a><b c=\"d"), ["a"]);
    assert_eq!(names("<a><b c=\"d\""), ["a"]);
    assert_eq!(names("<a><b/"), ["a"]);
    assert_eq!(names("<a><b/>"), ["a", "b"]);
}

/// A deliberate difference: for `</p>` and `</br>` without a start tag htmlparser2 reports
/// a start tag nobody wrote. Here only written tags are reported.
#[test]
fn the_tags_htmlparser2_makes_up_for_stray_end_tags_are_not_reported() {
    assert_eq!(names("</p><a>"), ["a"]);
    assert_eq!(names("x</br>y<a>"), ["a"]);
    assert_eq!(names("<p></p></p>"), ["p"]);
}

#[test]
fn character_references_in_values_are_decoded_as_in_an_attribute() {
    let decoded = |raw: &str| decode_attribute(raw).into_owned();
    assert_eq!(decoded("a &amp; b"), "a & b");
    assert_eq!(decoded("&lt;&gt;&quot;&apos;&nbsp;"), "<>\"'\u{a0}");
    assert_eq!(decoded("&#65;&#x42;&#X43;&#0068;"), "ABCD");
    // Without the semicolon: decoded, unless a letter, a digit or `=` follows
    assert_eq!(decoded("&amp &copy 2024"), "& © 2024");
    assert_eq!(decoded("?a=1&copy=2&ampx&amp1&lt;"), "?a=1&copy=2&ampx&amp1<");
    assert_eq!(decoded("&notit; &notin; &not &not= &not;it"), "&notit; ∉ ¬ &not= ¬it");
    // Numbers: no semicolon needed, and the odd ones as the standard maps them
    assert_eq!(decoded("&#65x&#x41g"), "AxAg");
    assert_eq!(decoded("&#128;&#x80;&#150;&#x9f;"), "€€–Ÿ");
    assert_eq!(decoded("&#0;&#xD800;&#x110000;&#99999999999;"), "\u{fffd}\u{fffd}\u{fffd}\u{fffd}");
    // Two characters for one name
    assert_eq!(decoded("&NotEqualTilde;&bne;"), "\u{2242}\u{338}=\u{20e5}");
    // No reference at all
    assert_eq!(decoded("& &; &#; &#x; &bogus; &Amp; a&b"), "& &; &#; &#x; &bogus; &Amp; a&b");
    assert!(matches!(decode_attribute("no reference"), Cow::Borrowed("no reference")));
    assert_eq!(decoded("&"), "&");
    assert_eq!(decoded("&amp"), "&");
    assert_eq!(decoded("x&amp;"), "x&");
    assert_eq!(decoded("caf&eacute; &eacute"), "café é");
}

#[test]
fn a_large_text_is_read_in_one_pass() {
    // 200 000 links: nothing is kept but what the reader keeps
    let mut html = String::from("<html><body>");
    for at in 0..200_000 {
        html.push_str(&format!(
            r#"<div class="cell"><a href="/perfume/House/name-{at}.html" title="Name {at} House">Name {at}</a><img src="/i/{at}.jpg"></div>"#
        ));
    }
    let mut links = 0;
    let mut tags = 0;
    open_tags(&html, |tag| {
        tags += 1;
        if tag.is("a") && tag.attr("href").is_some_and(|href| href.starts_with("/perfume/")) && tag.attr("title").is_some() {
            links += 1;
        }
    });
    assert_eq!((links, tags), (200_000, 600_002));
}
