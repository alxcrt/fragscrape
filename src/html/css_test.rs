use super::*;

fn refusal(css: &str) -> String {
    match Selector::parse(css) {
        Ok(_) => panic!("`{css}` was read"),
        Err(err) => err.to_string(),
    }
}

fn matched(html: &str, css: &str) -> Vec<String> {
    let doc = Document::parse(html);
    doc.select(&Selector::new(css)).iter().map(|node| node.attr("id").unwrap_or(node.name()).to_owned()).collect()
}

#[test]
fn a_selector_keeps_its_text() {
    let selector = Selector::new(".name > a[href*=\"/Perfumes/\"]");
    assert_eq!(selector.as_str(), ".name > a[href*=\"/Perfumes/\"]");
    assert_eq!(selector.to_string(), ".name > a[href*=\"/Perfumes/\"]");
}

#[test]
#[should_panic(expected = "selector `div >`")]
fn a_selector_written_in_the_code_that_cannot_be_read_stops_the_program() {
    let _ = Selector::new("div >");
}

#[test]
fn the_positional_forms_of_jquery_are_refused_with_what_to_use_instead() {
    for css in
        ["li:first", "li:last", "li:eq(2)", "li:gt(1)", "li:lt(3)", "li:even", "li:odd", "li:nth(2)", "ul li:first a", "li:not(:first)", "ul:has(li:eq(0))"]
    {
        let message = refusal(css);
        assert!(message.contains("positional pseudo-class") && message.contains(".first(), .last(), .eq() or .slice()"), "{css}: {message}");
    }
}

#[test]
fn a_combinator_may_start_a_selector_only_inside_has() {
    for css in ["> li", "+ li", "~ li", "div, > p", ":not(> b)", ":is(+ b)"] {
        assert!(refusal(css).contains("starts with a combinator"), "{css}");
    }
    for css in ["div:has(> b)", "div:has(+ b)", "div:has(~ b)", "div:has(b, > i)", "div:has( > b )", "div:not(:has(> b))"] {
        assert!(Selector::parse(css).is_ok(), "{css}");
    }
    assert!(refusal("div:has(> > b)").contains("successive traversals"));
    assert!(Selector::parse("div:has(>)").is_err());
}

#[test]
fn has_with_a_combinator_is_read_from_the_element_asked() {
    let html = r#"<div id="a"><p><b>x</b></p></div><div id="b"><b>y</b><i>z</i></div><div id="c"></div><b id="d"></b>"#;
    assert_eq!(matched(html, "div:has(> b)"), ["b"]);
    assert_eq!(matched(html, "div:has(b)"), ["a", "b"]);
    assert_eq!(matched(html, "div:has(> p > b)"), ["a"]);
    assert_eq!(matched(html, "div:has(+ b)"), ["c"]);
    assert_eq!(matched(html, "div:has(~ b)"), ["a", "b", "c"]);
    assert_eq!(matched(html, "div:has(+ div > b)"), ["a"]);
    assert_eq!(matched(html, "b:has(+ i)"), ["b"]);
    // Without a combinator each element below is asked by itself; with one, the first part
    // may be the element asked (css-select's reading, not the standard's)
    assert_eq!(matched(html, "div:has(div b)"), ["a", "b"]);
    assert_eq!(matched(html, "body:has(div b)"), ["body"]);
}

/// What cheerio reads although it is no CSS, giving it a meaning of its own (`a >` is
/// `a > *`, `!a` a tag of that name): the list tools/golden/html.cjs prints. Refused here.
#[test]
fn malformed_selectors_cheerio_gives_a_meaning_to_are_refused() {
    for css in [" ", ">", "a >", "a..b", "[=a]", "!a", "$a", "a b >", "@a", "a + ", "~", "..a", "a&b", ""] {
        assert!(Selector::parse(css).is_err(), "`{css}` was read");
    }
}

#[test]
fn namespaces_pseudo_elements_and_unknown_pseudo_classes_are_refused() {
    for css in ["*|*", "*|div", "svg|a", "|div", "[*|href]", "[xlink|href]"] {
        assert!(refusal(css).contains("Namespaced"), "{css}");
    }
    assert!(refusal("a::before").contains("Pseudo-elements"));
    assert!(refusal("a:hover").contains("Unknown pseudo-class :hover"));
    assert!(refusal("a:scope").contains("Unknown pseudo-class :scope"));
    assert!(refusal("a:checked").contains("Unknown pseudo-class"));
    assert!(refusal("a /* c */ b").contains("comments"));
    assert!(refusal("a < b").contains("parent combinator"));
    assert!(refusal(":empty(x)").contains("doesn't have any arguments"));
    assert!(refusal(":nth-child").contains("requires an argument"));
    assert!(refusal(":not").contains("requires an argument"));
    assert!(refusal(":not('a')").contains("cannot be quoted"));
    assert!(refusal(":not(a").contains("Missing closing parenthesis"));
    assert!(refusal(":contains(a").contains("Parenthesis not matched"));
    assert!(refusal("[a=\"b]").contains("Attribute value didn't end"));
    assert!(refusal("[a=b").contains("Attribute selector didn't terminate"));
    assert!(refusal("a,").contains("Empty sub-selector"));
    assert!(refusal("a)").contains("Unmatched selector"));
}

#[test]
fn an_nth_formula_is_the_rule_nth_check_makes_of_it() {
    // The places that hold among the first twelve, counted from 1 as in CSS
    let places = |formula: &str| {
        let rule = nth(formula).expect("a formula");
        (1..=12).filter(|place| rule.holds(place - 1)).collect::<Vec<i64>>()
    };
    assert_eq!(places("1"), [1]);
    assert_eq!(places("3"), [3]);
    assert_eq!(places("0"), [0i64; 0]);
    assert_eq!(places("-2"), [0i64; 0]);
    assert_eq!(places("odd"), [1, 3, 5, 7, 9, 11]);
    assert_eq!(places("EVEN"), [2, 4, 6, 8, 10, 12]);
    assert_eq!(places("2n"), [2, 4, 6, 8, 10, 12]);
    assert_eq!(places("2n+1"), [1, 3, 5, 7, 9, 11]);
    assert_eq!(places(" 2n - 1 "), [1, 3, 5, 7, 9, 11]);
    assert_eq!(places("3n+2"), [2, 5, 8, 11]);
    assert_eq!(places("3n-2"), [1, 4, 7, 10]);
    assert_eq!(places("n"), (1..=12).collect::<Vec<i64>>());
    assert_eq!(places("n+4"), (4..=12).collect::<Vec<i64>>());
    assert_eq!(places("-n+3"), [1, 2, 3]);
    assert_eq!(places("-2n+7"), [1, 3, 5, 7]);
    assert_eq!(places("-3n+10"), [1, 4, 7, 10]);
    assert_eq!(places("0n+5"), [5]);
    assert_eq!(places("+n"), (1..=12).collect::<Vec<i64>>());
    assert_eq!(places("+3n-1"), [2, 5, 8, 11]);
    assert_eq!(places("-n"), [0i64; 0]);
    assert_eq!(places("5n"), [5, 10]);
    for formula in ["", "x", "2n+", "n n", "2 n", "n+-1", "1.5", "2n+1 x", "- 1"] {
        assert!(nth(formula).is_err(), "`{formula}` was read");
    }
}

#[test]
fn n_as_a_formula_holds_only_for_an_element_inside_an_element() {
    // css-select asks for a parent that is an element: the page's <html> has none
    assert_eq!(matched("<p id=\"p\">x</p>", ":nth-child(n)"), ["head", "body", "p"]);
    assert_eq!(matched("<p id=\"p\">x</p>", ":nth-child(1)"), ["html", "head", "p"]);
}

#[test]
fn escapes_in_names_and_values_are_read_as_css_what_reads_them() {
    assert_eq!(unescape("a\\-b").as_deref(), Ok("a-b"));
    assert_eq!(unescape("\\61").as_deref(), Ok("a"));
    assert_eq!(unescape("\\61 b").as_deref(), Ok("ab"));
    assert_eq!(unescape("\\000061b").as_deref(), Ok("ab"));
    assert_eq!(unescape("\\65E5\\672C").as_deref(), Ok("日本"));
    assert_eq!(unescape("\\1F338").as_deref(), Ok("🌸"));
    assert_eq!(unescape("a\\").as_deref(), Ok("a\\"));
    assert_eq!(unescape("\\\\").as_deref(), Ok("\\"));
    assert_eq!(unescape("\\\"").as_deref(), Ok("\""));
    assert!(unescape("\\d800").is_err());
    let html = r#"<p id="a" class="a-b text:lg 1a">x</p><p id="b" title='say "hi"'>y</p>"#;
    assert_eq!(matched(html, ".a\\-b"), ["a"]);
    assert_eq!(matched(html, ".text\\:lg"), ["a"]);
    assert_eq!(matched(html, ".\\31 a"), ["a"]);
    assert_eq!(matched(html, ".1a"), ["a"]);
    assert_eq!(matched(html, "[title=\"say \\\"hi\\\"\"]"), ["b"]);
    assert_eq!(matched(html, "#\\62"), ["b"]);
}

#[test]
fn a_class_is_a_word_between_javascript_white_space() {
    // What JavaScript's \s takes for space: the no-break space and U+2028 too, not U+200B
    assert!(has_word("a b", "a") && has_word("a\u{a0}b", "b") && has_word("a\u{2028}b", "a") && has_word("a\u{feff}b", "b") && has_word("a\u{3000}b", "a"));
    assert!(!has_word("a\u{200b}b", "a") && !has_word("ab", "a") && !has_word("a-b", "a") && !has_word("A", "a"));
    assert!(has_word("a b c", "b c") && has_word(" a ", "a") && !has_word("a", "a "));
    assert!(!has_word("", "a") && !has_word("b", "abc"));
    // The white space of ASCII is tab, line feed, vertical tab, form feed, carriage return and space, no other control
    assert!(has_word("a\tb", "a") && has_word("a\nb", "b") && has_word("a\x0Bb", "a") && has_word("a\x0Cb", "b") && has_word("a\rb", "a"));
    assert!(!has_word("a\x1Cb", "a") && !has_word("a\x00b", "b") && !has_word("a\x1Fb", "a") && !has_word("a\u{85}b", "a"));
    assert!(
        has_word("  a\t\tb  ", "b") && has_word("text-xs lightgrey", "lightgrey") && !has_word("text-xs lightgrey", "text") && !has_word("text-xs", "text-xsx")
    );
    // A word that is not ASCII in a text that is, and the other way about
    assert!(!has_word("a b", "é") && has_word("é b", "b") && has_word("a é", "é") && !has_word("aé b", "a"));
}

#[test]
fn attribute_values_of_some_names_are_compared_without_regard_to_case() {
    let html = r#"<input id="i" type="TEXT" name="Q"><a id="a" rel="NoFollow" href="/X" hreflang="EN-us">a</a>"#;
    assert_eq!(matched(html, "[type=text]"), ["i"]);
    assert_eq!(matched(html, "[type=\"text\" s]"), [""; 0]);
    assert_eq!(matched(html, "[name=q]"), [""; 0]);
    assert_eq!(matched(html, "[name=q i]"), ["i"]);
    assert_eq!(matched(html, "[rel~=nofollow]"), ["a"]);
    assert_eq!(matched(html, "[hreflang|=en]"), ["a"]);
    assert_eq!(matched(html, "[href=\"/x\"]"), [""; 0]);
    assert_eq!(matched(html, "[href=\"/x\" i]"), ["a"]);
    assert_eq!(matched(html, "[href!=\"/x\"]"), ["html", "head", "body", "i", "a"]);
    assert_eq!(matched(html, "[TYPE]"), ["i"]);
    assert_eq!(matched(html, "INPUT"), ["i"]);
}

#[test]
fn contains_reads_the_text_with_a_line_for_each_br() {
    let html = "<p id=\"a\">one<br>two</p><p id=\"b\">onetwo</p><p id=\"c\">ONE</p>";
    assert_eq!(matched(html, "p:contains(onetwo)"), ["b"]);
    assert_eq!(matched(html, "p:contains(\"one\")"), ["a", "b"]);
    assert_eq!(matched(html, "p:icontains(one)"), ["a", "b", "c"]);
    assert_eq!(matched(html, "p:contains('e\\a t')"), ["a"]);
}
