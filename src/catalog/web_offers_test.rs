//! The shops of web offers, asked what the TypeScript answered (tests/golden/web_offers/,
//! written by tools/golden/web_offers.cjs). webOffers.ts has no Jest file of its own: its
//! storefronts are tested with the snippets (web_snippets_test.rs).

use serde::Deserialize;
use serde_json::Value;

use super::*;
use crate::catalog::text_cases::{check, read};

#[test]
fn the_codes_known_as_regions_and_languages_are_those_the_typescripts_icu_knows() {
    let cases = read::<String, Vec<String>>(include_str!("../../tests/golden/web_offers/codes.json"));
    let codes = |name: &str| cases.iter().find(|case| case.input == name).map(|case| case.output.clone()).unwrap();
    assert_eq!(REGIONS.split(' ').collect::<Vec<_>>(), codes("regions"));
    assert_eq!(LANGUAGES.split(' ').chain(LANGUAGES_OF_THREE.split(' ')).collect::<Vec<_>>(), codes("languages"));
    // Every code of two and of three letters is found or not as the table says
    let (regions, languages): (HashSet<String>, HashSet<String>) = (codes("regions").into_iter().collect(), codes("languages").into_iter().collect());
    let letters = || (b'a'..=b'z').map(char::from);
    for (a, b) in letters().flat_map(|a| letters().map(move |b| (a, b))) {
        let code = format!("{a}{b}");
        assert_eq!(region(&code), regions.contains(&code), "{code}");
        assert_eq!(language(&code), languages.contains(&code), "{code}");
        for c in letters() {
            let code = format!("{a}{b}{c}");
            assert_eq!(language(&code), languages.contains(&code), "{code}");
            assert!(!region(&code), "{code}");
        }
    }
    for other in ["", "d", "DE", "dE", "de ", "d1", "deut", "é", "ée"] {
        assert!(!region(other) && !language(other), "{other:?}");
    }
}

#[derive(Debug, Deserialize)]
struct Shop {
    url: String,
    house: String,
}

#[test]
fn a_houses_own_shop_is_told_as_the_typescript_tells_it() {
    check(include_str!("../../tests/golden/web_offers/house_shop.json"), 4000, |shop: &Shop| house_shop(&shop.url, &shop.house));
}

#[test]
fn the_storefront_of_an_address_is_the_one_the_typescript_names() {
    check(include_str!("../../tests/golden/web_offers/storefront.json"), 3000, |url: &String| storefront(url));
}

#[test]
fn an_address_that_is_none_is_no_shop() {
    assert_eq!(storefront("not an address"), "");
    assert_eq!(storefront(""), "");
    assert!(!house_shop("dior.com", "Dior"));
    assert!(!house_shop("", ""));
}

#[derive(Debug, Deserialize)]
struct InMarket {
    currencies: Vec<String>,
    market: Market,
    table: Option<Rates>,
}

#[test]
fn the_offers_that_count_in_a_market_are_those_the_typescript_keeps() {
    check(include_str!("../../tests/golden/web_offers/market_offers.json"), 1500, |ask: &InMarket| {
        let offers: Vec<(usize, &str)> = ask.currencies.iter().map(String::as_str).enumerate().collect();
        market_offers(offers, |offer| offer.1, ask.market, ask.table.as_ref()).into_iter().map(|offer| offer.0).collect::<Vec<_>>()
    });
}

#[test]
fn one_offer_per_shop_size_and_price_is_kept_as_the_typescript_keeps_it() {
    let cases = read::<Vec<Value>, Vec<Value>>(include_str!("../../tests/golden/web_offers/distinct_offers.json"));
    assert!(cases.len() >= 700);
    for case in &cases {
        let offers: Vec<Offer> = case.input.iter().map(|offer| serde_json::from_value(offer.clone()).unwrap()).collect();
        // The offers kept are told by their places among those given
        let mut left = offers.iter().enumerate();
        let kept: Vec<usize> = distinct_offers(offers.clone()).iter().map(|kept| left.find(|(_, offer)| *offer == kept).map(|(at, _)| at).unwrap()).collect();
        let mut given = case.input.iter().enumerate();
        let there: Vec<usize> = case.output.iter().map(|kept| given.find(|(_, offer)| *offer == kept).map(|(at, _)| at).unwrap()).collect();
        assert_eq!(kept, there, "{:?}", case.input);
    }
}
