use std::cmp::Ordering;

use super::*;

#[test]
fn white_space_is_what_javascript_calls_white_space() {
    assert_eq!(trim("\u{feff}\u{a0} Aventus \t\n\u{2003}"), "Aventus");
    // U+0085 is white space to Rust and none to JavaScript
    assert_eq!(trim("\u{85}x\u{85}"), "\u{85}x\u{85}");
    assert_eq!(trim_start("  x "), "x ");
    assert_eq!(trim_end("  x "), "  x");
    assert_eq!(collapse_spaces("a \u{a0}\n b\tc"), "a b c");
    assert_eq!(words("  eau\u{a0}de  parfum ").collect::<Vec<_>>(), ["eau", "de", "parfum"]);
    let class = regex::Regex::new(&format!("[{SPACE}]+")).unwrap();
    assert_eq!(class.replace_all("a\u{feff}\u{3000}b\u{85}c", " "), "a b\u{85}c");
}

#[test]
fn lengths_and_cuts_count_utf16_code_units() {
    assert_eq!(len("Ombré"), 5);
    assert_eq!(len("a😀b"), 4);
    assert_eq!(slice("Aventus", 1, Some(4)), "ven");
    assert_eq!(slice("Aventus", -3, None), "tus");
    assert_eq!(slice("Aventus", 2, Some(-2)), "ent");
    assert_eq!(slice("Aventus", 5, Some(2)), "");
    assert_eq!(slice("Aventus", 0, Some(99)), "Aventus");
    assert_eq!(take("Ombré Leather", 5), "Ombré");
    assert_eq!(take("a😀b", 3), "a😀");
    // A cut through the middle of a character leaves the character out
    assert_eq!(take("a😀b", 2), "a");
}

#[test]
fn a_prefix_is_the_same_cut_without_a_copy() {
    assert_eq!(prefix("Aventus", 3), "Ave");
    assert_eq!(prefix("Aventus", 0), "");
    assert_eq!(prefix("Aventus", 7), "Aventus");
    assert_eq!(prefix("Aventus", 99), "Aventus");
    assert_eq!(prefix("Ombré Leather", 5), "Ombré");
    assert_eq!(prefix("香水の名前", 2), "香水");
    assert_eq!(prefix("a😀b", 3), "a😀");
    assert_eq!(prefix("a😀b", 2), "a");
    assert_eq!(prefix("a😀b", 4), "a😀b");
    assert_eq!(prefix("", 5), "");
    for text in ["Aventus", "Ombré Leather", "a😀b😀c", "香水の名前", "😀😀😀"] {
        for count in 0..12 {
            assert_eq!(prefix(text, count), take(text, count), "{text} cut at {count}");
        }
    }
}

#[test]
fn strings_sort_by_code_unit_and_by_collation() {
    assert_eq!(cmp("a", "b"), Ordering::Less);
    assert_eq!(cmp("Z", "a"), Ordering::Less);
    // U+FF5E sorts after U+1F600 in UTF-16 (its surrogates start at D83D), before it in UTF-8
    assert_eq!(cmp("\u{ff5e}", "😀"), Ordering::Greater);
    assert_eq!("\u{ff5e}".cmp("😀"), Ordering::Less);
    assert_eq!(locale_compare("a", "B"), Ordering::Less);
    assert_eq!(locale_compare("é", "f"), Ordering::Less);
    assert_eq!(locale_compare("a", "A"), Ordering::Less);
    assert_eq!(locale_compare("shop", "shop"), Ordering::Equal);
    assert_eq!(locale_compare("notino.de", "notino.fr"), Ordering::Less);
}

#[test]
fn accents_come_apart_and_together() {
    assert_eq!(nfkd("é"), "e\u{301}");
    assert_eq!(nfkd("ﬁ №"), "fi No");
    assert_eq!(nfd("é"), "e\u{301}");
    assert_eq!(nfc("e\u{301}"), "é");
    assert_eq!(nfkd("plain"), "plain");
}

#[test]
fn halves_round_up() {
    for (x, rounded) in [(2.5, 3.0), (-2.5, -2.0), (0.5, 1.0), (-0.5, -0.0), (1.4, 1.0), (-1.6, -2.0), (2.0, 2.0), (0.49999999999999994, 0.0)] {
        assert_eq!(round(x), rounded, "{x}");
    }
    assert!(round(f64::NAN).is_nan());
    assert_eq!(round_to(8.345, 2), 8.35);
    assert_eq!(round_to(0.6149, 3), 0.615);
    assert_eq!(round_to(1.005, 2), 1.0);
}

#[test]
fn whole_numbers_are_read_from_the_start_of_a_text() {
    for (text, value) in [
        ("42", Some(42)),
        ("  42px", Some(42)),
        ("-7", Some(-7)),
        ("+7", Some(7)),
        ("3.9", Some(3)),
        ("", None),
        ("abc", None),
        ("-", None),
        ("1e3", Some(1)),
        ("007", Some(7)),
        ("\u{a0}12", Some(12)),
    ] {
        assert_eq!(parse_int(text), value, "{text:?}");
    }
}

#[test]
fn decimal_numbers_are_read_from_the_start_of_a_text() {
    for (text, value) in [
        ("3.25abc", 3.25),
        ("  8.5 ", 8.5),
        (".5", 0.5),
        ("5.", 5.0),
        ("-2.5e2x", -250.0),
        ("1e", 1.0),
        ("1e+", 1.0),
        ("12,5", 12.0),
        ("Infinity", f64::INFINITY),
        ("-Infinity", f64::NEG_INFINITY),
        ("0.1", 0.1),
    ] {
        assert_eq!(parse_float(text), value, "{text:?}");
    }
    for text in ["", "abc", ".", "-", "e5", "-.e"] {
        assert!(parse_float(text).is_nan(), "{text:?}");
    }
}

#[test]
fn a_whole_text_is_a_number_or_not() {
    for (text, value) in [
        ("", 0.0),
        ("  ", 0.0),
        (" 12 ", 12.0),
        ("1e3", 1000.0),
        ("0x10", 16.0),
        ("0b11", 3.0),
        ("0o17", 15.0),
        ("-1.5", -1.5),
        (".5", 0.5),
        ("5.", 5.0),
        ("Infinity", f64::INFINITY),
    ] {
        assert_eq!(to_number(text), value, "{text:?}");
    }
    for text in ["12px", "1,5", "abc", "inf", "nan", "NaN", "infinity", "1 2", "--1", "0x"] {
        assert!(to_number(text).is_nan(), "{text:?}");
    }
}

#[test]
fn numbers_are_written_as_javascript_writes_them() {
    for (x, text) in [
        (8.0, "8"),
        (0.1, "0.1"),
        (-0.0, "0"),
        (1e21, "1e+21"),
        (1.5e-7, "1.5e-7"),
        (123456789.125, "123456789.125"),
        (0.30000000000000004, "0.30000000000000004"),
    ] {
        assert_eq!(number_to_string(x), text);
    }
    assert_eq!(num(8.0).to_string(), "8");
    assert_eq!(num(8.5).to_string(), "8.5");
    assert_eq!(num(-3.0).to_string(), "-3");
    assert_eq!(num(f64::NAN), serde_json::Value::Null);
    assert_eq!(num(f64::INFINITY), serde_json::Value::Null);

    #[derive(serde::Serialize)]
    struct Rated {
        rating: f64,
        #[serde(skip_serializing_if = "Option::is_none")]
        votes: Option<f64>,
        price: Option<f64>,
        share: f32,
    }
    assert_eq!(json(&Rated { rating: 8.0, votes: None, price: Some(49.9), share: 0.5 }), r#"{"rating":8,"price":49.9,"share":0.5}"#);
    assert_eq!(json(&Rated { rating: 8.25, votes: Some(120.0), price: None, share: 0.0 }), r#"{"rating":8.25,"votes":120,"price":null,"share":0}"#);
    assert_eq!(json(&[1e300, 1e21, 0.000_001, 1.5e-7, -0.0, f64::NAN, f64::INFINITY]), "[1e+300,1e+21,0.000001,1.5e-7,0,null,null]");
    assert_eq!(json(&serde_json::json!({ "b": 1.0, "a": [2.50, "x"], "c": null })), r#"{"b":1,"a":[2.5,"x"],"c":null}"#);
    assert_eq!(json("é\"\n"), r#""é\"\n""#);
    assert_eq!(json_bytes(&7), b"7");
}

#[test]
fn address_parts_are_escaped_and_read_back() {
    assert_eq!(encode_uri_component("Maison Tahité & Co/1+1=2?"), "Maison%20Tahit%C3%A9%20%26%20Co%2F1%2B1%3D2%3F");
    assert_eq!(encode_uri_component("a-b_c.d!e~f*g'h(i)j"), "a-b_c.d!e~f*g'h(i)j");
    assert_eq!(decode_uri_component("Maison%20Tahit%C3%A9").as_deref(), Some("Maison Tahité"));
    assert_eq!(decode_uri_component("Paco_Rabanne").as_deref(), Some("Paco_Rabanne"));
    assert_eq!(decode_uri_component("a+b").as_deref(), Some("a+b"));
    for broken in ["%", "%2", "%zz", "100%", "%E9"] {
        assert_eq!(decode_uri_component(broken), None, "{broken}");
    }
}

#[test]
fn the_smaller_and_the_larger_of_two_numbers_are_javascripts() {
    assert_eq!(min(1.0, 2.0), 1.0);
    assert_eq!(max(1.0, 2.0), 2.0);
    assert_eq!(min(4.0, f64::NEG_INFINITY), f64::NEG_INFINITY);
    assert_eq!(max(0.0, f64::NEG_INFINITY), 0.0);
    // No number where one of them is none (`f64::min` and `f64::max` answer the other one)
    assert!(min(f64::NAN, 4.0).is_nan());
    assert!(min(4.0, f64::NAN).is_nan());
    assert!(max(0.0, f64::NAN).is_nan());
    assert!(max(f64::NAN, 0.0).is_nan());
    // Minus nothing is less than nothing
    assert!(min(0.0, -0.0).is_sign_negative());
    assert!(min(-0.0, 0.0).is_sign_negative());
    assert!(max(0.0, -0.0).is_sign_positive());
    assert!(max(-0.0, 0.0).is_sign_positive());
}

#[test]
fn the_logarithm_to_base_ten_is_v8s() {
    assert_eq!(log10(1.0), 0.0);
    assert_eq!(log10(10.0), 1.0);
    assert_eq!(log10(1000.0), 3.0);
    assert_eq!(log10(0.0), f64::NEG_INFINITY);
    assert_eq!(log10(-0.0), f64::NEG_INFINITY);
    assert_eq!(log10(f64::INFINITY), f64::INFINITY);
    assert!(log10(-1.0).is_nan());
    assert!(log10(f64::NAN).is_nan());
    assert!(log10(f64::NEG_INFINITY).is_nan());
}

#[test]
fn the_logarithm_of_every_number_is_the_one_v8_answers_to_the_last_bit() {
    // tools/golden/js-log10.cjs: numbers and answers as their 64 bits, "nan" for any NaN
    #[derive(serde::Deserialize)]
    struct Case {
        input: String,
        output: String,
    }
    let bits = |x: f64| if x.is_nan() { "nan".to_owned() } else { format!("{:016x}", x.to_bits()) };
    let cases: Vec<Case> = serde_json::from_str(include_str!("../tests/golden/js/log10.json")).unwrap();
    assert!(cases.len() > 8000);
    let mut wrong = Vec::new();
    for case in &cases {
        let x = if case.input == "nan" { f64::NAN } else { f64::from_bits(u64::from_str_radix(&case.input, 16).unwrap()) };
        let got = bits(log10(x));
        if got != case.output {
            wrong.push(format!("log10({x:e}) [{}]: here {got}, there {}", case.input, case.output));
        }
    }
    assert!(wrong.is_empty(), "{} of {} differ, the first:\n{}", wrong.len(), cases.len(), wrong[..wrong.len().min(10)].join("\n"));
}

/// A number from its 64 bits as the golden files write them ("nan" for any NaN).
fn from_bits_text(text: &str) -> f64 {
    if text == "nan" { f64::NAN } else { f64::from_bits(u64::from_str_radix(text, 16).unwrap()) }
}

fn bits_text(x: f64) -> String {
    if x.is_nan() { "nan".to_owned() } else { format!("{:016x}", x.to_bits()) }
}

#[test]
fn the_natural_logarithm_the_exponential_and_a_power_answer_the_plain_cases() {
    assert_eq!(ln(1.0), 0.0);
    assert_eq!(ln(0.0), f64::NEG_INFINITY);
    assert!(ln(-1.0).is_nan());
    assert_eq!(exp(0.0), 1.0);
    assert_eq!(exp(1.0), std::f64::consts::E);
    assert_eq!(exp(f64::NEG_INFINITY), 0.0);
    assert_eq!(exp(f64::INFINITY), f64::INFINITY);
    assert_eq!(exp(1000.0), f64::INFINITY);
    assert_eq!(exp(-1000.0), 0.0);
    assert!(exp(f64::NAN).is_nan());
    assert_eq!(pow(2.0, 10.0), 1024.0);
    assert_eq!(pow(10.0, -1.0), 0.1);
    assert_eq!(pow(10.0, -2.0), 0.01);
    assert_eq!(pow(10.0, -3.0), 0.001);
    assert_eq!(pow(7.0, 2.0), 49.0);
    assert_eq!(pow(9.0, 0.5), 3.0);
    assert_eq!(pow(-8.0, 3.0), -512.0);
    assert_eq!(pow(2.0, -1074.0), 5e-324);
    assert_eq!(pow(2.0, 1024.0), f64::INFINITY);
    assert_eq!(pow(0.0, -1.0), f64::INFINITY);
    assert!(pow(-8.0, 0.5).is_nan());
    // JavaScript's own: anything to the power nothing is one, and one to an endless power is no number
    assert_eq!(pow(f64::NAN, 0.0), 1.0);
    assert!(pow(1.0, f64::INFINITY).is_nan());
    assert!(pow(-1.0, f64::NEG_INFINITY).is_nan());
    assert!(pow(1.0, f64::NAN).is_nan());
}

#[test]
fn the_natural_logarithm_of_every_number_is_the_one_v8_answers_to_the_last_bit() {
    // tools/golden/js-math.cjs
    let cases: Vec<(String, String)> = one_number_cases(include_str!("../tests/golden/js/ln.json"));
    assert!(cases.len() >= 4000);
    let wrong: Vec<String> = cases.iter().filter(|(input, output)| bits_text(ln(from_bits_text(input))) != *output).map(|(input, _)| input.clone()).collect();
    assert!(wrong.is_empty(), "{} of {} differ, the first: {:?}", wrong.len(), cases.len(), &wrong[..wrong.len().min(10)]);
}

#[test]
fn the_exponential_of_every_number_is_the_one_v8_answers_to_the_last_bit() {
    let cases: Vec<(String, String)> = one_number_cases(include_str!("../tests/golden/js/exp.json"));
    assert!(cases.len() >= 4000);
    let wrong: Vec<String> = cases.iter().filter(|(input, output)| bits_text(exp(from_bits_text(input))) != *output).map(|(input, _)| input.clone()).collect();
    assert!(wrong.is_empty(), "{} of {} differ, the first: {:?}", wrong.len(), cases.len(), &wrong[..wrong.len().min(10)]);
}

fn one_number_cases(json: &str) -> Vec<(String, String)> {
    #[derive(serde::Deserialize)]
    struct Case {
        input: String,
        output: String,
    }
    serde_json::from_str::<Vec<Case>>(json).unwrap().into_iter().map(|case| (case.input, case.output)).collect()
}

#[test]
fn every_power_is_the_one_v8_answers_to_the_last_bit() {
    #[derive(serde::Deserialize)]
    struct Case {
        input: (String, String),
        output: String,
    }
    let cases: Vec<Case> = serde_json::from_str(include_str!("../tests/golden/js/pow.json")).unwrap();
    assert!(cases.len() >= 8000);
    let wrong: Vec<String> = cases
        .iter()
        .filter_map(|case| {
            let (x, y) = (from_bits_text(&case.input.0), from_bits_text(&case.input.1));
            let got = bits_text(pow(x, y));
            (got != case.output).then(|| format!("pow({x:e}, {y:e}) {:?}: here {got}, there {}", case.input, case.output))
        })
        .collect();
    assert!(wrong.is_empty(), "{} of {} differ, the first:\n{}", wrong.len(), cases.len(), wrong[..wrong.len().min(10)].join("\n"));
}

/// A check far larger than the golden files, run by hand:
/// `mise exec node@22 -- node tools/golden/js-math.cjs --bulk 2000000 > /some/file`, then
/// `JS_MATH_BULK=/some/file cargo test --release js::tests::every_line_of_a_bulk -- --ignored`.
#[test]
#[ignore = "needs a file made by tools/golden/js-math.cjs --bulk, named by JS_MATH_BULK"]
fn every_line_of_a_bulk_file_is_answered_as_v8_answers_it() {
    let path = std::env::var("JS_MATH_BULK").expect("JS_MATH_BULK names the file");
    let text = std::fs::read_to_string(path).unwrap();
    let (mut lines, mut wrong) = (0, Vec::new());
    for line in text.lines().filter(|line| !line.is_empty()) {
        let parts: Vec<&str> = line.split(' ').collect();
        let got = match parts.as_slice() {
            ["ln", x, _] => ln(from_bits_text(x)),
            ["exp", x, _] => exp(from_bits_text(x)),
            ["pow", x, y, _] => pow(from_bits_text(x), from_bits_text(y)),
            _ => panic!("not a line of the bulk file: {line}"),
        };
        lines += 1;
        if bits_text(got) != *parts.last().unwrap() && wrong.len() < 20 {
            wrong.push(format!("{line}: here {}", bits_text(got)));
        }
    }
    assert!(lines > 1000, "{lines} lines");
    assert!(wrong.is_empty(), "of {lines} lines, these differ (the first twenty):\n{}", wrong.join("\n"));
}

#[test]
fn an_array_index_is_a_whole_number_below_4294967295_written_the_one_way() {
    assert_eq!(array_index("0"), Some(0));
    assert_eq!(array_index("2025"), Some(2025));
    assert_eq!(array_index("4294967294"), Some(4_294_967_294));
    for none in ["4294967295", "4294967296", "99999999999", "07", "00", "-1", "-0", "+1", "1.5", "1e3", " 1", "1 ", "", "x", "\u{ff11}"] {
        assert_eq!(array_index(none), None, "{none:?}");
    }
}

#[test]
fn an_object_lists_its_array_indices_first_and_by_number() {
    assert_eq!(property_order("9", "10"), Ordering::Less);
    assert_eq!(property_order("2025", "1668"), Ordering::Greater);
    assert_eq!(property_order("7", "7"), Ordering::Equal);
    assert_eq!(property_order("2025", "0999"), Ordering::Less);
    assert_eq!(property_order("x", "0"), Ordering::Greater);
    // Other names keep the order they were added in
    assert_eq!(property_order("b", "a"), Ordering::Equal);
    assert_eq!(property_order("07", "-1"), Ordering::Equal);
}

#[test]
fn names_sorted_by_property_order_are_in_the_order_v8_lists_an_object_s_keys() {
    // tools/golden/js-property-order.cjs: names in the order they are added, and `Object.keys`
    #[derive(serde::Deserialize)]
    struct Case {
        input: Vec<String>,
        output: Vec<String>,
    }
    let cases: Vec<Case> = serde_json::from_str(include_str!("../tests/golden/js/property_order.json")).unwrap();
    assert!(cases.len() > 1400, "{}", cases.len());
    let mut wrong = Vec::new();
    for case in &cases {
        let mut got = case.input.clone();
        got.sort_by(|a, b| property_order(a, b));
        if got != case.output {
            wrong.push(format!("{:?}: here {got:?}, there {:?}", case.input, case.output));
        }
    }
    assert!(wrong.is_empty(), "{} of {} differ, the first:\n{}", wrong.len(), cases.len(), wrong[..wrong.len().min(10)].join("\n"));
}
