//! The Jest tests of tests/catalog/webSnippets.test.ts, each `it` a test here under its
//! own sentence (an `it.each` is one test that asks every case of it), and the snippets
//! asked what the TypeScript answered (tests/golden/web_snippets/, written by
//! tools/golden/web_snippets.cjs).

use serde::Deserialize;
use serde_json::json;

use super::*;
use crate::catalog::markets::Market;
use crate::catalog::prices::{Sold, by_size};
use crate::catalog::text_cases::{check, read};

type Result = (String, Vec<SearchEvidence>);

const SNIPPET: &str = "100 ml 90 EUR";
const TITLE: &str = "Sauvage Eau de Parfum";

fn evidence(title: &str, snippet: &str) -> SearchEvidence {
    SearchEvidence { title: title.to_owned(), snippet: snippet.to_owned() }
}

/// A search result of a shop's page of the perfume
fn result(host: &str, snippet: &str, title: &str) -> Result {
    (format!("https://{host}/sauvage"), vec![evidence(title, snippet)])
}

fn quoting(host: &str, snippet: &str) -> Result {
    result(host, snippet, TITLE)
}

fn shop(host: &str) -> Result {
    quoting(host, SNIPPET)
}

fn a() -> Result {
    shop("shop-a.com")
}

fn b() -> Result {
    quoting("shop-b.co.uk", "100 ml 100 EUR")
}

fn unread(results: &[Result]) -> Vec<SnippetPage> {
    results.iter().map(|(url, _)| SnippetPage { url: url.clone(), status: SnippetStatus::Unread }).collect()
}

/// What is asked: the perfume, the market, what names it and the rates
struct Query {
    sold: Sold,
    market: Market,
    names: fn(&str) -> bool,
    table: Option<Rates>,
}

fn sold(house: &str, name: &str, version: Option<&str>) -> Sold {
    Sold { house: house.to_owned(), name: name.to_owned(), version: version.map(str::to_owned) }
}

fn ask() -> Query {
    Query {
        sold: sold("Dior", "Sauvage", Some("Eau de Parfum")),
        market: Market::Eu,
        names: |text| text.contains("Dior Sauvage") && !text.contains("Elixir") && !text.contains("Other"),
        table: None,
    }
}

fn with_rates() -> Query {
    let table =
        serde_json::from_value(json!({ "day": "2026-12-01", "perEuro": { "EUR": 1, "GBP": 0.8, "USD": 1.2, "CAD": 1.5, "SEK": 10, "NOK": 12 } })).unwrap();
    Query { table: Some(table), ..ask() }
}

fn of(house: &str, name: &str, names: fn(&str) -> bool) -> Query {
    Query { sold: sold(house, name, None), names, ..ask() }
}

impl Query {
    fn kept_of(&self, results: &[Result], read: &[SnippetPage]) -> Vec<Offer> {
        let knows_house = |_: &str| false;
        let ask = JudgeAsk { sold: &self.sold, market: self.market, names: &self.names, knows_house: &knows_house, at: 0, table: self.table.as_ref() };
        snippet_offers(&results.iter().cloned().collect(), read, &ask)
    }

    fn kept(&self, results: &[Result]) -> Vec<Offer> {
        self.kept_of(results, &unread(results))
    }
}

fn kept(results: &[Result]) -> Vec<Offer> {
    ask().kept(results)
}

fn prices(offers: &[Offer]) -> Vec<f64> {
    offers.iter().map(|offer| offer.price).collect()
}

fn sizes_and_prices(offers: &[Offer]) -> Vec<(f64, f64)> {
    offers.iter().map(|offer| (offer.ml, offer.price)).collect()
}

fn currencies(offers: &[Offer]) -> Vec<&str> {
    offers.iter().map(|offer| offer.currency.as_str()).collect()
}

#[test]
fn extracts_agreeing_offers_from_two_unread_shops_and_labels_them_unverified() {
    let offers = kept(&[a(), b()]);
    let told: Vec<_> = offers.iter().map(|o| (o.shop.as_str(), o.ml, o.price, o.verified, o.link.as_deref())).collect();
    assert_eq!(told, [("shop-a.com", 100.0, 90.0, Some(false), Some(a().0.as_str())), ("shop-b.co.uk", 100.0, 100.0, Some(false), Some(b().0.as_str()))]);
}

#[test]
fn lets_a_refusal_override_an_unread_result_at_the_same_address() {
    let mut read = unread(&[a(), b()]);
    read.push(SnippetPage { url: a().0, status: SnippetStatus::Refused });
    assert_eq!(ask().kept_of(&[a(), b()], &read), []);
}

#[test]
fn requires_an_attempted_unread_page_and_two_retailers() {
    assert_eq!(ask().kept_of(&[a(), b()], &unread(&[a()])), []);
    assert_eq!(kept(&[a()]), []);
}

#[test]
fn counts_two_domains_of_one_name_as_one_retailer() {
    for (one, two) in [("www.shop.co.uk", "de.shop.co.uk"), ("notino.de", "notino.fr"), ("notino.de", "notino.at")] {
        assert_eq!(kept(&[shop(one), shop(two)]), [], "{one} and {two}");
    }
}

#[test]
fn requires_agreement_for_each_size() {
    assert_eq!(kept(&[a(), quoting("other.com", "50 ml 90 EUR")]), []);
}

#[test]
fn includes_the_fifteen_percent_boundary_and_rejects_prices_beyond_it() {
    assert_eq!(kept(&[quoting("low.com", "100 ml 100 EUR"), quoting("high.com", "100 ml 115 EUR")]).len(), 2);
    assert_eq!(kept(&[quoting("low.com", "100 ml 100 EUR"), quoting("high.com", "100 ml 115.01 EUR")]), []);
    assert_eq!(kept(&[quoting("low.com", "100 ml 100 EUR"), quoting("high.com", "100 ml 135 EUR")]), []);
}

#[test]
fn keeps_the_largest_agreeing_group_and_excludes_its_outlier() {
    assert_eq!(kept(&[a(), b(), quoting("expensive.com", "100 ml 200 EUR")]).len(), 2);
}

#[test]
fn does_not_multiply_repeated_pages_or_let_them_shift_agreement() {
    let mut results: Vec<Result> = (0..10).map(|n| (format!("{}/{n}", a().0), a().1)).collect();
    results.extend([b(), quoting("expensive.com", "100 ml 200 EUR")]);
    assert_eq!(kept(&results).len(), 2);
}

#[test]
fn excludes_a_retailer_whose_quotes_conflict_for_that_size() {
    assert_eq!(kept(&[a(), (format!("{}/de", a().0), quoting("shop-a.com", "100 ml 98 EUR").1), b()]), []);
}

#[test]
fn rejects_contrary_missing_or_ambiguous_evidence() {
    for snippet in [
        "100 ml. Eau de Parfum.",
        "100 ml (45 reviews)",
        "100 ml $90 USD",
        "100 ml -90 EUR",
        "100 ml \u{2212}90 EUR",
        "100 ml 0 EUR",
        "100 ml 100000 EUR",
        "100 ml UVP 90 EUR",
        "100 ml shipping 90 EUR",
        "100 ml ~~90 EUR~~",
        "14 ml 90 EUR",
        "100 ml 90 EUR ausverkauft",
        "100 ml 90 EUR out of stock",
        "Tester ohne Deckel 100 ml 90 EUR",
        "100 ml 90 EUR refill",
        "Sample 100 ml 90 EUR",
        "Decant 100 ml 90 EUR",
        "100 ml 90 EUR / 100 ml",
        "90 EUR per 100 ml",
        "100 ml (90 EUR / l)",
        "100 ml €90 €100",
    ] {
        assert_eq!(kept(&[quoting("one.com", snippet), quoting("two.com", snippet)]), [], "{snippet}");
    }
}

#[test]
fn reads_the_quoted_amount() {
    for price in ["90,00 €", "EUR 90.00", "90 €", "EUR 90.-", "90,\u{2013} €", "90,5 EUR"] {
        assert_eq!(kept(&[quoting("one.com", &format!("100 ml {price}")), b()]).len(), 2, "{price}");
    }
}

#[test]
fn reads_grouped_amounts() {
    for price in ["1.090,50 €", "€1,090.50", "1 090,50 EUR", "1\u{202f}090,50 €"] {
        assert_eq!(prices(&kept(&[quoting("one.com", &format!("100 ml {price}")), quoting("two.com", "100 ml 1100 EUR")])), [1090.5, 1100.0], "{price}");
    }
}

#[test]
fn reads_the_sale_price_rather_than_uvp_or_shipping() {
    assert_eq!(prices(&kept(&[quoting("one.com", "100 ml UVP 129,00 € jetzt 89,00 € Versand 5 EUR"), quoting("two.com", "100 ml 90 EUR")])), [89.0, 90.0]);
}

#[test]
fn does_not_mistake_sizes_for_prices_or_swap_prices_across_sizes() {
    let offers = kept(&[quoting("one.com", "50 ml 65,00 € · 100 ml 95,00 €"), quoting("two.com", "50 ml 66,90 € · 100 ml 98,00 €")]);
    assert_eq!(sizes_and_prices(&offers), [(50.0, 65.0), (100.0, 95.0), (50.0, 66.9), (100.0, 98.0)]);
    assert_eq!(prices(&kept(&[quoting("one.com", "100 ml 129,00 €"), quoting("two.com", "100 ml Flakon 125,95 €")])), [129.0, 125.95]);
}

#[test]
fn reads_prices_before_sizes_and_rounded_ounce_labels() {
    let offers = kept(&[quoting("one.com", "€90 3.4 fl oz"), quoting("two.com", "100 ml 95 EUR")]);
    assert_eq!(offers.iter().map(|offer| offer.ml).collect::<Vec<_>>(), [100.0, 100.0]);
}

#[test]
fn uses_the_us_currency_markers_for_us_offers() {
    let us = Query { market: Market::Us, ..ask() };
    assert_eq!(currencies(&us.kept(&[quoting("one.us", "100 ml $90"), quoting("two.com", "100 ml 95 USD")])), ["USD", "USD"]);
}

#[test]
fn rejects_a_title_by_the_record_identity_rules() {
    for title in ["Dior Other Eau de Parfum", "Sauvage Elixir", "Sauvage Eau de Toilette", "Sauvage Eau de Parfum refill"] {
        assert_eq!(kept(&[result("one.com", "100 ml 90 EUR", title), b()]), [], "{title}");
    }
}

#[test]
fn does_not_combine_a_matching_title_with_another_results_snippet() {
    let two = vec![evidence("Sauvage Eau de Parfum", "100 ml"), evidence("Dior Other Eau de Parfum", "100 ml 90 EUR")];
    assert_eq!(kept(&[(a().0, two), b()]), []);
}

#[test]
fn rejects_a_forbidden_host() {
    for host in ["ebay.de", "www.idealo.de", "amazon.co.uk"] {
        assert_eq!(kept(&[shop(host), b()]), [], "{host}");
    }
}

#[test]
fn merges_domains_with_a_shared_shop_product_id() {
    let one: Result = ("https://parfum-zentrum.de/sauvage_z903408/".to_owned(), a().1);
    let two: Result = ("https://parfumsetmoi.fr/sauvage_z903408/".to_owned(), b().1);
    assert_eq!(kept(&[one.clone(), two.clone()]), []);
    assert_eq!(kept(&[one, two, quoting("third.com", "100 ml 95 EUR")]), []);
}

#[test]
fn keeps_independent_shops_sharing_a_gtin() {
    for id in ["96385074", "036000291452", "3348901419628", "03348901419628"] {
        assert_eq!(kept(&[(format!("{}-{id}", a().0), a().1), (format!("{}-{id}", b().0), b().1)]).len(), 2, "{id}");
    }
}

#[test]
fn still_treats_an_invalid_gtin_like_token_as_a_shop_id() {
    assert_eq!(kept(&[(format!("{}-3348901419629", a().0), a().1), (format!("{}-3348901419629", b().0), b().1)]), []);
}

#[test]
fn does_not_read_what_is_not_the_bottles_price_as_it() {
    for marker in [
        "recommended retail price",
        "list price",
        "original price",
        "prix de vente conseillé",
        "gratisversand ab",
        "free shipping over",
        "versandkostenfrei ab",
        "versand innerhalb deutschlands ab",
        "kostenlos ab",
        "eau de parfum desde",
        "à partir de",
        "starting at",
    ] {
        assert_eq!(prices(&kept(&[quoting("one.com", &format!("100 ml {marker} 129 EUR now 90 EUR")), b()])), [90.0, 100.0], "{marker}");
    }
}

#[test]
fn does_not_round_a_fractional_cent_agreement_limit_upward() {
    assert_eq!(kept(&[quoting("one.com", "100 ml 89.99 EUR"), quoting("two.com", "100 ml 103.49 EUR")]), []);
}

#[test]
fn accepts_the_house_alone_each_country_storefront_at_the_price_it_asks() {
    let zara = of("Zara", "Elegantly Tokyo", |name| name.contains("Elegantly Tokyo"));
    let country = |code: &str, price: f64| -> Result {
        (format!("https://www.zara.com/{code}/en/elegantly-tokyo"), vec![evidence("Elegantly Tokyo EDP 100 ml", &format!("100 ml {price} EUR"))])
    };
    let offers = zara.kept(&[country("es", 29.95), country("ie", 35.95)]);
    assert_eq!(offers.iter().map(|o| (o.shop.as_str(), o.price)).collect::<Vec<_>>(), [("zara.com/es", 29.95), ("zara.com/ie", 35.95)]);
    let by_size = by_size(&offers);
    assert_eq!(by_size.len(), 1);
    assert_eq!((by_size[0].ml, by_size[0].price, by_size[0].low, by_size[0].high, by_size[0].shops), (100.0, 32.95, 29.95, 35.95, 2));
    assert!(offers.iter().all(|offer| offer.verified == Some(false)));
    assert_eq!(kept(&[shop("shop.example")]), []);
}

#[test]
fn never_answers_a_house_price_that_no_storefront_asks() {
    let lush = of("Lush", "Chelsea Morning", |name| name.contains("Chelsea Morning"));
    let page = |path: &str, snippet: &str| -> Result {
        (format!("https://www.lush.com/{path}/p/chelsea-morning-perfume"), vec![evidence("Chelsea Morning | Perfume | LUSH", snippet)])
    };
    let offers = lush.kept(&[page("de/de", "Suche dir eine Größe aus28,00 €28,00 €30ml"), page("ie/en", "Select size€25.00€25.0030ml")]);
    assert_eq!(offers.iter().map(|o| (o.shop.as_str(), o.ml, o.price)).collect::<Vec<_>>(), [("lush.com/de", 30.0, 28.0), ("lush.com/ie", 30.0, 25.0)]);
}

#[test]
fn lets_a_house_shop_count_alone() {
    for host in ["dior.com", "www.dior.fr"] {
        assert_eq!(kept(&[shop(host)]).len(), 1, "{host}");
    }
}

#[test]
fn does_not_accept_an_unrelated_domain_containing_the_house_name() {
    assert_eq!(kept(&[shop("diorshop.example")]), []);
}

#[test]
fn recognizes_a_compacted_house_suffix_of_at_least_six_letters() {
    let query = of("Maison Francis Kurkdjian", "APOM Homme", |_| true);
    assert_eq!(query.kept(&[result("franciskurkdjian.com", "100 ml 120 EUR", "APOM Homme")]).len(), 1);
    assert_eq!(query.kept(&[result("kurk.com", "100 ml 120 EUR", "APOM Homme")]), []);
}

#[test]
fn keeps_a_gbp_house_snippet_in_its_original_currency_when_eur_is_absent() {
    let offers = with_rates().kept(&[quoting("dior.co.uk", "30 ml £25")]);
    assert_eq!(offers.iter().map(|o| (o.ml, o.price, o.currency.as_str(), o.verified)).collect::<Vec<_>>(), [(30.0, 25.0, "GBP", Some(false))]);
}

#[test]
fn compares_retailer_agreement_and_conflicts_after_conversion() {
    let query = with_rates();
    assert_eq!(query.kept(&[quoting("one.co.uk", "100 ml 80 GBP"), quoting("two.us", "100 ml 132 USD")]).len(), 2);
    assert_eq!(query.kept(&[quoting("one.co.uk", "100 ml 80 GBP"), quoting("two.us", "100 ml 138.01 USD")]), []);
    let other = ("https://one.co.uk/sauvage/other".to_owned(), quoting("one.co.uk", "100 ml 120 USD").1);
    assert_eq!(query.kept(&[quoting("one.co.uk", "100 ml 80 GBP"), other, quoting("two.us", "100 ml 132 USD")]).len(), 2);
}

#[test]
fn prefers_eur_quotes_over_gbp_quotes_for_the_same_size() {
    let offers = with_rates().kept(&[quoting("dior.co.uk", "100 ml 80 GBP"), quoting("dior.fr", "100 ml 100 EUR")]);
    assert_eq!(offers.iter().map(|o| (o.currency.as_str(), o.price)).collect::<Vec<_>>(), [("EUR", 100.0)]);
}

#[test]
fn does_not_infer_an_ambiguous_dollar_from_the_requested_market() {
    let us = Query { market: Market::Us, ..with_rates() };
    assert_eq!(us.kept(&[quoting("one.com", "100 ml $90"), quoting("two.com", "100 ml $95")]), []);
}

#[test]
fn uses_a_country_domain_or_adjacent_code_to_disambiguate_signs() {
    let query = with_rates();
    assert_eq!(currencies(&query.kept(&[quoting("one.ca", "100 ml $90"), quoting("two.com", "100 ml $95 CAD")])), ["CAD", "CAD"]);
    assert_eq!(currencies(&query.kept(&[quoting("one.se", "100 ml 900 kr"), quoting("two.com", "100 ml 950 SEK")])), ["SEK", "SEK"]);
    assert_eq!(query.kept(&[quoting("one.com", "100 ml 900 kr"), quoting("two.com", "100 ml 950 kr")]), []);
}

#[test]
fn requires_rates_for_a_foreign_quote_and_refuses_an_unknown_currency() {
    assert_eq!(kept(&[quoting("dior.co.uk", "30 ml 25 GBP")]), []);
    assert_eq!(with_rates().kept(&[quoting("dior.com", "30 ml 25 XYZ")]), []);
}

#[test]
fn reads_identical_adjacent_display_prices() {
    for snippet in ["€25.00€25.0030ml", "28,00 €28,00 €30ml", "£25.00£25.0030ml"] {
        let offers = with_rates().kept(&[quoting("dior.co.uk", snippet)]);
        assert_eq!(sizes_and_prices(&offers), [(30.0, if snippet.starts_with("28") { 28.0 } else { 25.0 })], "{snippet}");
    }
}

#[test]
fn does_not_normalize_different_or_incomplete_adjacent_display_prices() {
    assert_eq!(with_rates().kept(&[quoting("dior.co.uk", "€25.00€28.0030ml")]), []);
    assert_eq!(with_rates().kept(&[quoting("dior.co.uk", "€25.00€25.0")]), []);
}

#[test]
fn does_not_treat_conflicting_snippets_at_the_same_house_address_as_country_prices() {
    let two = vec![evidence("Sauvage Eau de Parfum", "100 ml 90 EUR"), evidence("Sauvage Eau de Parfum", "100 ml 98 EUR")];
    assert_eq!(kept(&[(a().0.replace("shop-a.com", "dior.com"), two)]), []);
}

#[test]
fn reads_the_adjacent_currency_code() {
    for price in ["USD $90", "$90 USD", "90 $ USD", "US$90"] {
        let offers = with_rates().kept(&[quoting("one.com", &format!("100 ml {price}")), quoting("two.com", "100 ml 95 USD")]);
        assert_eq!(currencies(&offers), ["USD", "USD"], "{price}");
    }
}

#[test]
fn refuses_contradictory_currency_codes_beside_a_sign() {
    assert_eq!(with_rates().kept(&[quoting("dior.com", "100 ml USD $90 CAD")]), []);
}

#[test]
fn uses_a_house_as_the_second_agreeing_retailer_for_another_shop() {
    assert_eq!(kept(&[shop("dior.com"), b()]).len(), 2);
}

#[test]
fn does_not_use_letters_inside_a_word_as_an_adjacent_currency_code() {
    assert_eq!(with_rates().kept(&[quoting("one.com", "100 ml bogusUSD $90"), quoting("two.com", "100 ml bogusUSD $95")]), []);
}

#[test]
fn names_the_storefront_of_an_address() {
    for (url, shop) in [
        ("https://www.lush.com/de/de/p/chelsea-morning-perfume", "lush.com/de"),
        ("https://www.zara.com/es/en/elegantly-tokyo-edp-30ml-p20110782.html", "zara.com/es"),
        ("https://www.dior.com/fr_fr/beauty/products/sauvage", "dior.com/fr_fr"),
        ("https://us.louisvuitton.com/fra-fr/produits/imagination", "us.louisvuitton.com/fra-fr"),
        ("https://www.chanel.com/fr/parfums/p/107450/bleu-de-chanel/", "chanel.com/fr"),
        ("https://shop.example/men/sauvage", "shop.example"),
        ("https://shop.example/pd/12345", "shop.example"),
        ("https://shop.example/sauvage-100ml", "shop.example"),
        ("https://th.lush.com/en/product/chelsea-morning-perfume", "th.lush.com/en"),
    ] {
        assert_eq!(storefront(url), shop, "{url}");
    }
}

// Seen in real snippets: a free-delivery threshold and another bottle's "from" price, each paired with the page's size
#[test]
fn reads_no_price_of_a_threshold_or_a_from_price() {
    for snippet in [
        "100 ml - versand: 4,99 € · kostenlos ab 49 €",
        "Parfümerie Becker - versandkostenfrei ab 39,00 € ... 100 ml Spray verfügbar",
        "100 ml ... kostenloser Versand innerhalb Deutschlands ab 80 €",
        "100 ml ... completa tu rutina: eau de parfum desde 83,00 €",
    ] {
        assert_eq!(kept(&[quoting("one.com", snippet), quoting("two.com", snippet)]), [], "{snippet}");
    }
}

#[test]
fn reads_no_currency_from_a_letter_sign_inside_a_word() {
    assert_eq!(prices(&kept(&[quoting("one.be", "voir 19 résultats ... 100 ml 90 EUR"), b()])), [90.0, 100.0]);
}

fn louis_vuitton() -> Query {
    of("Louis Vuitton", "Pacific Chill", |name| name.contains("Pacific Chill"))
}

// Louis Vuitton's pages, as the search tool gave them on 2 December: each page's price is its selected size's, which the text does not name
#[test]
fn reads_no_size_for_a_price_followed_by_a_list_of_sizes() {
    for (url, snippet) in [
        (
            "https://fr.louisvuitton.com/fra-fr/produits/parfum-pacific-chill-nvprod7220018v/LP0461",
            "**LP0461** Personnalisable et rechargeable # Parfum Pacific Chill 440,00 € ## Taille - 100ml - 200ml - 100ml - 200ml ... Disponible exclusivement sur louisvuitton.com",
        ),
        (
            "https://de.louisvuitton.com/deu-de/produkte/pacific-chill-duft-nvprod7220018v/LP0461",
            "**LP0461** Personalisier- und nachfüllbar # Pacific Chill Duft 440,00 € ## Größe - 100ML Zerstäuber - 3.4 FL.OZ - 200ML Zerstäuber - 6.8 FL.OZ ... Exklusiv erhältlich auf louisvuitton.de",
        ),
    ] {
        assert_eq!(louis_vuitton().kept(&[(url.to_owned(), vec![evidence("Parfum Pacific Chill | LOUIS VUITTON", snippet)])]), [], "{url}");
    }
}

#[test]
fn pairs_a_price_with_the_size_right_before_it_after_a_list_of_the_sizes() {
    let snippet = "contenancetaille150ml - 50ml 121,00 € ... - 150ml 215,00 €";
    assert_eq!(
        sizes_and_prices(&kept(&[quoting("one.fr", snippet), quoting("two.fr", snippet)])),
        [(50.0, 121.0), (150.0, 215.0), (50.0, 121.0), (150.0, 215.0)]
    );
}

#[test]
fn reads_each_size_of_a_houses_list_at_its_own_price() {
    let chanel = of("Chanel", "N°5 Eau Première", |name| name.contains("EAU PREMIÈRE"));
    let url = "https://www.chanel.com/lt/fragrance/p/105230/n5-eau-premiere-spray/";
    let snippet = "# N°5 EAU PREMIÈRE SPRAY More details Ref. 105230 91 € ... 35 ml - 35 ml 91 € - 50 ml 131 € ... N°5, the very essence of femininity.";
    let offers = chanel.kept(&[(url.to_owned(), vec![evidence("N°5 EAU PREMIÈRE SPRAY - 35 ml - Fragrance - Chanel", snippet)])]);
    assert_eq!(offers.iter().map(|o| (o.shop.as_str(), o.ml, o.price)).collect::<Vec<_>>(), [("chanel.com/lt", 35.0, 91.0), ("chanel.com/lt", 50.0, 131.0)]);
}

// The same pages when the search tool cuts the list after its first size (seen live on 2 December, 13:31 UTC+2)
#[test]
fn reads_no_size_that_opens_a_section_after_the_price() {
    for (url, snippet) in [
        (
            "https://fr.louisvuitton.com/fra-fr/produits/parfum-pacific-chill-nvprod7220018v/LP0461",
            "**LP0461** Personnalisable et rechargeable # Parfum Pacific Chill 440,00 € ## Taille - 100ml ... Disponible exclusivement sur louisvuitton.com",
        ),
        (
            "https://de.louisvuitton.com/deu-de/produkte/pacific-chill-duft-nvprod7220018v/LP0461",
            "**LP0461** Personalisier- und nachfüllbar # Pacific Chill Duft 440,00 € ## Größe - 100ML Zerstäuber - 3.4 FL.OZ ...",
        ),
    ] {
        assert_eq!(louis_vuitton().kept(&[(url.to_owned(), vec![evidence("Parfum Pacific Chill | LOUIS VUITTON", snippet)])]), [], "{url}");
    }
}

#[test]
fn still_reads_a_price_before_its_size_within_a_section_and_a_headings_size_before_its_price() {
    let zara = of("Zara", "Elegantly Tokyo", |name| name.contains("ELEGANTLY TOKYO"));
    let url = "https://www.zara.com/es/en/elegantly-tokyo-edp-30ml--1-01-fl-oz---p20110782.html";
    let snippet = "# ELEGANTLY TOKYO ## EAU DE PARFUM 53.17 EUR/100ml ## Description ... 15.95 EUR 1. / ELEGANTLY TOKYO EDP 30ML (1.01 FL.OZ).";
    assert_eq!(sizes_and_prices(&zara.kept(&[(url.to_owned(), vec![evidence("ELEGANTLY TOKYO EDP 30ML (1.01 FL.OZ).", snippet)])])), [(30.0, 15.95)]);
    assert_eq!(prices(&kept(&[quoting("one.com", "## Sauvage 100 ml\n90 EUR"), quoting("two.com", "## Sauvage 100 ml\n95 EUR")])), [90.0, 95.0]);
}

#[test]
fn does_not_read_a_perfume_names_hash_as_a_heading() {
    assert_eq!(prices(&kept(&[quoting("one.com", "90 EUR Rule #6 Daring 100 ml"), quoting("two.com", "95 EUR Rule #6 Daring 100 ml")])), [90.0, 95.0]);
}

// ---------- what the TypeScript answered ----------

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

#[test]
fn the_signs_and_codes_of_currencies_are_those_the_typescripts_icu_gave() {
    let signs = read::<String, Vec<String>>(include_str!("../../tests/golden/web_snippets/signs.json"));
    assert_eq!(signs.len(), SIGNS.len());
    for (case, (sign, means)) in signs.iter().zip(SIGNS) {
        assert_eq!((case.input.as_str(), case.output.join(" ")), (sign, means.to_owned()));
    }
    let listed = read::<String, Vec<String>>(include_str!("../../tests/golden/web_snippets/codes.json"));
    assert_eq!(codes().collect::<Vec<_>>(), listed[0].output);
    assert_eq!(MONEY.code_names.len(), 162);
    // Every three letters are a code or none, as the list says
    let letters = || (b'a'..=b'z').map(char::from);
    for a in letters() {
        for b in letters() {
            for c in letters() {
                let word = format!("{a}{b}{c}");
                assert_eq!(MONEY.code_at(&units(&word), 0), listed[0].output.iter().find(|code| **code == word).map(String::as_str), "{word}");
            }
        }
    }
    // At one place no more signs stand than there are lengths of signs
    assert_eq!(SIGNS.iter().map(|(sign, _)| js::len(sign)).max(), Some(5));
}

#[test]
fn two_letters_at_the_end_of_a_host_stand_for_the_region_the_typescripts_icu_names() {
    check(include_str!("../../tests/golden/web_snippets/regions.json"), 676, |suffix: &String| {
        // "$" may be the dollar of thirty countries: the one of the region is told by its code's start
        REGIONS_NOW.iter().find(|(old, _)| old == suffix).map_or_else(|| suffix.to_uppercase(), |(_, now)| (*now).to_owned())
    });
}

#[test]
fn a_text_is_made_plain_as_the_typescript_makes_it() {
    check(include_str!("../../tests/golden/web_snippets/plain.json"), 1600, |text: &String| plain(text));
}

#[test]
fn a_snippet_says_a_bottle_cannot_be_had_where_the_typescript_reads_so() {
    check(include_str!("../../tests/golden/web_snippets/unavailable.json"), 1500, |text: &String| unavailable(text));
}

#[test]
fn the_words_before_a_figure_say_it_is_not_the_price_where_the_typescript_reads_so() {
    check(include_str!("../../tests/golden/web_snippets/not_the_price.json"), 2500, |text: &String| MONEY.not_the_price(&units(text)));
}

#[derive(Debug, Deserialize, PartialEq)]
struct Found {
    start: usize,
    end: usize,
    figure: String,
    markers: Vec<String>,
}

#[derive(Debug, Deserialize, PartialEq)]
struct Looked {
    flat: String,
    amounts: Vec<Found>,
}

#[test]
fn a_snippet_is_laid_flat_and_its_amounts_found_where_the_typescript_finds_them() {
    check(include_str!("../../tests/golden/web_snippets/amounts.json"), 6000, |snippet: &String| {
        let flat = MONEY.flat(snippet);
        let amounts = MONEY
            .amounts(&flat)
            .into_iter()
            .map(|found| Found {
                start: found.start,
                end: found.end,
                figure: String::from_utf16(&flat[found.figure.0..found.figure.1]).unwrap(),
                markers: found.markers.iter().map(|marker| (*marker).to_owned()).collect(),
            })
            .collect();
        Looked { flat: String::from_utf16(&flat).unwrap(), amounts }
    });
}

#[derive(Debug, Deserialize)]
struct Marked {
    markers: Vec<String>,
    url: String,
}

#[test]
fn a_sign_means_the_currency_the_typescript_says_it_means() {
    check(include_str!("../../tests/golden/web_snippets/currency_of.json"), 2000, |case: &Marked| {
        currency_of(&case.markers.iter().map(String::as_str).collect::<Vec<_>>(), &case.url).map(str::to_owned)
    });
}

#[derive(Debug, Deserialize)]
struct Quoting {
    snippet: String,
    url: String,
    currency: String,
    table: Option<Rates>,
}

#[derive(Debug, Deserialize, PartialEq)]
struct QuoteSaid {
    ml: f64,
    price: f64,
    currency: String,
}

#[test]
fn a_snippet_quotes_the_sizes_and_prices_the_typescript_reads_in_it() {
    check(include_str!("../../tests/golden/web_snippets/quotes.json"), 6300, |case: &Quoting| {
        quotes(&case.snippet, &case.url, &case.currency, case.table.as_ref())
            .into_iter()
            .map(|quote| QuoteSaid { ml: quote.ml, price: quote.price, currency: quote.currency.to_owned() })
            .collect::<Vec<_>>()
    });
}

#[test]
fn a_word_is_a_gtin_where_the_typescript_says_so() {
    check(include_str!("../../tests/golden/web_snippets/gtin.json"), 600, |word: &String| gtin(word));
}

#[test]
fn an_address_holds_the_product_ids_the_typescript_finds_in_it() {
    check(include_str!("../../tests/golden/web_snippets/product_ids.json"), 900, |url: &String| product_ids(url));
}

#[derive(Debug, Deserialize)]
struct ShopPage {
    shop: String,
    url: String,
}

#[test]
fn shops_are_the_retailers_the_typescript_joins_them_to() {
    check(include_str!("../../tests/golden/web_snippets/retailers.json"), 500, |pages: &Vec<ShopPage>| {
        let pages: Vec<(&str, &str)> = pages.iter().map(|page| (page.shop.as_str(), page.url.as_str())).collect();
        retailers(&pages).into_iter().map(|(shop, retailer)| (shop.to_owned(), retailer.to_owned())).collect::<Vec<_>>()
    });
}

#[derive(Debug, Deserialize)]
struct Rule {
    all: Vec<String>,
    none: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct SoldAs {
    house: String,
    name: String,
    version: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Asked {
    sold: SoldAs,
    market: Market,
    names: Rule,
    knows: Vec<String>,
    #[serde(default)]
    table: Option<Rates>,
}

#[derive(Debug, Deserialize)]
struct Evidence {
    title: String,
    snippet: String,
}

#[derive(Debug, Deserialize)]
struct Search {
    results: Vec<(String, Vec<Evidence>)>,
    pages: Vec<SnippetPage>,
    ask: Asked,
}

#[test]
fn whole_searches_keep_the_offers_the_typescript_keeps_written_as_it_stores_them() {
    check(include_str!("../../tests/golden/web_snippets/snippet_offers.json"), 1800, |case: &Search| {
        let sold = Sold { house: case.ask.sold.house.clone(), name: case.ask.sold.name.clone(), version: case.ask.sold.version.clone() };
        // What the catalog knows is stood in for by the rules of the case, as in the generator
        let names = |said: &str| {
            let text = format!(" {} ", normalize_text(said));
            case.ask.names.all.iter().all(|word| text.contains(&format!(" {word} ")))
                && !case.ask.names.none.iter().any(|word| text.contains(&format!(" {word} ")))
        };
        let knows = |brand: &str| case.ask.knows.contains(&normalize_text(brand));
        let ask = JudgeAsk { sold: &sold, market: case.ask.market, names: &names, knows_house: &knows, at: 0, table: case.ask.table.as_ref() };
        let results: IndexMap<String, Vec<SearchEvidence>> =
            case.results.iter().map(|(url, said)| (url.clone(), said.iter().map(|one| evidence(&one.title, &one.snippet)).collect())).collect();
        js::json(&snippet_offers(&results, &case.pages, &ask))
    });
    // Some of them keep offers, of one shop and of several
    let kept = read::<serde_json::Value, String>(include_str!("../../tests/golden/web_snippets/snippet_offers.json"));
    assert!(kept.iter().filter(|case| case.output != "[]").count() > 400);
}
