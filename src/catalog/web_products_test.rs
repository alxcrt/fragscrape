//! The tests of tests/catalog/webProducts.test.ts, and what the TypeScript answered for
//! pages, records and names made from a seed (tests/golden/web_products/, written by
//! tools/golden/web_products.cjs).

use serde::Deserialize;
use serde_json::{Value, json};

use super::*;
use crate::catalog::text_cases::{check, read};

// ---------- the pages of the Jest tests ----------

/// A value that is left out, as JavaScript's `undefined` is when an object is written as JSON
fn undefined() -> Value {
    json!("\u{0}undefined")
}

/// `{ ...base, ...extra }`, written as JSON
fn with(mut base: Value, extra: Value) -> Value {
    let fields = base.as_object_mut().unwrap();
    for (key, value) in extra.as_object().unwrap() {
        fields.insert(key.clone(), value.clone());
    }
    fields.retain(|_, value| *value != undefined());
    base
}

fn html(value: &Value) -> String {
    format!(r#"<script type="application/ld+json">{}</script>"#, js::json(value))
}

fn offer(extra: Value) -> Value {
    with(json!({ "@type": "Offer", "price": "89.90", "priceCurrency": "EUR", "availability": "https://schema.org/InStock" }), extra)
}

fn product(extra: Value) -> Value {
    with(json!({ "@type": "Product", "name": "Dior Sauvage Eau de Toilette 100 ml", "brand": { "name": "Dior" }, "offers": offer(json!({})) }), extra)
}

fn first_path(page: &Value) -> ProductPath {
    read_products(&html(page))[0].offers[0].clone()
}

fn amounts(paths: &[ProductPath]) -> Vec<Option<f64>> {
    paths.iter().map(|path| path.price.as_ref().map(|price| price.amount)).collect()
}

fn sauvage() -> Sold {
    Sold { house: "Dior".to_owned(), name: "Sauvage".to_owned(), version: Some("Eau de Toilette".to_owned()) }
}

fn names_sauvage(text: &str) -> bool {
    text.contains("Sauvage") && !text.contains("Elixir")
}

fn knows_chanel(brand: &str) -> bool {
    brand == "Chanel"
}

fn noon() -> i64 {
    clock::parse("2026-12-02T12:00:00Z").unwrap()
}

fn judge(page: &Value, link: &str, table: Option<&Rates>) -> Judgement {
    let sold = sauvage();
    let ask = JudgeAsk { sold: &sold, market: Market::Eu, names: &names_sauvage, knows_house: &knows_chanel, at: noon(), table };
    judge_products(&read_products(&html(page)), link, &ask)
}

fn judged(extra: Value, of_product: Value) -> Judgement {
    judge(&product(with(json!({ "offers": offer(extra) }), of_product)), "https://shop.example/sauvage", None)
}

fn rates() -> Rates {
    serde_json::from_value(json!({ "day": "2026-12-01", "perEuro": { "EUR": 1, "GBP": 0.8, "USD": 1.2 } })).unwrap()
}

// ---------- tests/catalog/webProducts.test.ts ----------

#[test]
fn reads_a_name_sized_bottle_with_its_own_price_currency_and_stock() {
    let path = first_path(&product(json!({})));
    assert_eq!(path.size, Some(100.0));
    assert_eq!(path.price, Some(Money { amount: 89.9, currency: "EUR".to_owned() }));
    assert_eq!(path.availability.as_deref(), Some("InStock"));
}

#[test]
fn keeps_variants_on_separate_paths_and_reads_underscore_sizes() {
    let records = read_products(&html(&product(json!({
        "@type": "ProductGroup", "offers": undefined(),
        "hasVariant": [product(json!({ "size": "50_00_ml" })), product(json!({ "size": "100_00_ml", "offers": offer(json!({ "price": 120 })) }))],
    }))));
    let read: Vec<(Option<f64>, Option<f64>)> = records[0].offers.iter().map(|path| (path.size, path.price.as_ref().map(|price| price.amount))).collect();
    assert_eq!(read, [(Some(50.0), Some(89.9)), (Some(100.0), Some(120.0))]);
}

#[test]
fn does_not_project_a_group_size_or_a_name_size_across_multiple_offers() {
    let records = read_products(&html(&product(json!({ "offers": [offer(json!({})), offer(json!({ "price": 120 }))] }))));
    assert_eq!(records[0].offers.iter().map(|path| path.size).collect::<Vec<_>>(), [None, None]);
}

#[test]
fn resolves_graph_references_without_treating_variants_as_extra_products() {
    let p = product(json!({ "offers": { "@id": "#offer" } }));
    let records = read_products(&html(&json!({ "@graph": [p, with(json!({ "@id": "#offer" }), offer(json!({})))] })));
    assert_eq!(amounts(&records[0].offers), [Some(89.9)]);
}

#[test]
fn reads_scoped_microdata() {
    let page = r#"<div itemscope itemtype="https://schema.org/Product"><b itemprop="name">Dior Sauvage 100 ml</b><span itemprop="brand">Dior</span><div itemprop="offers" itemscope itemtype="https://schema.org/Offer"><meta itemprop="price" content="88"><meta itemprop="priceCurrency" content="EUR"><link itemprop="availability" href="https://schema.org/OutOfStock"></div></div>"#;
    let path = &read_products(page)[0].offers[0];
    assert_eq!(path.size, Some(100.0));
    assert_eq!(path.price.as_ref().map(|price| price.amount), Some(88.0));
    assert_eq!(path.availability.as_deref(), Some("OutOfStock"));
}

#[test]
fn gives_no_single_price_for_an_aggregate_offer_a_unit_price_an_unknown_price_type_and_two_active_specifications() {
    for (name, extra) in [
        ("AggregateOffer", json!({ "@type": "AggregateOffer", "price": 80, "lowPrice": 80, "highPrice": 80 })),
        ("unit price", json!({ "price": undefined(), "priceSpecification": { "price": 800, "referenceQuantity": { "value": 1 } } })),
        ("unknown price type", json!({ "price": undefined(), "priceSpecification": { "price": 80, "priceType": "MemberPrice" } })),
        ("two active specifications", json!({ "price": undefined(), "priceSpecification": [{ "price": 80 }, { "price": 90 }] })),
    ] {
        assert_eq!(first_path(&product(json!({ "offers": offer(extra) }))).price, None, "{name}");
    }
}

#[test]
fn uses_a_single_sale_specification_beside_a_list_price() {
    let path = first_path(&product(json!({ "offers": offer(json!({
        "price": undefined(),
        "priceSpecification": [{ "price": 100, "priceType": "https://schema.org/ListPrice" }, { "price": "79.90", "priceCurrency": "EUR", "priceType": "https://schema.org/SalePrice" }],
    })) })));
    assert_eq!(path.price.map(|price| price.amount), Some(79.9));
}

#[test]
fn keeps_missing_stock_other_currency_condition_and_expiry_as_stated() {
    let path = first_path(&product(json!({ "offers": offer(json!({
        "availability": undefined(), "priceCurrency": "RON", "itemCondition": "https://schema.org/UsedCondition", "priceValidUntil": "2026-12-01",
    })) })));
    assert_eq!(path.availability, None);
    assert_eq!(path.conditions, ["UsedCondition"]);
    assert_eq!(path.valid_until, ["2026-12-01"]);
    assert_eq!(path.price.map(|price| price.currency).as_deref(), Some("RON"));
}

#[test]
fn does_not_read_listing_items_including_graph_references() {
    let p = with(json!({ "@id": "#p" }), product(json!({})));
    assert_eq!(read_products(&html(&json!({ "@graph": [{ "@type": "ItemList", "itemListElement": [{ "item": { "@id": "#p" } }] }, p] }))), []);
}

#[test]
fn refuses_pack_sizes() {
    assert_eq!(first_path(&product(json!({ "name": "Dior Sauvage 3 x 20 ml" }))).size, None);
}

#[test]
fn keeps_only_a_bottle_of_the_named_perfume() {
    let offers = judged(json!({}), json!({})).offers;
    assert_eq!(offers.len(), 1);
    assert_eq!((offers[0].ml, offers[0].price, offers[0].shop.as_str()), (100.0, 89.9, "shop.example"));
}

#[test]
fn refuses_another_known_house_even_when_the_name_claims_this_one() {
    assert_eq!(judged(json!({}), json!({ "brand": "Chanel" })).offers, []);
}

#[test]
fn requires_the_house_in_the_name_when_the_brand_is_unknown_or_absent() {
    assert_eq!(judged(json!({}), json!({ "brand": "My shop" })).offers.len(), 1);
    assert_eq!(judged(json!({}), json!({ "brand": "My shop", "name": "Sauvage 100 ml" })).offers, []);
}

#[test]
fn requires_the_catalog_matcher_to_name_this_perfume_first() {
    assert_eq!(judged(json!({}), json!({ "name": "Dior Sauvage Elixir 100 ml" })).offers, []);
}

#[test]
fn uses_the_own_bottle_rules_on_each_path_in_isolation() {
    assert_eq!(judged(json!({}), json!({ "name": "Dior Sauvage Eau de Toilette tester 100 ml" })).offers, []);
}

#[test]
fn requires_a_concentration_or_no_unexplained_identity_words() {
    assert_eq!(judged(json!({}), json!({ "name": "Dior Sauvage Hydrating Shampoo 100 ml" })).offers, []);
}

#[test]
fn refuses_a_record_without_a_price_in_another_currency_without_stock_sold_out_used_or_expired() {
    for (rule, extra) in [
        ("price", json!({ "price": undefined() })),
        ("currency", json!({ "priceCurrency": "RON" })),
        ("stock", json!({ "availability": undefined() })),
        ("sold out", json!({ "availability": "https://schema.org/OutOfStock" })),
        ("used", json!({ "itemCondition": "https://schema.org/UsedCondition" })),
        ("expiry", json!({ "priceValidUntil": "2026-12-01" })),
    ] {
        assert_eq!(judged(extra, json!({})).offers, [], "{rule}");
    }
}

#[test]
fn refuses_unknown_or_multiple_sizes_and_sizes_below_the_bottle_floor() {
    for name in ["Dior Sauvage", "Dior Sauvage 3 x 20 ml", "Dior Sauvage 5 ml"] {
        assert_eq!(judged(json!({}), json!({ "name": name })).offers, [], "{name}");
    }
}

#[test]
fn keeps_an_offer_valid_through_the_end_of_its_stated_day() {
    assert_eq!(judged(json!({ "priceValidUntil": "2026-12-02" }), json!({})).offers.len(), 1);
}

#[test]
fn discards_a_sold_out_path_before_testing_for_conflicting_prices() {
    let p = product(
        json!({ "offers": [offer(json!({ "size": "100 ml" })), offer(json!({ "size": "100 ml", "price": 99, "availability": "https://schema.org/OutOfStock" }))] }),
    );
    let judgement = judge(&p, "https://shop.example/sauvage", None);
    assert_eq!(judgement.offers.iter().map(|offer| offer.price).collect::<Vec<_>>(), [89.9]);
    assert!(!judgement.unresolved);
}

#[test]
fn keeps_an_orderable_sibling_while_another_size_is_sold_out() {
    let p = product(
        json!({ "offers": [offer(json!({ "size": "50 ml" })), offer(json!({ "size": "100 ml", "price": 99, "availability": "https://schema.org/OutOfStock" }))] }),
    );
    assert_eq!(judge(&p, "https://shop.example/sauvage", None).offers.iter().map(|offer| offer.ml).collect::<Vec<_>>(), [50.0]);
}

#[test]
fn retains_a_group_when_an_embedded_variant_repeats_its_id() {
    let p = product(json!({
        "@type": "ProductGroup", "@id": "#bottle", "offers": undefined(),
        "hasVariant": [product(json!({ "@id": "#bottle", "size": "100 ml", "offers": offer(json!({ "priceValidUntil": "2026-12-01" })) }))],
    }));
    assert!(judge(&p, "https://shop.example/sauvage", None).refused.contains(&Refusal::Expired));
}

#[test]
fn refuses_constrained_prices() {
    for constraint in [
        json!({ "validForMemberTier": "#loyalty" }),
        json!({ "eligibleCustomerType": "Member" }),
        json!({ "referenceQuantity": { "value": 100, "unitCode": "MLT" } }),
    ] {
        assert_eq!(judged(constraint.clone(), json!({})).offers, [], "{constraint}");
    }
}

#[test]
fn does_not_partially_read_a_document_beyond_its_node_bound() {
    let mut graph = vec![product(json!({}))];
    graph.extend((0..2001).map(|_| json!({ "@type": "Thing" })));
    assert_eq!(read_products(&html(&json!({ "@graph": graph }))), []);
}

#[test]
fn reads_a_grouped_decimal_price() {
    for price in ["1.029,90", "1,029.90"] {
        assert_eq!(judged(json!({ "price": price }), json!({})).offers[0].price, 1029.9, "{price}");
    }
}

#[test]
fn does_not_make_a_negative_observation_from_an_unsupported_availability_or_date() {
    assert!(judged(json!({ "availability": "Maybe" }), json!({})).unresolved);
    assert!(judged(json!({ "priceValidUntil": "2027-02-31" }), json!({})).unresolved);
}

#[test]
fn checks_each_explicitly_stated_brand_on_the_path() {
    assert_eq!(judged(json!({}), json!({ "brand": ["Dior", "Chanel"] })).offers, []);
}

#[test]
fn refuses_a_product_level_condition_that_is_not_new_even_with_a_new_offer() {
    for condition in ["UsedCondition", "RefurbishedCondition", "DamagedCondition"] {
        assert_eq!(
            judged(json!({ "itemCondition": "NewCondition" }), json!({ "itemCondition": format!("https://schema.org/{condition}") })).offers,
            [],
            "{condition}"
        );
    }
}

#[test]
fn retains_non_new_conditions_from_a_variant_parent() {
    assert_eq!(
        judged(json!({}), json!({ "@type": "ProductGroup", "itemCondition": "UsedCondition", "offers": undefined(), "hasVariant": [product(json!({}))] }))
            .offers,
        []
    );
}

#[test]
fn refuses_expired_or_future_price_paths() {
    for constraint in [
        json!({ "price": undefined(), "priceSpecification": { "price": 90, "validThrough": "2020-01-01T00:00:00Z" } }),
        json!({ "validFrom": "2027-01-01T00:00:00Z" }),
        json!({ "price": undefined(), "priceSpecification": { "price": 90, "validFrom": "2027-01-01T00:00:00Z" } }),
    ] {
        assert_eq!(judged(constraint.clone(), json!({})).offers, [], "{constraint}");
    }
}

#[test]
fn keeps_current_prices_when_expired_and_future_offers_quote_a_different_amount() {
    let p = product(json!({ "offers": [
        offer(json!({ "size": "100 ml", "price": 90 })),
        offer(json!({ "size": "100 ml", "price": 120, "priceValidUntil": "2020-01-01" })),
        offer(json!({ "size": "100 ml", "price": 150, "validFrom": "2027-01-01" })),
    ] }));
    assert_eq!(judge(&p, "https://shop.example/sauvage", None).offers.iter().map(|offer| offer.price).collect::<Vec<_>>(), [90.0]);
}

#[test]
fn refuses_conflicting_current_prices_after_filtering_invalid_paths() {
    let judgement = judged(json!({}), json!({ "offers": [offer(json!({ "size": "100 ml", "price": 90 })), offer(json!({ "size": "100 ml", "price": 120 }))] }));
    assert_eq!(judgement.offers, []);
    assert!(judgement.unresolved);
}

#[test]
fn keeps_an_orderable_record_in_a_convertible_currency() {
    let offers =
        judge(&product(json!({ "offers": offer(json!({ "price": 80, "priceCurrency": "GBP" })) })), "https://dior.co.uk/sauvage", Some(&rates())).offers;
    assert_eq!(offers.iter().map(|offer| (offer.price, offer.currency.as_str())).collect::<Vec<_>>(), [(80.0, "GBP")]);
}

#[test]
fn prefers_a_valid_eur_record_over_a_foreign_record_for_the_size() {
    let p = product(
        json!({ "offers": [offer(json!({ "size": "100 ml", "price": 80, "priceCurrency": "GBP" })), offer(json!({ "size": "100 ml", "price": 100 }))] }),
    );
    let offers = judge(&p, "https://dior.com/sauvage", Some(&rates())).offers;
    assert_eq!(offers.iter().map(|offer| (offer.price, offer.currency.as_str())).collect::<Vec<_>>(), [(100.0, "EUR")]);
}

#[test]
fn compares_record_conflicts_at_the_rate_of_the_day() {
    let p = product(
        json!({ "offers": [offer(json!({ "size": "100 ml", "price": 80, "priceCurrency": "GBP" })), offer(json!({ "size": "100 ml", "price": 120, "priceCurrency": "USD" }))] }),
    );
    assert_eq!(judge(&p, "https://shop.example/sauvage", Some(&rates())).offers.len(), 1);
}

// ---------- added ----------

#[test]
fn records_that_name_each_other_as_variants_without_end_are_a_page_with_none() {
    // Each of four groups names the next four times over, the last the first again: more
    // paths than can be followed, where the TypeScript would not come back
    let group = |i: usize| {
        let next = vec![json!({ "@id": format!("#v{}", if i == 3 { 1 } else { i + 1 }) }); 4];
        json!({ "@id": format!("#v{i}"), "@type": "ProductGroup", "name": "Dior Sauvage", "hasVariant": next, "offers": offer(json!({})) })
    };
    assert_eq!(read_products(&html(&json!({ "@graph": (0..4).map(group).collect::<Vec<_>>() }))), []);
    // A list whose items name each other is marked once, however many ways lead to each
    let item = |i: usize| json!({ "@id": format!("#i{i}"), "@type": "Thing", "related": vec![json!({ "@id": format!("#i{}", (i + 1) % 30) }); 30] });
    let list = json!({ "@graph": [{ "@type": "ItemList", "itemListElement": (0..30).map(item).collect::<Vec<_>>() }, product(json!({}))] });
    assert_eq!(read_products(&html(&list)).len(), 1);
}

#[test]
fn text_that_is_no_json_to_javascript_is_none_here() {
    let parsed = |text: &str| {
        let mut heap = Heap::default();
        parse_json(text, &mut heap).is_some()
    };
    for good in
        ["{}", "[]", " [1, 2.5, -0, 1e3, 1E-2, true, false, null, \"a\\u00e9\\n\"] ", "\"alone\"", "7", "{\"a\":{\"a\":[[]]}}", "1e999", "\n\t\r {\"a\" : 1}\n"]
    {
        assert!(parsed(good), "{good:?}");
    }
    for bad in [
        "",
        " ",
        "{",
        "[1,]",
        "{\"a\":1,}",
        "{'a':1}",
        "{a:1}",
        "01",
        "1.",
        ".5",
        "+1",
        "-",
        "1e",
        "tru",
        "nulll",
        "NaN",
        "[1 2]",
        "{\"a\" 1}",
        "\"a\tb\"",
        "\"\\x41\"",
        "\"\\u12\"",
        "{}{}",
        "\u{feff}{}",
        "// x\n1",
        "[",
        "]",
        "\"open",
        "{\"a\":}",
        "[,1]",
        "\u{a0}1",
    ] {
        assert!(!parsed(bad), "{bad:?}");
    }
    // Any depth is read: there is no limit but the record reader's own
    assert!(parsed(&format!("{}{}", "[".repeat(100_000), "]".repeat(100_000))));
}

#[test]
fn a_property_s_parts_are_what_javascript_splits_them_into() {
    let parts = |text: &'static str| split_spaces(text).collect::<Vec<_>>();
    assert_eq!(parts(""), [""]);
    assert_eq!(parts("a"), ["a"]);
    assert_eq!(parts("a b"), ["a", "b"]);
    assert_eq!(parts(" a  b\n"), ["", "a", "b", ""]);
    assert_eq!(parts("\u{a0}"), ["", ""]);
}

// ---------- what the TypeScript answered ----------

#[test]
fn pages_are_read_for_the_products_the_typescript_reads() {
    check(include_str!("../../tests/golden/web_products/read_products.json"), 1400, |page: &String| read_products(page));
}

#[derive(Debug, Deserialize)]
struct Rule {
    all: Vec<String>,
    none: Vec<String>,
}

impl Rule {
    /// Whether a text names the perfume, as the generator's stand-in for the catalog says
    fn names(&self, said: &str) -> bool {
        let text = format!(" {} ", normalize_text(said));
        self.all.iter().all(|word| text.contains(&format!(" {word} "))) && !self.none.iter().any(|word| text.contains(&format!(" {word} ")))
    }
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
    #[serde(default = "eu")]
    market: Market,
    #[serde(default = "noon")]
    at: i64,
    #[serde(default)]
    table: Option<Rates>,
    names: Rule,
    knows: Vec<String>,
}

fn eu() -> Market {
    Market::Eu
}

impl Asked {
    fn answer<T>(&self, judge: impl FnOnce(&JudgeAsk<'_>) -> T) -> T {
        let sold = Sold { house: self.sold.house.clone(), name: self.sold.name.clone(), version: self.sold.version.clone() };
        let names = |said: &str| self.names.names(said);
        let knows = |brand: &str| self.knows.contains(&normalize_text(brand));
        judge(&JudgeAsk { sold: &sold, market: self.market, names: &names, knows_house: &knows, at: self.at, table: self.table.as_ref() })
    }
}

#[derive(Debug, Deserialize)]
struct ToJudge {
    products: Vec<ShopProduct>,
    link: String,
    ask: Asked,
}

#[derive(Debug, Deserialize, PartialEq)]
struct Judged {
    offers: Vec<Offer>,
    refused: Vec<Refusal>,
    unresolved: bool,
}

#[test]
fn records_are_judged_as_the_typescript_judges_them() {
    check(include_str!("../../tests/golden/web_products/judge_products.json"), 1600, |case: &ToJudge| {
        let Judgement { offers, refused, unresolved } = case.ask.answer(|ask| judge_products(&case.products, &case.link, ask));
        Judged { offers, refused, unresolved }
    });
}

#[derive(Debug, Deserialize)]
struct Named {
    names: Vec<String>,
    brands: Vec<String>,
    link: String,
    ask: Asked,
}

#[test]
fn names_and_brands_are_the_perfumes_where_the_typescript_says_so() {
    check(include_str!("../../tests/golden/web_products/identity.json"), 1500, |case: &Named| {
        case.ask.answer(|ask| identity(&case.names, &case.brands, &case.link, ask))
    });
    // Every refusal is read from the golden files by the words the TypeScript gives it
    let refusals = read::<Value, Option<Refusal>>(include_str!("../../tests/golden/web_products/identity.json"));
    assert!(refusals.iter().any(|case| case.output == Some(Refusal::NotAFragrance)));
}
