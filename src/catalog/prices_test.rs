use std::cell::RefCell;
use std::rc::Rc;

use serde_json::{Value, json};

use super::*;
use crate::catalog::catalog;
use crate::catalog::markets::{MARKETS, market_for, market_order};
use crate::catalog::text_cases::{bits, check, read};
use crate::catalog::upstream::{origin_of, transport};
use crate::database::{self, Db};
use crate::logger::Level;

const EU: Market = Market::Eu;
const US: Market = Market::Us;
const LIST: Via = Via::List;
const SEARCH: Via = Via::Search;

/// A database in memory with the catalog's tables: what every test of stored prices starts from.
fn set_up() -> Rc<Db> {
    let db = database::initialize_in_memory();
    catalog::init_catalog().unwrap();
    db
}

fn some(sizes: &[f64]) -> Vec<Option<f64>> {
    sizes.iter().copied().map(Some).collect()
}

fn none(count: usize) -> Vec<Option<f64>> {
    vec![None; count]
}

fn labels(labels: &[&str]) -> Vec<Option<f64>> {
    labels.iter().map(|label| size_in_ml(label)).collect()
}

/// `expect(x).toBeCloseTo(y, digits)`
#[track_caller]
fn close(got: f64, expected: f64, digits: i32) {
    assert!((got - expected).abs() < 10f64.powi(-digits) / 2.0, "{got} is not close to {expected}");
}

/// A moment as seconds since 1970: "2026-12-02T10:00:00Z"
fn seconds(moment: &str) -> i64 {
    clock::parse(moment).unwrap() / 1000
}

/// One offer as the first source's offers page has it (1 December 2026)
fn card_with(shop: &str, price: &str, size: Option<&str>, sign: Option<&str>, href: Option<&str>) -> String {
    let (whole, part) = price.split_once('.').unwrap_or((price, "undefined"));
    let default_href = format!(
        "https://www.dpbolvw.net/click-7518701-14472060?url={}",
        js::encode_uri_component(&format!(
            "https://www.{}/christian-dior-mens-sauvage-edt-spray-fragrances-3348901520195.html",
            shop.strip_suffix(" (US)").unwrap_or(shop).to_lowercase()
        ))
    );
    let href = href.map_or(default_href, str::to_owned).replace('&', "&amp;");
    let sign = sign.unwrap_or("$");
    let size = size.map_or(String::new(), |size| format!(" <span class=\"label_a small ml-0-5\">{size}</span>"));
    format!(
        "<div class=\"col\">
 <a href=\"{href}\" class=\"card\" target=\"_blank\">
 <img src=\"https://img.parfumo.de/programs/20.png\" class=\"prog_img\" alt=\"{shop}\">
 <div class=\"prod_img\"><img src=\"https://media.parfumo.com/products/b0/b0_34530a_200.jpg\" loading=\"lazy\"></div>
 <div class=\"price pblue bold\">
 <span class=\"price-split\"><span class=\"price-int\">{whole}</span><span class=\"price-sup\">{part}<span class=\"price-cur\">{sign}</span></span></span>{size}
 </div>
 <div class=\"shipping mt-0-5 mb-0-5\"><span class=\"nowrap\">71.24 $ / oz,</span> <span class=\"nowrap\">0.00 $ Shipping</span></div>
 </a>
 </div>"
    )
}

fn card(shop: &str, price: &str, size: &str) -> String {
    card_with(shop, price, Some(size), None, None)
}

fn page(cards: &[String]) -> String {
    format!(
        "<html><head><title>Sauvage by Dior (Eau de Toilette) Preise</title></head><body>
 <div class=\"prices-header-actions flex items-center ml-1\"></div>
 <h3 class=\"text-xl mt-2 mb-0-5\">Offers<span class=\"label_a dark ml-0-5\">Sponsored</span></h3>
 <div class=\"prices-grid mt-0-5 mb-4\">{}</div>
 <div class=\"ebay_wrapper\"><div class=\"prices-grid products-grid-ebay mt-0-5 hide\"></div></div>
 <div class=\"sim_grid\"><a href=\"https://www.parfumo.com/Perfumes/Dior/Sauvage_Eau_de_Parfum/prices?ref=b3RoZXI=\" class=\"sim_item\">Sauvage</a></div>
 </body></html>",
        cards.join("\n")
    )
}

fn offer(shop: &str, ml: f64, price: f64, currency: &str, link: Option<&str>) -> Offer {
    Offer { shop: shop.to_owned(), ml, price, currency: currency.to_owned(), link: link.map(str::to_owned), title: None, verified: None }
}

fn sold(house: &str, name: &str, version: Option<&str>) -> Sold {
    Sold { house: house.to_owned(), name: name.to_owned(), version: version.map(str::to_owned) }
}

fn priced(shop: &str, ml: f64, price: f64) -> Priced {
    Priced { shop: shop.to_owned(), ml, price }
}

fn held_of(offers: Option<Vec<Offer>>, at: Option<i64>, seen_at: Option<i64>) -> Held {
    Held { offers, at, seen_at, fresh: true, due: false, failures: 0, retry_in: 0 }
}

/// `answer` for offers from a shop list
fn said(id: i64, stored: Option<&Held>, ml: Option<f64>, currency: Option<&str>, table: Option<&Rates>, market: Option<Market>) -> Prices {
    answer(id, stored, AnswerOptions { ml, currency }, table, market, LIST)
}

fn ml_of(sizes: &[SizePrice]) -> Vec<f64> {
    sizes.iter().map(|size| size.ml).collect()
}

// ---------- a size label ----------

#[test]
fn a_size_label_allows_surrounding_spaces_and_no_space_before_the_unit_but_no_text_after_it() {
    assert_eq!(labels(&[" 50 ml ", "50ml", "50 ml bottle", "bottle 50 ml"]), [Some(50.0), Some(50.0), None, None]);
    assert_eq!([size_in_ml("2000 ml"), size_in_ml("2001 ml")], [Some(2000.0), None]);
}

#[test]
fn a_size_label_is_read_in_millilitres_an_ounce_size_as_the_round_size_it_stands_for() {
    assert_eq!(
        labels(&["100 ml", "3.4 oz", "3.3 oz", "3.38 oz", "1.7 oz", "1 oz", "2.5 oz", "6.8 oz", "10 oz", "8.4 oz"]),
        some(&[100.0, 100.0, 100.0, 100.0, 50.0, 30.0, 75.0, 200.0, 300.0, 250.0])
    );
    // Samples and travel sizes keep half millilitres
    assert_eq!(labels(&["0.05 oz", "0.06 oz", "0.27 oz", "0.33 oz", "1 ml", "7.5 ml", "12,5 ml"]), some(&[1.5, 2.0, 8.0, 10.0, 1.0, 7.5, 12.5]));
    // A size written in millilitres is taken as written
    assert_eq!(size_in_ml("97 ml"), Some(97.0));
}

#[test]
fn a_size_label_an_ounce_figure_cut_off_after_its_last_decimal_is_the_round_size_it_can_stand_for() {
    // 50 ml is 1.69 oz: printed "1.7" rounded, "1.6" cut off. The same for 40, 80, 25 and 125 ml
    assert_eq!(labels(&["1.6 oz", "1.3 oz", "2.7 oz", "0.8 oz", "4.2 oz", "2 oz", "4 oz"]), some(&[50.0, 40.0, 80.0, 25.0, 125.0, 60.0, 120.0]));
    // No round size inside what the figure can stand for: the round size within 4%, as before
    assert_eq!(labels(&["3.4 oz", "1.7 oz", "1.2 oz", "0.34 oz"]), some(&[100.0, 50.0, 35.0, 10.0]));
    // ...and where that is none either, the figure as it converts (12 ml is sold as 0.4 oz)
    assert_eq!(size_in_ml("0.4 oz"), Some(12.0));
    // A sample is not rounded up to a bottle size: 0.1 oz is 3 ml, though 5 ml lies within what "0.1" can stand for
    assert_eq!(size_in_ml("0.1 oz"), Some(3.0));
    // Large bottles come in fifties: 17 oz is 500 ml, not 505
    assert_eq!(labels(&["17 oz", "16.9 oz", "10 oz", "8.4 oz", "8 oz", "12 oz", "33.8 oz"]), some(&[500.0, 500.0, 300.0, 250.0, 240.0, 350.0, 1000.0]));
}

#[test]
fn a_size_label_a_millilitre_size_one_short_of_a_round_one_is_that_round_one_on_a_shops_offer() {
    // A shop that prints the millilitres worked back from ounces: 2.5 oz is "74 ml", 4.2 oz "124 ml"
    assert_eq!(labels(&["74 ml", "124 ml", "59 ml", "99 ml"]), some(&[75.0, 125.0, 60.0, 100.0]));
    // Not below 20 ml, not two short, not a half
    assert_eq!(labels(&["14 ml", "19 ml", "73 ml", "33 ml", "24.5 ml"]), some(&[14.0, 19.0, 73.0, 33.0, 25.0]));
}

#[test]
fn a_size_label_is_nothing_when_it_is_not_a_size() {
    assert_eq!(labels(&["", "1 piece", "Popular!", "0 ml", "5000 ml", "ml"]), none(6));
}

// ---------- the size a text names ----------

fn named(texts: &[&str]) -> Vec<Option<f64>> {
    texts.iter().map(|text| size_in_text(text)).collect()
}

#[test]
fn the_size_a_text_names_accepts_ounces_with_a_fluid_prefix() {
    assert_eq!(size_in_text("2.5 fl oz"), Some(75.0));
    assert_eq!(size_in_text("50 ml 3.4 fl oz"), Some(50.0));
}

#[test]
fn the_size_a_text_names_is_taken_as_printed_millilitres_on_a_bottle_or_typed_by_its_owner_are_not_rounded_to_a_shops_sizes() {
    assert_eq!(named(&["Sauvage 24 ml", "Le Beau 74 ml", "29 ml", "Layton 124ml"]), some(&[24.0, 74.0, 29.0, 124.0]));
    // ...so two sizes that differ by one stay two, and the text names no single size
    assert_eq!(size_in_text("24 ml + 25 ml"), None);
    // Ounces on a label are still the round size they stand for
    assert_eq!(size_in_text("EAU DE PARFUM 1.6 FL.OZ."), Some(50.0));
}

#[test]
fn the_size_a_text_names_is_read_beside_the_name_however_the_label_writes_it() {
    assert_eq!(
        named(&[
            "CREED AVENTUS eau de parfum 100ml vaporisateur",
            "Dior Sauvage EDT 60 ML",
            "Baccarat Rouge 540 Extrait de Parfum 70 mL e",
            "Sauvage,100ml",
            "EAU DE PARFUM.50ML",
            "Naxos 100 mls",
            "Eau de Cologne 10 cl",
            "travel spray 7,5 ml",
            "sample 1.5ml",
        ]),
        some(&[100.0, 60.0, 70.0, 100.0, 50.0, 100.0, 100.0, 7.5, 1.5])
    );
}

#[test]
fn the_size_a_text_names_takes_ounces_as_the_round_size_they_stand_for_in_every_spelling() {
    assert_eq!(
        named(&[
            "Aventus 3.3 FL.OZ.",
            "Layton 4.2 fl oz",
            "Sauvage 3.4 oz",
            "Oud Wood 1.7 US FL. OZ.",
            "Khamrah 3.4 U.S. FL OZ",
            "Grand Soir 2.4floz",
            "mini .25 FL OZ",
            "vial 0.068 fl. oz.",
            "N°5 3,4 OZ",
        ]),
        some(&[100.0, 125.0, 100.0, 50.0, 100.0, 70.0, 7.5, 2.0, 100.0])
    );
}

#[test]
fn the_size_a_text_names_takes_the_millilitres_when_a_label_prints_both() {
    assert_eq!(named(&["Aventus 100 ml 3.3 fl oz", "1.7 FL.OZ / 50 ML", "e 75ml 2.5 fl.oz", "90 ml 3.4 oz"]), some(&[100.0, 50.0, 75.0, 90.0]));
}

#[test]
fn the_size_a_text_names_does_not_take_a_number_of_the_name_or_a_word_that_only_starts_like_a_unit() {
    assert_eq!(named(&["Paco Rabanne 1 Million 100ml", "212 VIP Men 80 ml", "Santal 33 50ml", "BR540 70ml"]), some(&[100.0, 80.0, 50.0, 70.0]));
    assert_eq!(named(&["Chanel N°5", "CK One", "Clive Christian 1872 Clementine", "Coco 50 Mlle", "5 ozone", "4711 Original", "Angel 25 g"]), none(7));
}

#[test]
fn the_size_a_text_names_is_nothing_when_the_text_names_different_sizes_or_none_that_a_bottle_has() {
    assert_eq!(named(&["gift set 100 ml + 10 ml", "Sauvage 3.4 oz and 2 oz", "0 ml", "5000 ml", ""]), none(5));
    // The same size named twice is one size
    assert_eq!(size_in_text("100ML EAU DE PARFUM 100 ml"), Some(100.0));
}

#[test]
fn the_size_a_text_names_never_reads_the_tail_of_a_longer_number() {
    assert_eq!(named(&["1,000 ml", "1.000 ml", "1.014 fl oz", "12345 ml", "0.0345 oz"]), none(5));
}

// ---------- the offers on a page ----------

#[test]
fn the_offers_on_a_page_reads_http_shop_destinations_and_rejects_other_protocols() {
    let link = |target: &str| format!("https://affiliate.example/?murl={}", js::encode_uri_component(target));
    let read = parse_offers(
        &page(&[
            card_with("a.com", "20", Some("50 ml"), None, Some(&link("http://a.com/perfume"))),
            card_with("b.com", "30", Some("50 ml"), None, Some(&link("ftp://b.com/perfume"))),
        ]),
        US,
    );
    assert_eq!(read.iter().map(|offer| (offer.price, offer.link.as_deref())).collect::<Vec<_>>(), [(20.0, Some("http://a.com/perfume")), (30.0, None)]);
}

#[test]
fn the_offers_on_a_page_ignores_a_card_without_its_shop_image() {
    let html = page(&[card("a.com", "20.00", "50 ml")]);
    let image = html.find("<img src=\"https://img.parfumo.de").unwrap();
    let end = image + html[image..].find('>').unwrap() + 1;
    assert!(html[image..end].contains("class=\"prog_img\""));
    let html = format!("{}{}", &html[..image], &html[end..]);
    assert_eq!(parse_offers(&html, US), []);
}

#[test]
fn the_offers_on_a_page_are_read_with_shop_size_price_and_currency() {
    let html = page(&[
        card("jomashop.com", "71.24", "1 oz"),
        card("FragranceX.com (US)", "158.58", "3.4 oz"),
        card_with("sephora.com", "135.00", Some("100 ml"), None, Some("https://track.flexlinkspro.com/p.ashx?foc=102&fopid=1133996.161771.1.9")),
        card_with(
            "fragrancenet.com",
            "149.79",
            Some("3.4 oz"),
            None,
            Some(
                "https://click.linksynergy.com/link?id=ycDWYSTEIFE&offerid=507761.21643&type=15&murl=https%3A%2F%2Fwww.fragrancenet.com%2Fdior-sauvage-cologne%2Fmens%2F419214",
            ),
        ),
    ]);
    assert_eq!(
        parse_offers(&html, US),
        [
            offer("jomashop.com", 30.0, 71.24, "USD", Some("https://www.jomashop.com/christian-dior-mens-sauvage-edt-spray-fragrances-3348901520195.html")),
            offer(
                "fragrancex.com",
                100.0,
                158.58,
                "USD",
                Some("https://www.fragrancex.com/christian-dior-mens-sauvage-edt-spray-fragrances-3348901520195.html")
            ),
            offer("sephora.com", 100.0, 135.0, "USD", None),
            offer("fragrancenet.com", 100.0, 149.79, "USD", Some("https://www.fragrancenet.com/dior-sauvage-cologne/mens/419214")),
        ]
    );
}

#[test]
fn the_offers_on_a_page_take_an_offer_without_a_currency_sign_as_dollars_and_read_thousands() {
    let read = parse_offers(
        &page(&[card_with("macys.com", "142.00", Some("3.4 oz"), Some(""), None), card_with("macys.com", "1,300.00", Some("16.56 oz"), Some(""), None)]),
        US,
    );
    let [macys, big] = &read[..] else { panic!("two offers, not {read:?}") };
    assert_eq!((macys.price, macys.currency.as_str(), macys.ml), (142.0, "USD", 100.0));
    assert_eq!((big.price, big.ml), (1300.0, 490.0));
    let euro = &parse_offers(&page(&[card_with("flaconi.de", "89.95", Some("100 ml"), Some("€"), None)]), US)[0];
    assert_eq!((euro.price, euro.currency.as_str()), (89.95, "EUR"));
    let pound = &parse_offers(&page(&[card_with("a.co.uk", "89.95", Some("100 ml"), Some("£"), None)]), US)[0];
    assert_eq!((pound.price, pound.currency.as_str()), (89.95, "GBP"));
}

#[test]
fn the_offers_on_a_page_take_an_offer_without_a_currency_sign_as_what_the_market_asked_for_is_priced_in() {
    let unsigned = page(&[card_with("macys.com", "142.00", Some("3.4 oz"), Some(""), None)]);
    let us = &parse_offers(&unsigned, US)[0];
    assert_eq!((us.price, us.currency.as_str()), (142.0, "USD"));
    let eu = &parse_offers(&unsigned, EU)[0];
    assert_eq!((eu.price, eu.currency.as_str()), (142.0, "EUR"));
    // A sign is believed whatever the market
    assert_eq!(parse_offers(&page(&[card("jomashop.com", "71.24", "1 oz")]), EU)[0].currency, "USD");
}

#[test]
fn the_offers_on_a_page_leave_out_what_has_no_size_no_price_or_a_currency_that_is_not_known() {
    let html = page(&[
        card_with("microperfumes.com", "2.99", None, None, None),
        card("maxaroma.com (US)", "165.00", "1 piece"),
        card_with("shop.pl", "300.00", Some("100 ml"), Some("zł"), None),
        card("", "99.00", "100 ml"),
        card("jomashop.com", "0.00", "100 ml"),
    ]);
    assert_eq!(parse_offers(&html, US), []);
    assert_eq!(parse_offers("<html><div class=\"prices-header-actions\"></div>No offers found</html>", US), []);
}

#[test]
fn the_offers_on_a_page_are_only_the_shops_cards_not_other_links_of_the_page() {
    // A whole offer card outside the offers list (another block of the page built the same way)
    let html = page(&[card("jomashop.com", "71.24", "1 oz")])
        .replace("</body>", &format!("<div class=\"other-grid\">{}</div></body>", card("elsewhere.com", "5.00", "100 ml")));
    assert_eq!(parse_offers(&html, US).iter().map(|offer| offer.shop.as_str()).collect::<Vec<_>>(), ["jomashop.com"]);
}

// ---------- which offers are the perfume's own bottle ----------

fn at(shop: &str, page: Option<&str>) -> Offer {
    at_for(shop, page, 100.0, 100.0)
}

fn at_for(shop: &str, page: Option<&str>, ml: f64, price: f64) -> Offer {
    offer(shop, ml, price, "EUR", page.map(|page| format!("https://www.{shop}/{page}")).as_deref())
}

fn shops(offers: &[Offer]) -> Vec<String> {
    offers.iter().map(|offer| format!("{} {}", offer.shop, js::number_to_string(offer.price))).collect()
}

fn own(offers: &[Offer], house: &str, name: &str, version: Option<&str>) -> Vec<Offer> {
    own_offers(offers, &sold(house, name, version), false)
}

#[test]
fn which_offers_are_the_perfumes_own_bottle_keeps_unlabelled_offers_when_only_one_readable_shop_names_another_strength() {
    let offers = [at("a.com", Some("sauvage-eau-de-toilette")), at("b.com", Some("sauvage")), at("c.com", None)];
    assert_eq!(shops(&own(&offers, "Dior", "Sauvage", Some("Parfum"))), ["b.com 100", "c.com 100"]);
}

#[test]
fn which_offers_are_the_perfumes_own_bottle_leaves_out_another_edition_that_a_shop_filed_under_the_perfume() {
    // As listed under Mancera Cedrat Boise on 2 December 2026
    let offers = [
        at_for("essenza-nobile.de", Some("mancera-cedrat-boise-120ml"), 120.0, 139.0),
        at_for("essenza-nobile.de", Some("mancera-intense-cedrat-boise-intense-120ml"), 120.0, 174.0),
        at_for(
            "easycosmetic.de",
            Some("mancera/white-label-collection/mancera-white-label-collection-intense-cedrat-boise-extrait-de-parfum-spray-120ml.aspx"),
            120.0,
            97.99,
        ),
        at_for("shop.fxmiller.de", Some("Cedrat-Boise-Intense-Extrait-de-Parfum-Mancera/884740"), 120.0, 174.0),
        at_for("brasty.de", Some("mancera-cedrat-boise-eau-de-parfum-unisex-120-ml"), 120.0, 78.96),
        at_for("breuninger.com", None, 120.0, 174.0),
    ];
    assert_eq!(shops(&own(&offers, "Mancera", "Cedrat Boise", None)), ["essenza-nobile.de 139", "brasty.de 78.96", "breuninger.com 174"]);
    let males = [at("a.com", Some("jpg-le-male-elixir-125-ml")), at("b.com", Some("jean-paul-gaultier-le-male-125-ml"))];
    assert_eq!(shops(&own(&males, "Jean Paul Gaultier", "Le Mâle", None)), ["b.com 100"]);
}

#[test]
fn which_offers_are_the_perfumes_own_bottle_keeps_a_word_that_is_part_of_the_perfumes_own_name() {
    let offers = [at("a.com", Some("jpg-le-male-elixir-125-ml")), at("b.com", Some("jean-paul-gaultier-le-male-parfum-4-2-oz"))];
    assert_eq!(own(&offers, "Jean Paul Gaultier", "Le Mâle Elixir", None).len(), 2);
    assert_eq!(
        own(&[at("a.com", Some("armaf-club-de-nuit-intense-man-edt")), at("b.com", Some("armaf-cdnim-105ml"))], "Armaf", "Club de Nuit Intense Man", None)
            .len(),
        2
    );
    // ...also in the plural
    assert_eq!(own(&[at("a.com", Some("afnan-supremacy-gift-set")), at("b.com", Some("afnan-supremacy"))], "Afnan", "Supremacy Gift Sets", None).len(), 2);
    // Words are compared whole: "Angel" has no "gel", "Sunset" no "set"
    assert_eq!(
        shops(&own(&[at_for("a.com", Some("mugler-angel-gel-200ml"), 200.0, 30.0), at("b.com", Some("mugler-angel-eau-de-parfum"))], "Mugler", "Angel", None)),
        ["b.com 100"]
    );
    assert_eq!(
        shops(&own(&[at_for("a.com", Some("maison-sunset-set"), 100.0, 60.0), at("b.com", Some("maison-sunset-edp"))], "Maison", "Sunset", None)),
        ["b.com 100"]
    );
}

#[test]
fn which_offers_are_the_perfumes_own_bottle_leaves_out_an_intense_that_only_some_shops_pages_carry_wherever_it_stands() {
    // "Y Eau de Parfum Intense" beside "Y": another perfume
    let y = [
        at_for("douglas.de", Some("yves-saint-laurent-y-eau-de-parfum-100ml"), 100.0, 92.0),
        at_for("flaconi.de", Some("yves-saint-laurent-y-eau-de-parfum-intense-100-ml"), 100.0, 108.0),
    ];
    assert_eq!(shops(&own(&y, "Yves Saint Laurent", "Y Eau de Parfum", None)), ["douglas.de 92"]);
    // ...and the entry that is the Intense keeps them all
    assert_eq!(own(&y, "Yves Saint Laurent", "Y Eau de Parfum Intense", None).len(), 2);
    // Before the concentration as well: L'Aventure Intense is another perfume
    assert_eq!(
        shops(&own(
            &[at("brasty.de", Some("al-haramain-l-aventure-intense-eau-de-parfum-100-ml")), at("b.de", Some("al-haramain-l-aventure-eau-de-parfum"))],
            "Al Haramain",
            "L'Aventure",
            None
        )),
        ["b.de 100"]
    );
    // How an edition is marketed says nothing about the product
    assert_eq!(
        own(
            &[at("a.com", Some("amber-oud-rouge-edition-eau-de-parfum")), at("b.com", Some("al-haramain-amber-oud-rouge"))],
            "Al Haramain",
            "Amber Oud Rouge",
            None
        )
        .len(),
        2
    );
}

#[test]
fn which_offers_are_the_perfumes_own_bottle_leaves_out_the_perfume_without_an_edition_word_that_its_name_has_and_most_shops_pages_carry() {
    // Under Dior Homme Intense, 1 December 2026: three shops' pages are Dior Homme
    let pages = [
        "christian-dior-dior-homme-intense-edp-spray",
        "dior-homme-intense-eau-de-parfum-spray-3.4-oz",
        "products/dior/dior-homme-intense-cologne",
        "dior-homme-intense-100ml",
    ];
    let mut offers: Vec<Offer> = pages.iter().enumerate().map(|(i, page)| at_for(&format!("s{i}.com"), Some(page), 100.0, 165.0 + i as f64)).collect();
    offers.extend([
        at_for("macys.com", Some("dior-homme-eau-de-toilette-spray-3.4-oz"), 100.0, 142.0),
        at_for("maxaroma.com", Some("fragrance/men-fragrances/christian-dior-dior-homme/pid/40097/3"), 100.0, 135.0),
        at_for("douglas.de", Some("de/p/3001016002"), 100.0, 170.0),
        at_for("flaconi.de", None, 100.0, 171.0),
    ]);
    let kept = shops(&own(&offers, "Dior", "Dior Homme Intense", None));
    assert_eq!(kept, ["s0.com 165", "s1.com 166", "s2.com 167", "s3.com 168", "douglas.de 170", "flaconi.de 171"]);
    // A page address that carries the house alone, or only a word for a version, does not name the perfume:
    // it is not held to carry any word
    let lyko = at_for("lyko.com", Some("dior-eau-de-parfum-100ml"), 100.0, 173.0);
    let with_house_alone = [&offers[..4], &[at_for("sephora.de", Some("dior/p-463219"), 100.0, 172.0), lyko.clone()]].concat();
    assert_eq!(own(&with_house_alone, "Dior", "Dior Homme Intense", None).len(), 6);
    // ...also when the perfume's own version has such words: "eau de parfum" in a page address names no perfume
    assert_eq!(own(&[&offers[..4], &[lyko]].concat(), "Dior", "Dior Homme Intense", Some("Eau de Parfum")).len(), 5);
    // Dior Homme itself keeps its own and loses the Intense
    assert_eq!(shops(&own(&offers[3..], "Dior", "Dior Homme", None)), ["macys.com 142", "maxaroma.com 135", "douglas.de 170", "flaconi.de 171"]);
    // Only when most pages that name the perfume carry the word: one page in three is no rule
    let third = [at("a.com", Some("dior-homme-intense")), at("b.com", Some("dior-homme-100ml")), at("c.com", Some("dior-homme-edp"))];
    assert_eq!(own(&third, "Dior", "Dior Homme Intense", None).len(), 3);
}

#[test]
fn which_offers_are_the_perfumes_own_bottle_leaves_out_testers_refills_and_sets_in_the_shops_languages() {
    let bottle = at("a.com", Some("dior-sauvage-eau-de-toilette-100ml"));
    for page in [
        "christian-dior-mens-sauvage-edt-spray-3-4-oz-tester-fragrances",
        "dior-mens-sauvage-eau-de-toilette-refill-10-oz",
        "dior/sauvage/dior-sauvage-refill-eau-de-toilette-300ml.aspx",
        "creed-aventus-recharges-set-edp-10-ml",
        "delina-travel-set-reiseset-etui-fuer-damen",
        "y-cologne/Yves-Saint-Laurent/mens-Gift+Sets/gs/en_US/31302",
        "dior-sauvage-nachfüllung-300-ml",
        "dior-sauvage-deodorant-spray-150ml",
        "dior-sauvage-after-shave-lotion-100-ml",
        "sauvage-shower-gel-200ml",
        "dior-sauvage-hair-mist",
    ] {
        assert_eq!(shops(&own(&[bottle.clone(), at_for("b.com", Some(page), 100.0, 50.0)], "Dior", "Sauvage", None)), ["a.com 100"], "{page}");
    }
    // A bottle that can be refilled is the bottle
    for page in [
        "dior-sauvage-edt-vapo-refillable-30ml.aspx",
        "dior-sauvage-eau-de-toilette-nachfuellbar",
        "sauvage-eau-de-toilette-rechargeable",
        "tom-ford-oud-wood-eau-de-parfum-travel-spray",
    ] {
        assert_eq!(own(&[bottle.clone(), at("b.com", Some(page))], "Dior", "Sauvage", None).len(), 2, "{page}");
    }
}

#[test]
fn which_offers_are_the_perfumes_own_bottle_leaves_out_what_is_never_the_bottle_even_when_no_page_says_otherwise() {
    // The only offer with a page address is a tester; and when every one is
    let kept = own(&[at("jomashop.com", Some("dior-sauvage-edt-tester")), at("macys.com", None)], "Dior", "Sauvage", None);
    assert_eq!(kept.iter().map(|offer| offer.shop.as_str()).collect::<Vec<_>>(), ["macys.com"]);
    assert_eq!(own(&[at("a.com", Some("dior-sauvage-tester")), at("b.com", Some("sauvage-edt-tester-100ml"))], "Dior", "Sauvage", None), []);
    assert_eq!(own(&[at("a.com", Some("dior-sauvage-gift-set")), at("b.com", Some("sauvage-deodorant-stick"))], "Dior", "Sauvage", None), []);
    // ...unless the perfume itself is named so
    assert_eq!(own(&[at("a.com", Some("jo-malone-discovery-set"))], "Jo Malone", "Discovery Set", None).len(), 1);
}

#[test]
fn which_offers_are_the_perfumes_own_bottle_leaves_out_the_other_strength_than_the_perfumes_stated_version() {
    // Under Armaf Club de Nuit Intense Man (Parfum), 2 December 2026: four of the EU shops' pages are the eau de toilette
    let offers = [
        at_for("notino.de", Some("armaf/club-de-nuit-men-intense-eau-de-toilette-fuer-herren/p-654777/"), 105.0, 26.9),
        at_for("beautycos.de", Some("armaf-club-de-nuit-intense-man-edt-105-ml-1756991800"), 105.0, 36.25),
        at_for("parfumdreams.de", Some("Armaf/Club-de-Nuit/Intense-Man-Parfum"), 105.0, 44.95),
        at_for("flaconi.de", Some("armaf-club-de-nuit-intense-man-eau-de-parfum"), 105.0, 46.0),
        at_for("douglas.de", None, 105.0, 45.0),
    ];
    let parfum = |offers: &[Offer], version: Option<&str>| own(offers, "Armaf", "Club de Nuit Intense Man", version);
    assert_eq!(shops(&parfum(&offers, Some("Parfum"))), ["parfumdreams.de 44.95", "flaconi.de 46", "douglas.de 45"]);
    // The eau de toilette of that name keeps its own and loses the stronger ones that say so
    assert_eq!(shops(&parfum(&offers, Some("Eau de Toilette"))), ["notino.de 26.9", "beautycos.de 36.25", "parfumdreams.de 44.95", "douglas.de 45"]);
    // Every page that says how strong it is says the other strength: the whole list is the other product, the silent offers too
    let all_toilette: Vec<Offer> = offers.iter().filter(|offer| !["parfumdreams.de", "flaconi.de"].contains(&offer.shop.as_str())).cloned().collect();
    assert_eq!(parfum(&all_toilette, Some("Parfum")), []);
    assert_eq!(parfum(&all_toilette, Some("Eau de Toilette")).len(), 3);
    // ...which one such page alone does not show
    assert_eq!(shops(&parfum(&all_toilette[1..], Some("Parfum"))), ["douglas.de 45"]);
    // An offer whose page can be read and does not say the other strength stays: it may well be the parfum
    let with_parfum = [&all_toilette[..], &[at_for("parfumdreams.de", Some("Armaf/Club-de-Nuit/Intense-Man-Parfum"), 105.0, 44.95)]].concat();
    assert_eq!(shops(&parfum(&with_parfum, Some("Parfum"))), ["parfumdreams.de 44.95"]);
    // No version stated: nothing to contradict
    assert_eq!(parfum(&offers, None).len(), 5);
}

#[test]
fn which_offers_are_the_perfumes_own_bottle_does_not_tell_eau_de_parfum_parfum_and_extrait_apart_shops_write_them_for_one_another() {
    let offers = [
        at("macys.com", Some("jean-paul-gaultier-le-male-le-parfum-eau-de-parfum-spray-4.2-oz")),
        at("beautycos.de", Some("hermes-terre-d-hermes-pure-parfum-edp-75-ml")),
        at("x.de", Some("maison-crivelli-hibiscus-mahajad-extrait-de-parfum")),
    ];
    for version in ["Parfum", "Eau de Parfum", "Extrait de Parfum", "Eau de Parfum Intense"] {
        assert_eq!(own(&offers, "Whatever", "Anything", Some(version)).len(), 3, "{version}");
    }
    // A page that says both, or a bare "parfum" or "cologne" in a page address, says nothing
    let vague = [
        at("a.de", Some("herren-parfum/dior-sauvage")),
        at("fragrancex.com", Some("products/dior/sauvage-cologne")),
        at("b.de", Some("sauvage-eau-de-toilette-und-eau-de-parfum")),
    ];
    assert_eq!(own(&vague, "Dior", "Sauvage", Some("Eau de Toilette")).len(), 3);
    assert_eq!(own(&vague, "Dior", "Sauvage", Some("Eau de Parfum")).len(), 3);
    // In the perfume's own version a bare word is its concentration
    assert_eq!(own(&[at("a.de", Some("chanel-no-5-eau-de-toilette"))], "Chanel", "N°5", Some("Parfum")), []);
    assert_eq!(own(&[at("a.de", Some("acqua-di-parma-colonia-eau-de-parfum"))], "Acqua di Parma", "Colonia", Some("Cologne")), []);
}

#[test]
fn which_offers_are_the_perfumes_own_bottle_keeps_a_word_that_every_shops_page_carries_it_belongs_to_the_product() {
    // A perfume mist that the catalog names without "mist"
    assert_eq!(own(&[at("macys.com", Some("sol-de-janeiro-cheirosa-71-perfume-mist-8.11-oz."))], "Sol de Janeiro", "Cheirosa '71", None).len(), 1);
    let mists = [at("macys.com", Some("cheirosa-71-perfume-mist")), at("sephora.com", Some("sol-de-janeiro-cheirosa-71-mist")), at("ulta.com", None)];
    assert_eq!(own(&mists, "Sol de Janeiro", "Cheirosa '71", None).len(), 3);
}

#[test]
fn which_offers_are_the_perfumes_own_bottle_leaves_out_of_one_shops_prices_for_one_size_the_offers_whose_page_does_not_name_the_perfume_when_another_of_them_does()
 {
    // As stored for Alezz Hersh 2 on 2 December 2026: the cheaper page is another perfume
    let hersh = |offers: &[Offer]| own(offers, "Alezz", "Hersh 2", None);
    let listed = [
        at_for("jomashop.com", Some("hersh-lahab-unisex-harsh-lahab-edp-spray-3-4-oz-fragrances-6287046770188.html"), 100.0, 56.99),
        at_for("jomashop.com", Some("alezz-oud-unisex-hersh-2-edp-spray-3-4-oz-fragrances-6287046770102.html"), 100.0, 80.74),
    ];
    assert_eq!(shops(&hersh(&listed)), ["jomashop.com 80.74"]);
    assert_eq!(by_size(&hersh(&listed)), [SizePrice { ml: 100.0, price: 80.74, low: 80.74, high: 80.74, shops: 1 }]);
    // Where every page names it, the pages cannot tell: both stay, and the size is left to the other shops
    let both = [
        at_for("scentamor.de", Some("products/parfums-de-marly-delina"), 75.0, 270.0),
        at_for("scentamor.de", Some("products/parfums-de-marly-delina-exklusif"), 75.0, 295.0),
        at_for("flaconi.de", Some("parfums-de-marly-delina-75ml"), 75.0, 285.0),
    ];
    assert_eq!(shops(&own(&both, "Parfums de Marly", "Delina", None)), ["scentamor.de 270", "scentamor.de 295", "flaconi.de 285"]);
    assert_eq!(by_size(&own(&both, "Parfums de Marly", "Delina", None)), [SizePrice { ml: 75.0, price: 285.0, low: 285.0, high: 285.0, shops: 1 }]);
    // One price for both: nothing is left out for it
    let same = [at_for("jomashop.com", Some("hersh-lahab-edp-3-4-oz"), 100.0, 80.74), at_for("jomashop.com", Some("alezz-hersh-2-edp-3-4-oz"), 100.0, 80.74)];
    assert_eq!(hersh(&same).len(), 2);
    // An offer whose page cannot be read is not the perfume when another page of the shop names it
    assert_eq!(
        shops(&hersh(&[at_for("jomashop.com", None, 100.0, 56.99), at_for("jomashop.com", Some("alezz-hersh-2-edp"), 100.0, 80.74)])),
        ["jomashop.com 80.74"]
    );
    // When no page names it, all stay: the shop's prices for the size then do not count (per_shop)
    let unread = [at_for("jomashop.com", None, 100.0, 56.99), at_for("jomashop.com", None, 100.0, 80.74)];
    assert_eq!(hersh(&unread).len(), 2);
    assert_eq!(by_size(&hersh(&unread)), []);
    // A page names the perfume by its own name: neither the house nor the version need stand in the address
    let named = [at_for("jomashop.com", Some("hersh-lahab-3-4-oz"), 100.0, 56.99), at_for("jomashop.com", Some("hersh-2-cologne-3-4-oz"), 100.0, 80.74)];
    assert_eq!(shops(&own(&named, "Alezz", "Hersh 2", Some("Eau de Parfum"))), ["jomashop.com 80.74"]);
    // A word of the house in the perfume's name need not stand in the address either
    let code = [
        at_for("jomashop.com", Some("giorgio-armani-code-homme-edt-110"), 110.0, 60.0),
        at_for("jomashop.com", Some("code-profumo-eau-de-parfum-110"), 110.0, 80.0),
    ];
    assert_eq!(shops(&own(&code, "Giorgio Armani", "Armani Code Profumo", None)), ["jomashop.com 80"]);
    // ...but an edition word of the name must: a page for plain Le Mâle does not name Le Mâle Elixir
    let males = [
        at_for("fragrancenet.com", Some("jean-paul-gaultier-le-male-125ml"), 125.0, 90.0),
        at_for("fragrancenet.com", Some("jean-paul-gaultier-le-male-elixir-125ml"), 125.0, 120.0),
    ];
    assert_eq!(shops(&own(&males, "Jean Paul Gaultier", "Le Mâle Elixir", None)), ["fragrancenet.com 120"]);
}

#[test]
fn which_offers_are_the_perfumes_own_bottle_keeps_what_it_cannot_read() {
    let unread = [at("a.com", None), offer("b.com", 100.0, 90.0, "EUR", Some("not an address"))];
    assert_eq!(own(&unread, "Anything", "", None).len(), 2);
    // An address that cannot be decoded is read as it is written
    assert_eq!(own(&[at("c.com", Some("x-%E0%A4%A-eau-de-parfum"))], "Anything", "", None).len(), 1);
    assert_eq!(own(&[at("c.com", Some("x-%E0%A4%A-tester"))], "Anything", "", None), []);
    assert_eq!(own(&[], "Anything", "", None), []);
}

// ---------- the markets ----------

#[test]
fn the_markets_are_the_eus_shops_asking_in_euros_and_the_uss_asking_in_dollars() {
    let mut names = MARKETS.map(Market::as_str);
    names.sort_unstable();
    assert_eq!(names, ["eu", "us"]);
    assert_eq!(
        MARKETS.map(market_currency),
        MARKETS.map(|market| match market {
            Market::Eu => "EUR",
            Market::Us => "USD",
        })
    );
}

#[test]
fn the_markets_a_price_is_asked_first_of_the_shops_nearest_its_currency_the_uss_for_an_american_one_the_eus_for_any_other() {
    assert_eq!(["USD", "CAD", "MXN", "BRL"].map(market_for), [US; 4]);
    assert_eq!(["EUR", "RON", "GBP", "JPY", "CHF"].map(market_for), [EU; 5]);
    assert_eq!(market_order(None, Some("EUR"), &MARKETS, US), [EU, US]);
    assert_eq!(market_order(None, Some("USD"), &MARKETS, EU), [US, EU]);
}

#[test]
fn the_markets_with_neither_a_currency_nor_a_market_named_the_market_this_server_sees_by_itself_comes_first_as_before_there_were_two() {
    assert_eq!(market_order(None, None, &MARKETS, US), [US, EU]);
    assert_eq!(market_order(None, None, &MARKETS, EU), [EU, US]);
}

#[test]
fn the_markets_start_with_the_one_asked_for_whatever_the_currency() {
    assert_eq!(market_order(Some(US), Some("EUR"), &MARKETS, US), [US, EU]);
    assert_eq!(market_order(Some(EU), Some("USD"), &MARKETS, US), [EU, US]);
}

#[test]
fn the_markets_are_only_those_that_can_be_read() {
    assert_eq!(market_order(None, Some("EUR"), &[US], US), [US]);
    assert_eq!(market_order(Some(EU), None, &[US], US), [US]);
    assert_eq!(market_order(Some(US), Some("EUR"), &[EU], EU), [EU]);
    assert_eq!(market_order(Some(US), Some("EUR"), &[], US), []);
}

// ---------- what a size costs ----------

fn o(shop: &str, ml: f64, price: f64) -> Priced {
    priced(shop, ml, price)
}

#[test]
fn what_a_size_costs_keeps_a_larger_bottle_priced_exactly_as_low_as_the_smaller_one() {
    assert_eq!(ml_of(&by_size(&[o("a", 50.0, 100.0), o("b", 50.0, 100.0), o("a", 100.0, 100.0)])), [50.0, 100.0]);
}

#[test]
fn what_a_size_costs_breaks_an_equal_distance_usual_size_tie_with_the_smaller_bottle_regardless_of_input_order() {
    let mut sizes = by_size(&[o("a", 50.0, 50.0), o("a", 200.0, 100.0)]);
    assert_eq!(usual_size(&sizes, None), Some(50.0));
    sizes.reverse();
    assert_eq!(usual_size(&sizes, None), Some(50.0));
}

#[test]
fn what_a_size_costs_is_the_middle_of_unambiguous_shop_prices_with_each_shop_counting_once_per_size() {
    let sizes = by_size(&[o("a", 100.0, 150.0), o("b", 100.0, 130.0), o("c", 100.0, 160.0), o("c", 100.0, 140.0), o("a", 50.0, 90.0), o("b", 50.0, 100.0)]);
    assert_eq!(
        sizes,
        [SizePrice { ml: 50.0, price: 95.0, low: 90.0, high: 100.0, shops: 2 }, SizePrice { ml: 100.0, price: 140.0, low: 130.0, high: 150.0, shops: 2 }]
    );
    assert_eq!(by_size::<Priced>(&[]), []);
}

#[test]
fn what_a_size_costs_does_not_choose_a_product_by_taking_its_lowest_highest_or_nearest_price() {
    let offers = vec![
        offer("mixed", 75.0, 270.0, "EUR", None),
        offer("mixed", 75.0, 295.0, "EUR", None),
        offer("single", 75.0, 285.0, "EUR", None),
        offer("single", 75.0, 285.0, "EUR", None),
        offer("mixed", 30.0, 180.0, "EUR", None),
    ];
    let reversed: Vec<Offer> = offers.iter().rev().cloned().collect();
    let repeated = [&offers[..], &offers[..1]].concat();
    for input in [offers.clone(), reversed, repeated] {
        let result = said(1, Some(&held_of(Some(input), None, None)), Some(75.0), None, None, None);
        assert_eq!(result.offers, [o("mixed", 30.0, 180.0), o("single", 75.0, 285.0)]);
        assert_eq!(result.estimate, Some(Estimate { ml: 75.0, price: 285.0, basis: Basis::Shops, low: Some(285.0), high: Some(285.0), shops: Some(1) }));
    }
    assert_eq!(by_size(&[o("only", 100.0, 50.0), o("only", 100.0, 80.0)]), []);
}

#[test]
fn what_a_size_costs_leaves_out_a_size_whose_only_price_is_out_of_line_with_the_sizes_several_shops_list() {
    let listed = |more: &[Priced]| {
        let mut offers = vec![o("a", 50.0, 265.0), o("b", 50.0, 386.0), o("a", 100.0, 340.0), o("b", 100.0, 531.0)];
        offers.extend_from_slice(more);
        ml_of(&by_size(&offers))
    };
    // One shop's 75 ml for less than anyone asks for 50 ml: most likely another product
    assert_eq!(listed(&[o("c", 75.0, 241.0)]), [50.0, 100.0]);
    // ...or one shop's 75 ml for more than anyone asks for 100 ml
    assert_eq!(listed(&[o("c", 75.0, 600.0)]), [50.0, 100.0]);
    // In line: between them, or merely dearer than the cheapest larger bottle
    assert_eq!(listed(&[o("c", 75.0, 300.0)]), [50.0, 75.0, 100.0]);
    assert_eq!(listed(&[o("c", 30.0, 270.0)]), [30.0, 50.0, 100.0]);
    // Two shops agreeing on a price are not doubted, and one shop's size is not measured against another shop's
    assert_eq!(listed(&[o("c", 75.0, 241.0), o("d", 75.0, 245.0)]), [50.0, 75.0, 100.0]);
    assert_eq!(ml_of(&by_size(&[o("a", 50.0, 165.0), o("b", 100.0, 104.0), o("c", 175.0, 125.0)])), [50.0, 100.0, 175.0]);
}

#[test]
fn what_a_size_costs_leaves_out_a_size_that_fewer_shops_list_and_that_is_priced_the_wrong_side_of_one_more_shops_list() {
    let hundred = [o("a", 100.0, 94.0), o("b", 100.0, 94.0), o("c", 100.0, 89.0), o("d", 100.0, 97.0)];
    let with = |listed: &[Priced], more: &[Priced]| ml_of(&by_size(&[listed, more].concat()));
    // A 150 ml refill at two shops for less than anyone asks for the 100 ml bottle (Bois Impérial, 2 December 2026)
    assert_eq!(with(&hundred, &[o("a", 150.0, 79.8), o("b", 150.0, 82.99)]), [100.0]);
    // A "55 ml" travel set at three shops for more than anyone asks for the 70 ml bottle at four
    let seventy = [o("a", 70.0, 205.0), o("b", 70.0, 208.0), o("c", 70.0, 208.0), o("d", 70.0, 229.0)];
    assert_eq!(with(&seventy, &[o("a", 55.0, 235.0), o("b", 55.0, 235.0), o("c", 55.0, 240.0)]), [70.0]);
    // As many shops, or more: neither rules the other out
    assert_eq!(ml_of(&by_size(&[o("a", 100.0, 94.0), o("b", 100.0, 94.0), o("a", 150.0, 79.8), o("b", 150.0, 82.99)])), [100.0, 150.0]);
    assert_eq!(ml_of(&by_size(&[o("a", 100.0, 94.0), o("a", 150.0, 79.8), o("b", 150.0, 82.99)])), [150.0]);
    // In line: dearer than the smaller bottle's cheapest, however few shops
    assert_eq!(with(&hundred, &[o("a", 150.0, 90.0), o("b", 150.0, 120.0)]), [100.0, 150.0]);
}

#[test]
fn what_a_size_costs_does_not_price_a_sample_from_a_bottle_mislabeled_as_1_ml() {
    let listed = |ml: f64, prices: &[f64]| prices.iter().enumerate().map(|(i, price)| o(&format!("shop-{i}"), ml, *price)).collect::<Vec<_>>();
    let around = |first: f64, most: f64, count: usize, last: f64| [vec![first], vec![most; count], vec![last]].concat();
    let offers = [
        vec![o("tiny", 1.0, 165.0), o("travel", 8.0, 39.0)],
        listed(30.0, &[130.0, 165.0, 225.0]),
        listed(75.0, &around(200.0, 225.0, 11, 230.0)),
        listed(125.0, &around(260.99, 290.0, 14, 295.0)),
        listed(200.0, &around(386.99, 390.0, 6, 396.0)),
    ]
    .concat();
    let sizes = by_size(&offers);
    assert_eq!(ml_of(&sizes), [8.0, 30.0, 75.0, 125.0, 200.0]);
    close(estimate(&sizes, 2.0).unwrap().price, 12.03, 2);
}

#[test]
fn what_a_size_costs_keeps_real_samples_expensive_travel_sizes_and_sizes_without_a_comparison() {
    let cases = [
        vec![o("a", 1.0, 8.0), o("a", 50.0, 127.25), o("b", 50.0, 127.25), o("a", 100.0, 142.0), o("b", 100.0, 142.0)],
        vec![o("a", 2.0, 14.99), o("a", 8.0, 24.49), o("a", 100.0, 214.2), o("b", 100.0, 214.2)],
        vec![o("a", 11.0, 135.0), o("a", 35.0, 135.0), o("b", 35.0, 135.0), o("a", 70.0, 208.0), o("b", 70.0, 208.0)],
        vec![o("a", 1.0, 165.0)],
    ];
    for offers in cases {
        let mut listed: Vec<f64> = Vec::new();
        for offer in &offers {
            if !listed.contains(&offer.ml) {
                listed.push(offer.ml);
            }
        }
        assert_eq!(ml_of(&by_size(&offers)), listed);
    }
}

#[test]
fn what_a_size_costs_the_usual_bottle_counts_every_shop_that_lists_the_size_also_one_whose_prices_for_it_are_not_clear() {
    // US Dior Sauvage as stored on 2 December 2026: one shop lists 100 ml twice, at two prices
    let usd = |ml: f64, listed: &[(&str, f64)]| listed.iter().map(|(shop, price)| offer(shop, ml, *price, "USD", None)).collect::<Vec<_>>();
    let offers = [
        usd(
            30.0,
            &[
                ("ecosmetics.com", 103.39),
                ("fragrancenet.com", 97.29),
                ("fragrancex.com", 95.42),
                ("jomashop.com", 71.24),
                ("macys.com", 75.0),
                ("sephora.com", 71.0),
            ],
        ),
        usd(60.0, &[("fragrancenet.com", 132.99), ("fragrancex.com", 130.43), ("macys.com", 115.0), ("maxaroma.com", 102.0), ("sephora.com", 115.0)]),
        usd(
            100.0,
            &[
                ("fragrancenet.com", 149.79),
                ("fragrancenet.com", 161.69),
                ("fragrancex.com", 158.58),
                ("macys.com", 142.0),
                ("maxaroma.com", 132.0),
                ("sephora.com", 135.0),
            ],
        ),
        usd(200.0, &[("ecosmetics.com", 199.22), ("fragrancenet.com", 209.99), ("fragrancex.com", 205.96), ("macys.com", 199.0), ("sephora.com", 187.0)]),
    ]
    .concat();
    let stored = held_of(Some(offers), Some(1_796_163_952), Some(1_796_163_952));
    // Five shops list 100 ml, as many as list 60 and 200 ml: the usual bottle is 100 ml. Its price is the four clear ones'
    let found = said(12, Some(&stored), None, None, None, Some(US)).estimate.unwrap();
    assert_eq!((found.ml, found.price, found.shops), (100.0, 138.5, Some(4)));
    assert!(gives_price(Some(&stored), None));
}

#[test]
fn what_a_size_costs_the_usual_bottle_is_the_commonly_sold_size_nearest_100_ml_never_a_sample() {
    let usual = |sizes: &[(f64, u32)]| {
        usual_size(&sizes.iter().map(|(ml, shops)| SizePrice { ml: *ml, price: *ml, low: *ml, high: *ml, shops: *shops }).collect::<Vec<_>>(), None)
    };
    assert_eq!(usual(&[(2.0, 9), (50.0, 3), (100.0, 5), (200.0, 1)]), Some(100.0));
    // A size few shops list is not the usual one, however near 100 ml
    assert_eq!(usual(&[(50.0, 6), (100.0, 2)]), Some(50.0));
    assert_eq!(usual(&[(50.0, 4), (100.0, 2), (200.0, 3)]), Some(50.0));
    // Listed about as often (at least three quarters as many shops): the one nearer 100 ml
    assert_eq!(usual(&[(30.0, 6), (60.0, 5), (100.0, 5), (200.0, 5)]), Some(100.0));
    assert_eq!(usual(&[(30.0, 4), (125.0, 4), (200.0, 4)]), Some(125.0));
    assert_eq!(usual(&[(50.0, 2), (200.0, 2)]), Some(50.0));
    assert_eq!(usual(&[(50.0, 2), (200.0, 3)]), Some(200.0));
    // Equally near 100 ml: the one more shops list
    assert_eq!(usual(&[(50.0, 3), (200.0, 4)]), Some(200.0));
    assert_eq!(usual(&[(2.0, 3), (8.0, 1)]), None);
    assert_eq!(usual(&[]), None);
}

fn size(ml: f64, price: f64, shops: u32) -> SizePrice {
    SizePrice { ml, price, low: price * 0.9, high: price * 1.1, shops }
}

#[test]
fn an_estimate_is_the_shops_price_for_a_size_they_list() {
    assert_eq!(
        estimate(&[size(50.0, 90.0, 2), size(100.0, 140.0, 3)], 100.0),
        Some(Estimate { ml: 100.0, price: 140.0, basis: Basis::Shops, low: Some(126.0), high: Some(154.0), shops: Some(3) })
    );
}

#[test]
fn an_estimate_for_another_size_grows_with_size_to_the_power_0_55_between_bottles() {
    let one = [size(100.0, 100.0, 1)];
    let half = estimate(&one, 50.0).unwrap();
    assert_eq!((half.ml, half.basis, half.low, half.high, half.shops), (50.0, Basis::Scaled, None, None, None));
    close(half.price, 68.3, 1);
    close(estimate(&one, 200.0).unwrap().price, 146.41, 1);
    // Between two sizes that follow the rule it lands on the rule
    close(estimate(&[size(50.0, 100.0 * js::pow(0.5, 0.55), 1), size(200.0, 100.0 * js::pow(2.0, 0.55), 1)], 100.0).unwrap().price, 100.0, 5);
}

#[test]
fn an_estimate_leans_on_the_sizes_that_are_near_and_that_many_shops_list() {
    // 50 ml says a 100 ml bottle is 117; one shop's 200 ml says 683
    let price = estimate(&[size(50.0, 80.0, 5), size(200.0, 1000.0, 1)], 100.0).unwrap().price;
    assert!(price > 117.0);
    assert!(price < 170.0);
    // Listed equally often, the nearer size counts for more
    let near = estimate(&[size(90.0, 100.0, 1), size(500.0, 5000.0, 1)], 100.0).unwrap().price;
    assert!(near < 200.0);
}

#[test]
fn an_estimate_for_a_sample_or_travel_size_is_steeper_and_uses_every_size() {
    close(estimate(&[size(100.0, 100.0, 1)], 10.0).unwrap().price, 100.0 * js::pow(0.1, 0.8), 5);
    close(estimate(&[size(2.0, 15.0, 1)], 8.0).unwrap().price, 15.0 * js::pow(4.0, 0.8), 5);
}

#[test]
fn an_estimate_treats_15_ml_as_a_bottle_for_scaling_in_either_direction() {
    close(estimate(&[size(15.0, 30.0, 1)], 30.0).unwrap().price, 43.92, 2);
    close(estimate(&[size(30.0, 60.0, 1), size(2.0, 100.0, 1)], 15.0).unwrap().price, 40.98, 2);
}

#[test]
fn an_estimate_for_a_bottle_is_never_made_from_samples_alone() {
    assert_eq!(estimate(&[size(2.0, 15.0, 1), size(8.0, 24.0, 1)], 100.0), None);
    assert_eq!(estimate(&[], 100.0), None);
    // ...and samples do not pull a bottle's estimate when bottles are listed
    close(estimate(&[size(2.0, 15.0, 9), size(100.0, 100.0, 1)], 50.0).unwrap().price, 100.0 * js::pow(0.5, 0.55), 5);
}

// ---------- exchange rates ----------

fn file(day: &str, more: &str) -> String {
    let rest = if more.is_empty() {
        "JPY BGN CZK DKK HUF PLN SEK CHF ISK NOK TRY AUD BRL CAD CNY HKD IDR"
            .split(' ')
            .map(|c| format!("\t\t\t<Cube currency='{c}' rate='2.5'/>"))
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        more.to_owned()
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>
<gesmes:Envelope xmlns:gesmes=\"http://www.gesmes.org/xml/2002-08-01\" xmlns=\"http://www.ecb.int/vocabulary/2002-08-01/eurofxref\">
\t<gesmes:subject>Reference rates</gesmes:subject>
\t<Cube>
\t\t<Cube time='{day}'>
\t\t\t<Cube currency='USD' rate='1.1600'/>
\t\t\t<Cube currency='RON' rate='5.0900'/>
\t\t\t<Cube currency='GBP' rate='0.8750'/>
{rest}
\t\t</Cube>
\t</Cube>
</gesmes:Envelope>"
    )
}

/// The bank as a test has it: what was asked of it, and what it answers from now on.
struct Bank {
    db: Rc<Db>,
    asked: Rc<RefCell<Vec<String>>>,
    reply: Rc<RefCell<PageResponse>>,
}

impl Bank {
    /// A fresh store, no pause between requests, and a bank that answers with the file of 1 December 2026.
    fn open() -> Self {
        let db = set_up();
        transport::set_no_gap(true);
        let asked: Rc<RefCell<Vec<String>>> = Rc::default();
        let reply = Rc::new(RefCell::new(PageResponse { status: 200, body: file("2026-12-01", ""), redirect: String::new() }));
        let (noted, answer) = (asked.clone(), reply.clone());
        transport::stand_in(move |url, _| {
            noted.borrow_mut().push(url);
            let answer = answer.borrow().clone();
            async move { Ok(answer) }
        });
        Self { db, asked, reply }
    }

    fn answers(&self, status: u16, body: &str) {
        *self.reply.borrow_mut() = PageResponse { status, body: body.to_owned(), redirect: String::new() };
    }

    fn asked(&self) -> usize {
        self.asked.borrow().len()
    }
}

fn rates_day() -> Option<String> {
    rates().unwrap().map(|table| table.day)
}

#[test]
fn exchange_rates_are_read_from_the_banks_file() {
    let read = parse_rates(&file("2026-12-01", "")).unwrap();
    assert_eq!(read.day, "2026-12-01");
    assert_eq!(["EUR", "USD", "RON", "GBP"].map(|currency| read.per_euro[currency]), [1.0, 1.16, 5.09, 0.875]);
    assert_eq!(parse_rates(&file("2026-12-01", "").replace('\'', "\"")).unwrap().per_euro["USD"], 1.16);
}

#[test]
fn exchange_rates_accepts_xml_whitespace_and_exactly_twenty_currencies_including_the_euro() {
    let xml = file("2026-12-01", "").replacen("<Cube time", "<Cube  time", 1).replace("<Cube currency", "<Cube  currency");
    assert_eq!(parse_rates(&xml).unwrap().per_euro.len(), 21);
    let without = |codes: &[&str]| codes.iter().fold(xml.clone(), |xml, code| xml.replace(&format!("<Cube  currency='{code}' rate='2.5'/>"), ""));
    assert_eq!(parse_rates(&without(&["JPY"])).unwrap().per_euro.len(), 20);
    assert_eq!(parse_rates(&without(&["JPY", "BGN"])), None);
}

#[test]
fn exchange_rates_discards_zero_and_overflowing_rates() {
    let xml = file("2026-12-01", "").replace("rate='5.0900'", "rate='0'").replace("rate='0.8750'", &format!("rate='{}'", "9".repeat(310)));
    assert_eq!(parse_rates(&xml), None);
}

#[test]
fn exchange_rates_are_refused_from_anything_else() {
    assert_eq!(parse_rates("<html>Just a moment</html>"), None);
    // A file with a handful of currencies is not the bank's list
    assert_eq!(parse_rates(&file("2026-12-01", "\t\t\t<Cube currency='JPY' rate='180'/>")), None);
    assert_eq!(parse_rates(&file("2026-12-01", "").replace("currency='USD'", "currency='XXX'")), None);
    assert_eq!(parse_rates(&file("today", "")), None);
}

#[test]
fn exchange_rates_turn_an_amount_into_another_currency_through_the_euro() {
    let table = parse_rates(&file("2026-12-01", ""));
    let table = table.as_ref();
    close(convert(116.0, "USD", "EUR", table).unwrap(), 100.0, 6);
    close(convert(116.0, "USD", "RON", table).unwrap(), 509.0, 6);
    assert_eq!(convert(50.0, "USD", "USD", None), Some(50.0));
    assert_eq!(convert(50.0, "USD", "EUR", None), None);
    assert_eq!(convert(50.0, "USD", "XYZ", table), None);
}

#[test]
fn exchange_rates_retries_at_exactly_six_hours_after_a_success_and_one_hour_after_a_failed_reading() {
    rt::run_paused(async {
        let bank = Bank::open();
        clock::mock(clock::parse("2026-12-02T10:00:00Z").unwrap());
        refresh_rates().await.unwrap();
        clock::mock(clock::parse("2026-12-02T13:00:00Z").unwrap());
        refresh_rates().await.unwrap();
        assert_eq!(bank.asked(), 1);
        clock::mock(clock::parse("2026-12-02T16:00:00Z").unwrap());
        bank.answers(500, "");
        refresh_rates().await.unwrap();
        assert_eq!(bank.asked(), 2);
        clock::mock(clock::parse("2026-12-02T17:00:00Z").unwrap());
        bank.answers(200, &file("2026-12-02", ""));
        refresh_rates().await.unwrap();
        assert_eq!(bank.asked(), 3);
        assert_eq!(rates_day().as_deref(), Some("2026-12-02"));
    });
}

#[test]
fn exchange_rates_leaves_a_refused_source_alone_for_six_hours_and_then_reads_it_again() {
    rt::run_paused(async {
        let bank = Bank::open();
        clock::mock(clock::parse("2026-12-02T10:00:00Z").unwrap());
        bank.answers(403, "");
        refresh_rates().await.unwrap();
        assert_eq!(bank.asked(), 1);
        clock::mock(clock::parse("2026-12-02T12:00:00Z").unwrap());
        refresh_rates().await.unwrap();
        assert_eq!(bank.asked(), 1);
        clock::mock(clock::parse("2026-12-02T16:00:00Z").unwrap());
        bank.answers(200, &file("2026-12-02", ""));
        refresh_rates().await.unwrap();
        assert_eq!(bank.asked(), 2);
        assert_eq!(rates_day().as_deref(), Some("2026-12-02"));
    });
}

#[test]
fn exchange_rates_can_retry_immediately_after_a_source_pace_refusal() {
    rt::run_paused(async {
        let bank = Bank::open();
        bank.db.run("INSERT INTO upstream_state (key, value) VALUES (?, ?)", ("rates:paused_until", (clock::now_ms() + HOUR * 1000).to_string())).unwrap();
        refresh_rates().await.unwrap();
        assert_eq!(bank.asked(), 0);
        assert_eq!(rates().unwrap(), None);
        bank.db.exec("DELETE FROM upstream_state").unwrap();
        refresh_rates().await.unwrap();
        assert_eq!(bank.asked(), 1);
        assert_eq!(rates_day().as_deref(), Some("2026-12-01"));
    });
}

#[test]
fn exchange_rates_looks_thirty_seconds_after_startup_and_then_each_hour() {
    rt::run_paused(async {
        let bank = Bank::open();
        start_rates();
        rt::advance(29_999).await;
        assert_eq!(bank.asked(), 0);
        rt::advance(1).await;
        assert_eq!(bank.asked(), 1);
        bank.db.run("UPDATE exchange_rates SET fetched_at = ?", [now() - 7 * HOUR]).unwrap();
        rt::advance(HOUR.unsigned_abs() * 1000 - 30_001).await;
        assert_eq!(bank.asked(), 1);
        rt::advance(1).await;
        assert_eq!(bank.asked(), 2);
    });
}

#[test]
fn exchange_rates_are_stored_and_not_asked_for_again_while_they_are_fresh() {
    rt::run_paused(async {
        let bank = Bank::open();
        assert_eq!(rates().unwrap(), None);
        refresh_rates().await.unwrap();
        assert_eq!(*bank.asked.borrow(), ["https://www.ecb.europa.eu/stats/eurofxref/eurofxref-daily.xml"]);
        let table = rates().unwrap().unwrap();
        assert_eq!((table.day.as_str(), table.per_euro["USD"]), ("2026-12-01", 1.16));
        refresh_rates().await.unwrap();
        assert_eq!(bank.asked(), 1);
        // Six hours on they are looked for again
        bank.db.run("UPDATE exchange_rates SET fetched_at = ?", [now() - 7 * HOUR]).unwrap();
        bank.answers(200, &file("2026-12-02", ""));
        refresh_rates().await.unwrap();
        assert_eq!(bank.asked(), 2);
        assert_eq!(rates_day().as_deref(), Some("2026-12-02"));
    });
}

#[test]
fn exchange_rates_keep_the_last_ones_when_the_file_cannot_be_read_and_wait_an_hour_before_asking_again() {
    rt::run_paused(async {
        let bank = Bank::open();
        refresh_rates().await.unwrap();
        bank.db.run("UPDATE exchange_rates SET fetched_at = ?", [now() - 7 * HOUR]).unwrap();
        bank.answers(500, "error");
        refresh_rates().await.unwrap();
        refresh_rates().await.unwrap();
        assert_eq!(bank.asked(), 2);
        assert_eq!(rates_day().as_deref(), Some("2026-12-01"));
        bank.db.run("UPDATE exchange_rates SET tried_at = ?", [now() - 2 * HOUR]).unwrap();
        bank.answers(200, "<html></html>");
        refresh_rates().await.unwrap();
        assert_eq!(bank.asked(), 3);
        assert_eq!(rates_day().as_deref(), Some("2026-12-01"));
    });
}

// ---------- stored offers ----------

fn one_offer() -> Vec<Offer> {
    vec![offer("a", 100.0, 140.0, "USD", None)]
}

fn kept(id: i64, market: Market) -> Held {
    held(id, market, LIST).unwrap().unwrap()
}

fn set_time(db: &Db, table: &str, column: &str, id: i64, to: i64) {
    db.run(&format!("UPDATE {table} SET {column} = ? WHERE id = ?"), [to, id]).unwrap();
}

#[test]
fn stored_offers_become_stale_at_exactly_one_week() {
    rt::run_paused(async {
        set_up();
        clock::mock(clock::parse("2026-12-02T10:00:00Z").unwrap());
        store(1, &one_offer(), US, LIST).unwrap();
        clock::mock(clock::parse("2026-12-09T10:00:00Z").unwrap());
        let stored = kept(1, US);
        assert_eq!((stored.fresh, stored.due), (false, true));
    });
}

#[test]
fn stored_offers_are_fresh_for_a_week() {
    let db = set_up();
    assert_eq!(held(1, US, LIST).unwrap(), None);
    store(1, &one_offer(), US, LIST).unwrap();
    let stored = kept(1, US);
    assert_eq!((stored.offers, stored.due, stored.fresh, stored.failures, stored.retry_in), (Some(one_offer()), false, true, 0, 0));
    assert!((stored.at.unwrap() - now()).abs() < 5);
    set_time(&db, "market_offers", "fetched_at", 1, now() - 6 * DAY);
    assert!(!kept(1, US).due);
    set_time(&db, "market_offers", "fetched_at", 1, now() - 8 * DAY);
    assert!(kept(1, US).due);
}

#[test]
fn stored_offers_an_empty_list_is_kept_as_no_shop_offers_it() {
    set_up();
    store(2, &[], US, LIST).unwrap();
    let stored = kept(2, US);
    assert_eq!((stored.offers, stored.due, stored.fresh, stored.failures, stored.retry_in), (Some(vec![]), false, true, 0, 0));
}

#[test]
fn stored_offers_stay_when_a_later_reading_fails_which_is_tried_again_after_six_hours() {
    let db = set_up();
    store_unread(3, US, LIST).unwrap();
    let unread = kept(3, US);
    assert_eq!((unread.offers, unread.at, unread.due, unread.failures), (None, None, false, 1));
    set_time(&db, "market_offers", "tried_at", 3, now() - 7 * HOUR);
    assert!(kept(3, US).due);
    store(4, &one_offer(), US, LIST).unwrap();
    set_time(&db, "market_offers", "fetched_at", 4, now() - 8 * DAY);
    store_unread(4, US, LIST).unwrap();
    // The offers stay, a week old and with a failed reading behind them: not due again for six hours
    let stored = kept(4, US);
    assert_eq!((stored.offers, stored.due, stored.fresh, stored.failures), (Some(one_offer()), false, false, 1));
}

#[test]
fn stored_offers_are_kept_per_market_each_read_and_aged_by_itself() {
    let db = set_up();
    let euro = vec![offer("douglas.de", 100.0, 96.0, "EUR", None)];
    store(5, &one_offer(), US, LIST).unwrap();
    assert_eq!(held(5, EU, LIST).unwrap(), None);
    store(5, &euro, EU, LIST).unwrap();
    assert_eq!(kept(5, US).offers, Some(one_offer()));
    let stored = kept(5, EU);
    assert_eq!((stored.offers, stored.due, stored.fresh, stored.failures, stored.retry_in), (Some(euro), false, true, 0, 0));
    // With no market named, they are this server's own view: the US shops
    assert_eq!(kept(5, US).offers, Some(one_offer()));
    db.run("UPDATE market_offers SET fetched_at = ? WHERE id = 5 AND market = 'eu'", [now() - 8 * DAY]).unwrap();
    assert!(kept(5, EU).due);
    assert!(!kept(5, US).due);
    store_unread(6, EU, LIST).unwrap();
    assert_eq!(kept(6, EU).offers, None);
    assert_eq!(held(6, US, LIST).unwrap(), None);
}

#[test]
fn stored_offers_stay_as_the_last_ones_seen_when_the_shops_stop_listing_the_perfume() {
    let db = set_up();
    store(7, &one_offer(), EU, LIST).unwrap();
    let seen = now() - 30 * DAY;
    db.run("UPDATE market_offers SET seen_at = ?, fetched_at = ? WHERE id = 7", [seen, seen]).unwrap();
    let old = kept(7, EU);
    assert_eq!((old.seen_at, old.at, old.due), (Some(seen), Some(seen), true));
    // Read again, and no shop lists it: the offers and the day they were seen stay, the reading is noted
    store(7, &[], EU, LIST).unwrap();
    let stays = kept(7, EU);
    assert_eq!(
        (stays.offers.clone(), stays.seen_at, stays.due, stays.fresh, stays.failures, stays.retry_in),
        (Some(one_offer()), Some(seen), false, true, 0, 0)
    );
    assert!((stays.at.unwrap() - now()).abs() < 5);
    // ...and again a week later
    store(7, &[], EU, LIST).unwrap();
    let again = kept(7, EU);
    assert_eq!((again.offers, again.seen_at), (Some(one_offer()), Some(seen)));
    // Listed again: the new offers, seen now
    let back = vec![offer("b", 100.0, 150.0, "USD", None)];
    store(7, &back, EU, LIST).unwrap();
    assert_eq!(kept(7, EU).offers, Some(back));
    assert!((kept(7, EU).seen_at.unwrap() - now()).abs() < 5);
}

#[test]
fn stored_offers_an_empty_reading_where_nothing_was_listed_before_stays_no_shop_offers_it_also_after_a_failed_one() {
    set_up();
    let nothing = |id: i64| {
        let stored = kept(id, EU);
        (stored.offers, stored.seen_at)
    };
    store(8, &[], EU, LIST).unwrap();
    assert_eq!(nothing(8), (Some(vec![]), None));
    store(8, &[], EU, LIST).unwrap();
    assert_eq!(nothing(8), (Some(vec![]), None));
    store_unread(9, EU, LIST).unwrap();
    store(9, &[], EU, LIST).unwrap();
    assert_eq!(nothing(9), (Some(vec![]), None));
}

// ---------- whether a market has had its say ----------

fn euro_offer() -> Vec<Offer> {
    vec![offer("a", 100.0, 140.0, "EUR", None)]
}

fn has_said(id: i64) -> bool {
    settled(held(id, EU, LIST).unwrap().as_ref())
}

#[test]
fn whether_a_market_has_had_its_say_it_has_once_its_offers_are_stored_however_old() {
    let db = set_up();
    assert!(!has_said(1));
    store(1, &euro_offer(), EU, LIST).unwrap();
    assert!(has_said(1));
    set_time(&db, "market_offers", "fetched_at", 1, now() - 30 * DAY);
    let old = kept(1, EU);
    assert_eq!((old.due, old.fresh), (true, false));
    assert!(has_said(1));
}

#[test]
fn whether_a_market_has_had_its_say_it_lists_nothing_holds_for_a_week_and_not_beyond_a_reading_that_has_failed_since() {
    let db = set_up();
    store(2, &[], EU, LIST).unwrap();
    assert!(has_said(2));
    set_time(&db, "market_offers", "fetched_at", 2, now() - 8 * DAY);
    assert!(!has_said(2));
    // Tried again and failed: not due for six hours, and still not settled
    store_unread(2, EU, LIST).unwrap();
    let stored = kept(2, EU);
    assert_eq!((stored.offers, stored.due, stored.fresh, stored.failures), (Some(vec![]), false, false, 1));
    assert!(!has_said(2));
}

#[test]
fn whether_a_market_has_had_its_say_a_page_that_fails_is_waited_for_with_the_time_until_the_next_try_and_passed_over_after_three_failures_running() {
    let db = set_up();
    store_unread(3, EU, LIST).unwrap();
    let failed = kept(3, EU);
    assert_eq!((failed.offers, failed.failures, failed.due), (None, 1, false));
    assert!(failed.retry_in > 6 * HOUR - 5);
    assert!(failed.retry_in <= 6 * HOUR);
    assert!(!has_said(3));
    store_unread(3, EU, LIST).unwrap();
    assert!(!has_said(3));
    store_unread(3, EU, LIST).unwrap();
    assert_eq!(kept(3, EU).failures, 3);
    assert!(has_said(3));
    // Six hours on it can be tried again
    set_time(&db, "market_offers", "tried_at", 3, now() - 7 * HOUR);
    let later = kept(3, EU);
    assert_eq!((later.due, later.retry_in), (true, 0));
    // A reading that works starts the count again, with offers or with none
    store(3, &[], EU, LIST).unwrap();
    assert_eq!(kept(3, EU).failures, 0);
    store_unread(3, EU, LIST).unwrap();
    store(3, &euro_offer(), EU, LIST).unwrap();
    assert_eq!(kept(3, EU).failures, 0);
}

// ---------- offers found by a web search ----------

fn web() -> Vec<Offer> {
    vec![Offer { title: Some("X 100 ml".to_owned()), ..offer("shop.example", 100.0, 70.0, "EUR", Some("https://shop.example/x")) }]
}

fn found(id: i64, market: Market) -> Held {
    held(id, market, SEARCH).unwrap().unwrap()
}

#[test]
fn offers_found_by_a_web_search_are_kept_apart_from_a_shop_lists_for_the_same_perfume_and_market() {
    let db = set_up();
    store(1, &web(), EU, SEARCH).unwrap();
    assert_eq!(held(1, EU, LIST).unwrap(), None);
    let searched = found(1, EU);
    assert_eq!((searched.offers, searched.fresh, searched.due, searched.failures), (Some(web()), true, false, 0));
    store(1, &[], EU, LIST).unwrap();
    assert_eq!(kept(1, EU).offers, Some(vec![]));
    assert_eq!(found(1, EU).offers, Some(web()));
    assert_eq!(held(1, US, SEARCH).unwrap(), None);
    // No reading of a shop list: nothing goes into the price history
    assert_eq!(db.get("SELECT COUNT(*) FROM price_history", [], |row| row.get::<_, i64>(0)).unwrap(), Some(0));
}

#[test]
fn offers_found_by_a_web_search_are_searched_for_again_after_a_month_where_a_shop_list_is_read_again_after_a_week() {
    let db = set_up();
    store(2, &web(), EU, SEARCH).unwrap();
    store(2, &[offer("douglas.de", 100.0, 90.0, "EUR", None)], EU, LIST).unwrap();
    for table in ["market_offers", "web_offers"] {
        db.run(&format!("UPDATE {table} SET fetched_at = ?"), [now() - 8 * DAY]).unwrap();
    }
    assert_eq!((kept(2, EU).fresh, kept(2, EU).due), (false, true));
    assert_eq!((found(2, EU).fresh, found(2, EU).due), (true, false));
    db.run("UPDATE web_offers SET fetched_at = ?", [now() - 30 * DAY - 1]).unwrap();
    assert_eq!((found(2, EU).fresh, found(2, EU).due), (false, true));
}

#[test]
fn offers_found_by_a_web_search_are_the_last_ones_seen_after_one_search_that_finds_nothing_and_are_let_go_after_a_second_running_a_shop_lists_stay() {
    let db = set_up();
    store(4, &web(), EU, SEARCH).unwrap();
    let seen = now() - 40 * DAY;
    db.run("UPDATE web_offers SET seen_at = ?, fetched_at = ? WHERE id = 4", [seen, seen]).unwrap();
    store(4, &[], EU, SEARCH).unwrap();
    let last = found(4, EU);
    assert_eq!((last.offers, last.seen_at, last.fresh), (Some(web()), Some(seen), true));
    store(4, &[], EU, SEARCH).unwrap();
    assert_eq!((found(4, EU).offers, found(4, EU).fresh), (Some(vec![]), true));
    // Found again later: there again, seen now
    store(4, &web(), EU, SEARCH).unwrap();
    assert_eq!(found(4, EU).offers, Some(web()));
    assert!((found(4, EU).seen_at.unwrap() - now()).abs() < 5);
    // ...and one empty search after that keeps them again: the count is of empty searches running
    store(4, &[], EU, SEARCH).unwrap();
    assert_eq!(found(4, EU).offers, Some(web()));
}

#[test]
fn offers_found_by_a_web_search_a_search_that_failed_is_tried_again_a_day_on_then_two_four_and_never_later_than_a_month_on() {
    set_up();
    let mut waits = Vec::new();
    for _ in 1..=8 {
        store_unread(3, EU, SEARCH).unwrap();
        waits.push(js::round(found(3, EU).retry_in as f64 / DAY as f64));
    }
    assert_eq!(waits, [1.0, 2.0, 4.0, 8.0, 16.0, 30.0, 30.0, 30.0]);
    let failed = found(3, EU);
    assert_eq!((failed.offers, failed.failures, failed.due), (None, 8, false));
    // A shop list's failed reading keeps its six hours
    store_unread(3, EU, LIST).unwrap();
    store_unread(3, EU, LIST).unwrap();
    assert!(kept(3, EU).retry_in <= 6 * 60 * 60);
    // One that works starts over
    store(3, &web(), EU, SEARCH).unwrap();
    assert_eq!(found(3, EU).failures, 0);
}

// ---------- the price history ----------

fn euro(shop: &str, ml: f64, price: f64) -> Offer {
    offer(shop, ml, price, "EUR", None)
}

fn today() -> String {
    clock::day(clock::now_ms())
}

fn point(day: &str, ml: f64, price: f64, low: f64, high: f64, shops: u32, currency: &str) -> PricePoint {
    PricePoint { day: day.to_owned(), ml, price, low, high, shops, currency: currency.to_owned() }
}

#[test]
fn the_price_history_keeps_each_sizes_price_on_the_day_it_was_read_per_market() {
    set_up();
    store(1, &[euro("a.de", 100.0, 96.0), euro("b.de", 100.0, 102.99), euro("a.de", 60.0, 67.99)], EU, LIST).unwrap();
    store(1, &[offer("x.com", 100.0, 142.0, "USD", None)], US, LIST).unwrap();
    assert_eq!(history(1, EU).unwrap(), [point(&today(), 60.0, 67.99, 67.99, 67.99, 1, "EUR"), point(&today(), 100.0, 99.5, 96.0, 102.99, 2, "EUR")]);
    assert_eq!(history(1, US).unwrap(), [point(&today(), 100.0, 142.0, 142.0, 142.0, 1, "USD")]);
    assert_eq!(history(2, EU).unwrap(), []);
}

#[test]
fn the_price_history_has_one_price_a_day_a_second_reading_the_same_day_replaces_the_first_another_day_adds_to_it() {
    let db = set_up();
    store(1, &[euro("a.de", 100.0, 96.0)], EU, LIST).unwrap();
    db.exec("UPDATE price_history SET day = '2026-11-25' WHERE id = 1").unwrap();
    store(1, &[euro("a.de", 100.0, 99.0)], EU, LIST).unwrap();
    store(1, &[euro("a.de", 100.0, 101.0), euro("b.de", 100.0, 105.0)], EU, LIST).unwrap();
    let days: Vec<(String, f64, u32)> = history(1, EU).unwrap().into_iter().map(|point| (point.day, point.price, point.shops)).collect();
    assert_eq!(days, [("2026-11-25".to_owned(), 96.0, 1), (today(), 103.0, 2)]);
}

#[test]
fn the_price_history_is_of_the_markets_own_currency_only_and_a_reading_without_offers_adds_nothing() {
    set_up();
    store(1, &[euro("a.de", 100.0, 96.0), offer("odd.com", 100.0, 150.0, "USD", None)], EU, LIST).unwrap();
    assert_eq!(history(1, EU).unwrap(), [point(&today(), 100.0, 96.0, 96.0, 96.0, 1, "EUR")]);
    store(3, &[], EU, LIST).unwrap();
    assert_eq!(history(3, EU).unwrap(), []);
}

// ---------- offers stored before there were markets ----------

/// Offers as the releases before markets stored them: each of `offers` over the usual one
fn old(offers: &[Value]) -> String {
    let stored: Vec<Value> = offers
        .iter()
        .map(|offer| {
            let mut whole = json!({ "shop": "sephora.com", "ml": 100, "price": 135, "currency": "USD", "link": null });
            for (key, value) in offer.as_object().unwrap() {
                whole[key] = value.clone();
            }
            whole
        })
        .collect();
    js::json(&stored)
}

fn sauvage(_: i64) -> Result<Option<Sold>> {
    Ok(Some(sold("Dior", "Sauvage", Some("Eau de Toilette"))))
}

#[test]
fn offers_stored_before_there_were_markets_are_taken_over_as_the_market_this_server_read_by_itself_and_what_is_there_is_not_replaced() {
    let db = set_up();
    db.run(
        "INSERT INTO price_offers (id, offers, fetched_at, tried_at) VALUES (901, ?, 1000000, 0), (902, ?, 2000000, 0), (903, NULL, NULL, 3000), (904, ?, 4000000, 0)",
        [old(&[json!({})]), "[]".to_owned(), old(&[json!({})])],
    )
    .unwrap();
    store(904, &[offer("newer.com", 50.0, 80.0, "USD", None)], US, LIST).unwrap();
    assert_eq!(take_over(US, sauvage).unwrap(), 4);
    let first = kept(901, US);
    assert_eq!((first.offers, first.seen_at), (Some(vec![offer("sephora.com", 100.0, 135.0, "USD", None)]), Some(1_000_000)));
    assert_eq!((kept(902, US).offers, kept(902, US).seen_at), (Some(vec![]), None));
    assert_eq!((kept(903, US).offers, kept(903, US).at), (None, None));
    assert_eq!(kept(904, US).offers.unwrap()[0].shop, "newer.com");
    assert_eq!(held(901, EU, LIST).unwrap(), None);
    // The old table is left as it was
    assert_eq!(db.get("SELECT COUNT(*) FROM price_offers", [], |row| row.get::<_, i64>(0)).unwrap(), Some(4));
}

#[test]
fn offers_stored_before_there_were_markets_are_put_through_todays_rules_and_dated_so_that_each_is_read_again_behind_its_first_answer() {
    let db = set_up();
    let read = now() - HOUR;
    db.run(
        "INSERT INTO price_offers (id, offers, fetched_at) VALUES (921, ?, ?)",
        params![
            old(&[
                json!({ "shop": "macys.com", "link": "https://www.macys.com/dior-sauvage-eau-de-toilette-spray-3.4-oz" }),
                json!({ "shop": "jomashop.com", "price": 90, "link": "https://www.jomashop.com/dior-sauvage-edt-tester" }),
                json!({ "shop": "sephora.com", "ml": 74, "price": 110 }),
            ]),
            read
        ],
    )
    .unwrap();
    take_over(US, sauvage).unwrap();
    let taken = kept(921, US);
    // The tester is gone, and "74 ml" is the 75 ml bottle
    assert_eq!(
        taken.offers.as_ref().unwrap().iter().map(|offer| format!("{} {}", offer.shop, offer.ml)).collect::<Vec<_>>(),
        ["macys.com 100", "sephora.com 75"]
    );
    // Read by the rules of before: still the shops' prices of that day, listed, and due to be read again now
    assert_eq!((taken.seen_at, taken.due, taken.fresh), (Some(read), true, false));
    assert!(listed_now(&taken));
    assert!(settled(Some(&taken)));
    let answered = said(921, Some(&taken), None, None, None, Some(US));
    let estimated = answered.estimate.unwrap();
    assert_eq!(
        (answered.listed, answered.as_of, estimated.ml, estimated.price, estimated.shops),
        (Some(true), Some(clock::iso(read * 1000)), 100.0, 135.0, Some(1))
    );
    // A perfume the catalog no longer has: taken as it is
    db.exec("DELETE FROM market_offers; DELETE FROM price_offers; DELETE FROM migrations").unwrap();
    db.run("INSERT INTO price_offers (id, offers, fetched_at) VALUES (922, ?, ?)", params![old(&[json!({ "link": "https://x.com/a-tester" })]), read]).unwrap();
    take_over(US, |_| Ok(None)).unwrap();
    assert_eq!(kept(922, US).offers.unwrap().len(), 1);
}

#[test]
fn offers_stored_before_there_were_markets_are_taken_over_once_a_later_start_files_nothing_again_under_whichever_market() {
    let db = set_up();
    db.run("INSERT INTO price_offers (id, offers, fetched_at) VALUES (911, ?, 1000000)", [old(&[json!({})])]).unwrap();
    assert_eq!(take_over(US, sauvage).unwrap(), 1);
    db.run("INSERT INTO price_offers (id, offers, fetched_at) VALUES (912, ?, 2000000)", [old(&[json!({})])]).unwrap();
    // The server has moved, and the EU is now its own market: the dollar offers of before are not the EU's
    assert_eq!(take_over(EU, sauvage).unwrap(), 0);
    assert_eq!(take_over(US, sauvage).unwrap(), 0);
    assert_eq!(held(911, EU, LIST).unwrap(), None);
    assert_eq!(held(912, EU, LIST).unwrap(), None);
    assert_eq!(held(912, US, LIST).unwrap(), None);
}

// ---------- the answer ----------

fn listed(shop: &str, ml: f64, price: f64, currency: &str) -> Offer {
    offer(shop, ml, price, currency, Some(&format!("https://www.{shop}/x")))
}

fn five() -> Vec<Offer> {
    vec![
        listed("sephora.com", 100.0, 135.0, "USD"),
        listed("jomashop.com", 100.0, 120.5, "USD"),
        listed("macys.com", 100.0, 142.0, "USD"),
        listed("sephora.com", 50.0, 99.0, "USD"),
        listed("jomashop.com", 2.0, 9.99, "USD"),
    ]
}

/// Noon on 1 December 2026, in seconds
fn noon() -> i64 {
    seconds("2026-12-01T12:00:00Z")
}

fn five_stored() -> Held {
    held_of(Some(five()), Some(noon()), Some(noon()))
}

fn table() -> Rates {
    Rates {
        day: "2026-12-01".to_owned(),
        per_euro: [("EUR", 1.0), ("USD", 1.16), ("RON", 5.09)].into_iter().map(|(currency, rate)| (currency.to_owned(), rate)).collect(),
    }
}

#[test]
fn the_answer_labels_only_an_estimate_that_uses_unverified_offers() {
    let claim = |ml: f64, price: f64, currency: &str| Offer { verified: Some(false), ..listed("claim.com", ml, price, currency) };
    let mixed = Held { offers: Some([five(), vec![claim(200.0, 200.0, "USD")]].concat()), ..five_stored() };
    assert_eq!(said(7, Some(&mixed), Some(200.0), None, None, None).verified, Some(false));
    assert_eq!(said(7, Some(&mixed), Some(75.0), None, None, None).verified, Some(false));
    assert_eq!(said(7, Some(&mixed), Some(100.0), None, None, None).verified, None);
    assert!(!js::json(&said(7, Some(&mixed), Some(100.0), None, None, None)).contains("verified"));
    let unconvertible = Held { offers: Some([five(), vec![claim(100.0, 100.0, "EUR")]].concat()), ..five_stored() };
    assert_eq!(said(7, Some(&unconvertible), None, Some("USD"), None, None).verified, None);
}

#[test]
fn the_answer_is_in_the_shops_currency_for_the_usual_bottle_with_every_size_and_offer() {
    assert_eq!(
        js::json(&said(7, Some(&five_stored()), None, None, None, None)),
        concat!(
            r#"{"id":7,"currency":"USD","asOf":"2026-12-01T12:00:00.000Z","listed":true,"#,
            r#""estimate":{"ml":100,"price":135,"basis":"shops","low":120.5,"high":142,"shops":3},"#,
            r#""sizes":[{"ml":2,"price":9.99,"low":9.99,"high":9.99,"shops":1},{"ml":50,"price":99,"low":99,"high":99,"shops":1},{"ml":100,"price":135,"low":120.5,"high":142,"shops":3}],"#,
            r#""offers":[{"shop":"jomashop.com","ml":2,"price":9.99},{"shop":"sephora.com","ml":50,"price":99},{"shop":"jomashop.com","ml":100,"price":120.5},"#,
            r#"{"shop":"sephora.com","ml":100,"price":135},{"shop":"macys.com","ml":100,"price":142}]}"#
        )
    );
}

#[test]
fn the_answer_is_for_the_size_asked_for_scaled_when_no_shop_lists_it() {
    let stored = five_stored();
    assert_eq!(
        said(7, Some(&stored), Some(50.0), None, None, None).estimate,
        Some(Estimate { ml: 50.0, price: 99.0, basis: Basis::Shops, low: Some(99.0), high: Some(99.0), shops: Some(1) })
    );
    let scaled = said(7, Some(&stored), Some(75.0), None, None, None).estimate.unwrap();
    assert_eq!((scaled.ml, scaled.basis, scaled.low, scaled.high, scaled.shops), (75.0, Basis::Scaled, None, None, None));
    assert!(scaled.price > 99.0);
    assert!(scaled.price < 135.0);
    // Whole cents
    assert_eq!(scaled.price, js::round(scaled.price * 100.0) / 100.0);
}

#[test]
fn the_answer_is_converted_with_the_days_rate_and_says_which_day() {
    let (stored, table) = (five_stored(), table());
    let eur = said(7, Some(&stored), None, Some("EUR"), Some(&table), None);
    let estimated = eur.estimate.unwrap();
    assert_eq!((eur.currency.as_deref(), eur.converted, eur.rate_day.as_deref()), (Some("EUR"), Some(true), Some("2026-12-01")));
    assert_eq!((estimated.ml, estimated.price, estimated.low, estimated.high), (100.0, 116.38, Some(103.88), Some(122.41)));
    assert_eq!(eur.offers[0], priced("jomashop.com", 2.0, 8.61));
    assert_eq!(said(7, Some(&stored), None, Some("RON"), Some(&table), None).estimate.unwrap().price, 592.37);
    // No conversion, no rate day
    assert_eq!(said(7, Some(&stored), None, Some("USD"), Some(&table), None).rate_day, None);
}

#[test]
fn the_answer_says_so_when_nothing_is_known() {
    let table = table();
    assert_eq!(js::json(&said(7, None, None, None, None, None)), r#"{"id":7,"currency":null,"estimate":null,"sizes":[],"offers":[]}"#);
    assert_eq!(
        js::json(&said(7, Some(&held_of(Some(vec![]), Some(noon()), None)), Some(100.0), Some("EUR"), Some(&table), None)),
        r#"{"id":7,"currency":"EUR","estimate":null,"sizes":[],"offers":[]}"#
    );
    assert_eq!(said(7, Some(&held_of(None, None, None)), None, None, None, None).estimate, None);
    // Only a sample is listed: no bottle price is made up
    let sample = said(7, Some(&held_of(Some(vec![listed("jomashop.com", 2.0, 9.99, "USD")]), Some(noon()), Some(noon()))), None, None, None, None);
    assert_eq!((sample.estimate, ml_of(&sample.sizes)), (None, vec![2.0]));
}

#[test]
fn the_answer_says_whose_shops_the_prices_are_from() {
    let stored = five_stored();
    let from_us = said(7, Some(&stored), None, None, None, Some(US));
    assert_eq!((from_us.market, from_us.listed), (Some(US), Some(true)));
    assert_eq!(said(7, Some(&stored), None, None, None, None).market, None);
    // Nothing known: no market, and nothing said about listing
    let nothing = said(7, Some(&held_of(Some(vec![]), Some(noon()), None)), None, None, None, Some(EU));
    assert_eq!((nothing.market, nothing.listed), (None, None));
}

#[test]
fn the_answer_says_when_the_shops_no_longer_list_it_the_prices_are_the_last_ones_seen_on_that_day() {
    let later = noon() + 40 * DAY;
    let last_seen = held_of(Some(five()), Some(later), Some(noon()));
    let gone = said(7, Some(&last_seen), None, None, None, Some(EU));
    assert!(!listed_now(&last_seen));
    assert!(listed_now(&five_stored()));
    let estimated = gone.estimate.unwrap();
    assert_eq!((gone.listed, gone.as_of.as_deref(), estimated.ml, estimated.price), (Some(false), Some("2026-12-01T12:00:00.000Z"), 100.0, 135.0));
    // Listed at the last reading: the day of that reading
    let still = said(7, Some(&held_of(Some(five()), Some(later), Some(later))), None, None, None, None);
    assert_eq!((still.listed, still.as_of), (Some(true), Some(clock::iso(later * 1000))));
}

#[test]
fn the_answer_a_market_gives_a_price_when_the_size_or_else_the_usual_bottle_can_be_worked_out_from_its_offers() {
    let stored = five_stored();
    assert!(gives_price(Some(&stored), None));
    assert!(gives_price(Some(&stored), Some(75.0)));
    assert!(!gives_price(None, Some(100.0)));
    assert!(!gives_price(Some(&held_of(Some(vec![]), Some(noon()), None)), None));
    assert!(!gives_price(Some(&held_of(None, None, None)), None));
    // Only a sample: no bottle, though the sample itself has a price
    let sample = held_of(Some(vec![listed("jomashop.com", 2.0, 9.99, "USD")]), Some(noon()), Some(noon()));
    assert!(!gives_price(Some(&sample), None));
    assert!(!gives_price(Some(&sample), Some(100.0)));
    assert!(gives_price(Some(&sample), Some(2.0)));
}

#[test]
fn the_answer_needs_exchange_rates_only_when_an_amount_has_to_be_converted() {
    let (stored, table) = (five_stored(), table());
    assert!(!needs_rates(Some(&stored), None));
    assert!(!needs_rates(Some(&stored), Some("USD")));
    assert!(needs_rates(Some(&stored), Some("EUR")));
    assert!(!needs_rates(None, Some("EUR")));
    // Shops asking in two currencies: all amounts go into the one most of them use
    let mixed = held_of(Some([five(), vec![listed("flaconi.de", 100.0, 100.0, "EUR")]].concat()), Some(noon()), Some(noon()));
    assert!(needs_rates(Some(&mixed), None));
    let both = said(7, Some(&mixed), None, None, Some(&table), None);
    let estimated = both.estimate.unwrap();
    assert_eq!((both.currency.as_deref(), estimated.ml, estimated.shops, estimated.price), (Some("USD"), 100.0, Some(4), 127.75));
    // ...and an offer that cannot be converted is left out
    let without = said(7, Some(&mixed), None, None, None, None).estimate.unwrap();
    assert_eq!((without.shops, without.price), (Some(3), 135.0));
}

// ---------- the currency most shops quote ----------

#[test]
fn the_currency_most_shops_quote_is_the_most_frequent_currency_regardless_of_offer_order() {
    let offers = |currencies: [&str; 3]| currencies.map(|currency| offer(currency, 100.0, 10.0, currency, None));
    assert_eq!(main_currency(&offers(["USD", "EUR", "EUR"])), Some("EUR"));
    assert_eq!(main_currency(&offers(["EUR", "USD", "EUR"])), Some("EUR"));
}

// ---------- what the Jest tests leave open ----------

#[test]
fn a_size_in_a_text_is_found_with_where_it_stands_its_number_and_its_unit() {
    let text = "Aventus 100 ml e 3.3 FL.OZ. — travel .25 fl oz, 1,000 ml";
    let found: Vec<_> =
        SIZE_IN_TEXT.find_iter(text).map(|size| (size.start(), size.as_str(), size.number(), size.unit(), size.is_ounces(), size.ml(false))).collect();
    assert_eq!(
        found,
        [
            (8, "100 ml", "100", "ml", false, Some(100.0)),
            (17, "3.3 FL.OZ", "3.3", "FL.OZ", true, Some(100.0)),
            (39, ".25 fl oz", ".25", "fl oz", true, Some(7.5))
        ]
    );
    assert_eq!(found[2].0 + found[2].1.len(), SIZE_IN_TEXT.find_iter(text).last().unwrap().end());
    // Read as a shop prints it, a millilitre size one short of a round one is the round one
    let label = SIZE_IN_TEXT.find_iter("74 ml").next().unwrap();
    assert_eq!((label.ml(false), label.ml(true)), (Some(74.0), Some(75.0)));
    assert_eq!(sizes_in_text("74 ml / 2.5 oz / 74ml", true), Sizes { metric: vec![75.0], ounces: vec![75.0] });
    // A size that no bottle has is found, and is no size
    assert_eq!(SIZE_IN_TEXT.find_iter("5000 ml").next().unwrap().ml(false), None);
}

#[test]
fn an_offer_is_stored_with_its_keys_in_the_order_the_typescript_wrote_them_and_read_back_whatever_the_order() {
    let plain = offer("a.com", 100.0, 71.24, "USD", None);
    assert_eq!(js::json(&plain), r#"{"shop":"a.com","ml":100,"price":71.24,"currency":"USD","link":null}"#);
    let page = Offer { title: Some("X 100 ml".to_owned()), ..offer("a.com", 7.5, 20.0, "EUR", Some("https://a.com/x")) };
    assert_eq!(js::json(&page), r#"{"shop":"a.com","ml":7.5,"price":20,"currency":"EUR","link":"https://a.com/x","title":"X 100 ml"}"#);
    // What a search result quotes was built quote first
    let quoted = Offer { verified: Some(false), ..page.clone() };
    let written = r#"{"ml":7.5,"price":20,"currency":"EUR","shop":"a.com","link":"https://a.com/x","title":"X 100 ml","verified":false}"#;
    assert_eq!(js::json(&quoted), written);
    for offer in [plain, page, quoted] {
        assert_eq!(serde_json::from_str::<Offer>(&js::json(&offer)).unwrap(), offer);
    }
    // A row of an earlier release: no link, and a key this release does not know
    let read: Offer = serde_json::from_str(r#"{"price":135,"shop":"sephora.com","seen":"2026-11-01","currency":"USD","ml":100}"#).unwrap();
    assert_eq!(read, offer("sephora.com", 100.0, 135.0, "USD", None));
}

#[test]
fn prices_as_shops_print_them_are_stored_and_read_back_to_the_last_bit() {
    // Every amount with cents below a thousand, and what a perfume costs at most
    let db = set_up();
    let amounts: Vec<f64> = (1..100_000).map(|cents| f64::from(cents) / 100.0).chain([99_999.99, 12_345.67, 0.01]).collect();
    for chunk in amounts.chunks(500) {
        let offers: Vec<Offer> = chunk.iter().map(|price| offer("a.com", 100.0, *price, "USD", None)).collect();
        db.exec("DELETE FROM web_offers").unwrap();
        store(1, &offers, US, SEARCH).unwrap();
        let read = found(1, US).offers.unwrap();
        assert_eq!(read.iter().map(|offer| offer.price.to_bits()).collect::<Vec<_>>(), chunk.iter().map(|price| price.to_bits()).collect::<Vec<_>>());
    }
}

#[test]
fn a_price_quoted_in_a_search_result_is_believed_for_a_week() {
    rt::run_paused(async {
        set_up();
        clock::mock(clock::parse("2026-12-02T10:00:00Z").unwrap());
        let confirmed = web();
        let quoted = Offer { verified: Some(false), ..offer("claim.example", 100.0, 60.0, "EUR", Some("https://claim.example/x")) };
        store(1, &[confirmed.clone(), vec![quoted.clone()]].concat(), EU, SEARCH).unwrap();
        store(2, std::slice::from_ref(&quoted), EU, SEARCH).unwrap();
        clock::mock(clock::parse("2026-12-09T09:59:59Z").unwrap());
        assert_eq!(found(1, EU).offers.unwrap().len(), 2);
        assert!(found(2, EU).fresh);
        // A week on the quote is gone, and what is left is looked for again
        clock::mock(clock::parse("2026-12-09T10:00:00Z").unwrap());
        let left = found(1, EU);
        assert_eq!((left.offers, left.fresh, left.due), (Some(confirmed), false, true));
        let nothing = found(2, EU);
        assert_eq!((nothing.offers, nothing.fresh, nothing.due), (None, false, true));
        // A shop list keeps what it has: nothing there is a quote to be believed or not
        store(3, &[quoted], EU, LIST).unwrap();
        clock::mock(clock::parse("2026-12-20T10:00:00Z").unwrap());
        assert_eq!(kept(3, EU).offers.unwrap().len(), 1);
    });
}

#[test]
fn a_failed_search_waits_a_day_for_no_failure_counted_and_a_month_at_most_however_many() {
    assert_eq!([-3, 0, 1, 2, 5, 6, 7, 70, i64::MAX, i64::MIN].map(|failures| SEARCH.retry(failures) / DAY), [1, 1, 1, 2, 16, 30, 30, 30, 30, 1]);
    assert_eq!([0, 1, 99].map(|failures| LIST.retry(failures)), [6 * HOUR; 3]);
}

#[test]
fn the_rate_source_asks_only_where_the_banks_file_is() {
    assert_eq!(origin_of(RATES_URL).unwrap(), RATES_ORIGIN);
}

#[test]
fn rates_are_asked_for_when_the_look_is_started_and_stored_whether_or_not_anyone_waits() {
    rt::run_paused(async {
        let bank = Bank::open();
        // Two looks before either has an answer: both find nothing stored, both ask
        let (first, second) = (refresh_rates(), refresh_rates());
        drop(first);
        drop(second);
        rt::settle().await;
        assert_eq!(bank.asked(), 2);
        assert_eq!(rates_day().as_deref(), Some("2026-12-01"));
        // Fresh now: a look asks nothing and has its answer at once
        assert_eq!(refresh_rates().peek(), Some(Ok(())));
        assert_eq!(bank.asked(), 2);
    });
}

#[test]
fn a_look_on_the_timer_that_the_database_fails_is_reported_and_the_next_one_is_made() {
    rt::run_paused(async {
        let bank = Bank::open();
        logger::capture();
        bank.db.exec("ALTER TABLE exchange_rates RENAME TO elsewhere").unwrap();
        start_rates();
        rt::advance(30_000).await;
        let errors = logger::captured_at(Level::Error);
        assert_eq!(errors.len(), 1);
        assert!(errors[0].starts_with("Exchange rates could not be looked for: "), "{errors:?}");
        assert_eq!(bank.asked(), 0);
        bank.db.exec("ALTER TABLE elsewhere RENAME TO exchange_rates").unwrap();
        rt::advance(HOUR.unsigned_abs() * 1000).await;
        assert_eq!(bank.asked(), 1);
        assert_eq!(rates_day().as_deref(), Some("2026-12-01"));
    });
}

#[test]
fn offers_and_their_prices_in_the_history_are_kept_together_or_not_at_all() {
    let db = set_up();
    store(1, &[euro("a.de", 100.0, 96.0)], EU, LIST).unwrap();
    db.exec("ALTER TABLE price_history RENAME TO elsewhere").unwrap();
    assert!(store(1, &[euro("a.de", 100.0, 99.0)], EU, LIST).is_err());
    assert_eq!(kept(1, EU).offers, Some(vec![euro("a.de", 100.0, 96.0)]));
    // A search's offers have no history to fail on
    store(1, &[euro("a.de", 100.0, 99.0)], EU, SEARCH).unwrap();
    db.exec("ALTER TABLE elsewhere RENAME TO price_history").unwrap();
    store(1, &[euro("a.de", 100.0, 99.0)], EU, LIST).unwrap();
    assert_eq!(history(1, EU).unwrap().iter().map(|point| point.price).collect::<Vec<_>>(), [99.0]);
}

#[test]
fn the_address_of_a_perfumes_offers_page_asks_for_every_offer() {
    assert_eq!(
        offers_url("https://www.parfumo.com/Perfumes/Dior/Sauvage"),
        "https://www.parfumo.com/Perfumes/Dior/Sauvage/prices?provider=&order=prog_name&reset=1"
    );
    assert!(page(&[]).contains(OFFERS_MARK));
}

#[test]
fn a_shops_address_is_written_as_node_writes_it_a_caret_in_its_path_stays_a_caret() {
    let inside = |target: &str| shop_link(Some(&format!("https://aff.example/?url={}", js::encode_uri_component(target))));
    assert_eq!(inside("https://shop.example/a^b/%5Ec^?q=^#f^").as_deref(), Some("https://shop.example/a^b/%5Ec^?q=^#f^"));
    // Before the host a caret is written "%5E", and one written so in the path stays written so
    assert_eq!(inside("https://u^:p@shop.example/x/../^%5E%5e^~").as_deref(), Some("https://u%5E:p@shop.example/^%5E%5e^~"));
    assert_eq!(inside("https://shop.example/%^/.^/..^/^..").as_deref(), Some("https://shop.example/%^/.^/..^/^.."));
    assert_eq!(inside(" https://shop.example/^\t^\n").as_deref(), Some("https://shop.example/^^"));
    assert_eq!(inside("https://sh^op.example/"), None);
}

#[test]
fn a_sign_or_a_currency_that_names_something_every_javascript_object_has_is_unknown_like_any_other() {
    // The TypeScript looked both up in a plain object, where "constructor" finds a function:
    // such an offer was kept without a currency, and such an amount converted to NaN
    for sign in ["constructor", "toString", "__proto__", "zł"] {
        assert_eq!(parse_offers(&page(&[card_with("a.com", "20.00", Some("50 ml"), Some(sign), None)]), US), [], "{sign}");
    }
    let table = table();
    for code in ["constructor", "toString", "__proto__", "XYZ"] {
        assert_eq!((convert(10.0, code, "EUR", Some(&table)), convert(10.0, "EUR", code, Some(&table))), (None, None), "{code}");
    }
}

#[test]
fn a_page_already_read_gives_the_same_offers_as_its_text() {
    let html = page(&[card("jomashop.com", "71.24", "1 oz"), card("FragranceX.com (US)", "158.58", "3.4 oz")]);
    assert_eq!(offers_in(&Document::parse(&html), EU), parse_offers(&html, EU));
    assert_eq!(parse_offers(&html, EU).len(), 2);
}

// ---------- the answers of the TypeScript (tools/golden/prices.cjs) ----------

#[test]
fn every_size_label_is_read_as_the_typescript_reads_it() {
    check(include_str!("../../tests/golden/prices/size_in_ml.json"), 6000, |label: &String| size_in_ml(label));
}

#[test]
fn the_sizes_in_every_text_are_found_where_the_typescript_finds_them() {
    #[derive(Serialize)]
    struct Found<'a> {
        metric: Vec<f64>,
        ounces: Vec<f64>,
        one: Option<f64>,
        found: Vec<(usize, &'a str, &'a str, &'a str)>,
    }
    check(include_str!("../../tests/golden/prices/sizes_in_text.json"), 4000, |(text, shop_label): &(String, bool)| {
        let Sizes { metric, ounces } = sizes_in_text(text, *shop_label);
        let found = SIZE_IN_TEXT.find_iter(text).map(|size| (size.start(), size.as_str(), size.number(), size.unit())).collect();
        js::json(&Found { metric, ounces, one: size_in_text(text), found })
    });
}

#[test]
fn the_offers_of_every_page_are_read_as_the_typescript_reads_them() {
    check(include_str!("../../tests/golden/prices/offers_pages.json"), 400, |(html, market): &(String, Market)| js::json(&parse_offers(html, *market)));
}

#[test]
fn the_shops_own_page_is_read_out_of_every_link_as_the_typescript_reads_it() {
    let escaped = |text: &str| text.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;");
    check(include_str!("../../tests/golden/prices/shop_links.json"), 1500, |href: &Option<String>| {
        let href = href.as_ref().map_or(String::new(), |href| format!(" href=\"{}\"", escaped(href)));
        let html = format!(
            "<div class=\"prices-grid\"><a{href} class=\"card\"><img class=\"prog_img\" alt=\"a.com\"><div class=\"price\"><span class=\"price-int\">20</span><span class=\"label_a\">50 ml</span></div></a></div>"
        );
        let read = parse_offers(&html, US);
        assert_eq!(read.len(), 1, "{html}");
        read[0].link.clone()
    });
}

#[derive(Debug, Deserialize)]
struct SoldAs {
    house: String,
    name: String,
    #[serde(default)]
    version: Option<String>,
}

impl SoldAs {
    fn sold(&self) -> Sold {
        Sold { house: self.house.clone(), name: self.name.clone(), version: self.version.clone() }
    }
}

#[test]
fn the_perfumes_own_offers_are_told_from_the_others_as_the_typescript_tells_them() {
    #[derive(Deserialize)]
    struct Filed {
        offers: Vec<Offer>,
        sold: SoldAs,
        alone: bool,
    }
    check(include_str!("../../tests/golden/prices/own_offers.json"), 2400, |filed: &String| {
        let filed: Filed = serde_json::from_str(filed).unwrap();
        let own = own_offers(&filed.offers, &filed.sold.sold(), filed.alone);
        // Offers that say the same are kept or left out together, so what is kept says which
        let kept: Vec<String> = filed.offers.iter().enumerate().filter(|(_, offer)| own.contains(offer)).map(|(i, _)| i.to_string()).collect();
        assert_eq!(kept.len(), own.len());
        kept.join(" ")
    });
}

#[test]
fn what_each_size_costs_is_worked_out_to_the_last_bit_as_the_typescript_works_it_out() {
    #[derive(Serialize)]
    struct Costs {
        sizes: Vec<(f64, String, String, String, u32)>,
        usual: Option<f64>,
        estimates: Vec<Option<(&'static str, String)>>,
    }
    check(include_str!("../../tests/golden/prices/by_size.json"), 2000, |offers: &String| {
        let offers: Vec<(String, f64, f64)> = serde_json::from_str(offers).unwrap();
        let offers: Vec<Priced> = offers.into_iter().map(|(shop, ml, price)| Priced { shop, ml, price }).collect();
        let sizes = by_size(&offers);
        js::json(&Costs {
            sizes: sizes.iter().map(|size| (size.ml, bits(size.price), bits(size.low), bits(size.high), size.shops)).collect(),
            usual: usual_size(&sizes, None),
            estimates: [2.0, 8.0, 14.5, 15.0, 30.0, 50.0, 75.0, 100.0, 200.0]
                .map(|ml| estimate(&sizes, ml).map(|found| (if found.basis == Basis::Shops { "shops" } else { "scaled" }, bits(found.price))))
                .to_vec(),
        })
    });
}

#[test]
fn every_estimate_is_the_typescripts_to_the_last_bit() {
    #[derive(Deserialize)]
    struct Asked {
        sizes: Vec<(f64, f64, f64, f64, u32)>,
        ml: f64,
    }
    #[derive(Serialize)]
    struct Found {
        basis: Basis,
        price: String,
        low: Option<f64>,
        high: Option<f64>,
        shops: Option<u32>,
    }
    check(include_str!("../../tests/golden/prices/estimate.json"), 4000, |asked: &String| {
        let asked: Asked = serde_json::from_str(asked).unwrap();
        let sizes: Vec<SizePrice> = asked.sizes.iter().map(|&(ml, price, low, high, shops)| SizePrice { ml, price, low, high, shops }).collect();
        estimate(&sizes, asked.ml)
            .map(|found| js::json(&Found { basis: found.basis, price: bits(found.price), low: found.low, high: found.high, shops: found.shops }))
    });
}

#[test]
fn the_usual_bottle_is_the_typescripts_for_every_list_of_sizes() {
    #[derive(Deserialize)]
    struct Listed {
        sizes: Vec<(f64, u32)>,
        listing: Option<Vec<(f64, u32)>>,
    }
    check(include_str!("../../tests/golden/prices/usual_size.json"), 2500, |listed: &String| {
        let listed: Listed = serde_json::from_str(listed).unwrap();
        let sizes: Vec<SizePrice> = listed.sizes.iter().map(|&(ml, shops)| SizePrice { ml, price: ml, low: ml, high: ml, shops }).collect();
        // As a `Map` is made from pairs: a size counted twice has the count given last
        let listing = listed.listing.map(|pairs| {
            let mut counted: Vec<(f64, u32)> = Vec::new();
            for (ml, shops) in pairs {
                match counted.iter_mut().find(|(known, _)| *known == ml) {
                    Some(known) => known.1 = shops,
                    None => counted.push((ml, shops)),
                }
            }
            counted
        });
        usual_size(&sizes, listing.as_deref())
    });
}

fn tables() -> Vec<Rates> {
    serde_json::from_str(include_str!("../../tests/golden/prices/tables.json")).unwrap()
}

#[test]
fn every_file_of_exchange_rates_is_read_as_the_typescript_reads_it() {
    check(include_str!("../../tests/golden/prices/parse_rates.json"), 300, |xml: &String| parse_rates(xml).map(|read| js::json(&read)));
}

#[test]
fn every_amount_is_converted_to_the_last_bit_as_the_typescript_converts_it() {
    let tables = tables();
    check(include_str!("../../tests/golden/prices/convert.json"), 3000, |(amount, from, to, table): &(f64, String, String, Option<usize>)| {
        convert(*amount, from, to, table.map(|table| &tables[table])).map(bits)
    });
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HeldAs {
    offers: Option<Vec<Offer>>,
    at: Option<i64>,
    seen_at: Option<i64>,
    fresh: bool,
    due: bool,
    failures: i64,
    retry_in: i64,
}

impl HeldAs {
    fn held(self) -> Held {
        Held { offers: self.offers, at: self.at, seen_at: self.seen_at, fresh: self.fresh, due: self.due, failures: self.failures, retry_in: self.retry_in }
    }
}

#[test]
fn every_answer_is_the_typescripts_letter_for_letter() {
    #[derive(Deserialize)]
    struct Asked {
        id: i64,
        ml: Option<f64>,
        currency: Option<String>,
        market: Option<Market>,
        via: Option<Via>,
        stored: Option<HeldAs>,
        table: Option<usize>,
    }
    #[derive(Debug, Deserialize, PartialEq)]
    struct Answered {
        answer: String,
        main: Option<String>,
        needs: bool,
        gives: bool,
        settled: bool,
        listed: Option<bool>,
    }
    let tables = tables();
    check(include_str!("../../tests/golden/prices/answers.json"), 1200, |asked: &String| {
        let asked: Asked = serde_json::from_str(asked).unwrap();
        let stored = asked.stored.map(HeldAs::held);
        let stored = stored.as_ref();
        let options = AnswerOptions { ml: asked.ml, currency: asked.currency.as_deref() };
        Answered {
            answer: js::json(&answer(asked.id, stored, options, asked.table.map(|table| &tables[table]), asked.market, asked.via.unwrap_or(LIST))),
            main: main_currency(offers_of(stored)).map(str::to_owned),
            needs: needs_rates(stored, asked.currency.as_deref()),
            gives: gives_price(stored, asked.ml),
            settled: settled(stored),
            listed: stored.map(listed_now),
        }
    });
}

// ---------- the same steps on the clock and the store as the TypeScript took ----------

/// The rows of a table of offers, each as the TypeScript's replay wrote it: one line of JSON
fn offers_rows(db: &Db, table: &str) -> Vec<String> {
    db.all(
        &format!(
            "SELECT id, market, offers, seen_at, fetched_at, tried_at, failures,
               typeof(offers) || ' ' || typeof(seen_at) || ' ' || typeof(fetched_at) || ' ' || typeof(tried_at) || ' ' || typeof(failures) FROM {table} ORDER BY id, market"
        ),
        [],
        |row| {
            Ok(js::json(&(
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<i64>>(3)?,
                row.get::<_, Option<i64>>(4)?,
                row.get::<_, i64>(5)?,
                row.get::<_, i64>(6)?,
                row.get::<_, String>(7)?,
            )))
        },
    )
    .unwrap()
}

fn history_rows(db: &Db) -> Vec<String> {
    db.all(
        "SELECT id, market, day, ml, price, low, high, shops, currency,
           typeof(ml) || ' ' || typeof(price) || ' ' || typeof(low) || ' ' || typeof(high) || ' ' || typeof(shops) FROM price_history ORDER BY id, market, day, ml",
        [],
        |row| {
            Ok(js::json(&(
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                bits(row.get(3)?),
                bits(row.get(4)?),
                bits(row.get(5)?),
                bits(row.get(6)?),
                row.get::<_, i64>(7)?,
                row.get::<_, String>(8)?,
                row.get::<_, String>(9)?,
            )))
        },
    )
    .unwrap()
}

#[derive(Debug, Deserialize, PartialEq)]
struct Tables {
    market_offers: Vec<String>,
    web_offers: Vec<String>,
    price_history: Vec<String>,
}

#[test]
fn readings_stored_and_failed_over_weeks_leave_what_the_typescript_leaves() {
    #[derive(Deserialize)]
    struct Step {
        at: i64,
        op: String,
        id: i64,
        market: Market,
        via: Option<Via>,
        offers: Option<String>,
        #[serde(default)]
        expect: Value,
    }
    rt::run_paused(async {
        let db = set_up();
        let scenarios = read::<Vec<String>, Tables>(include_str!("../../tests/golden/prices/stored_offers.json"));
        assert!(scenarios.len() >= 140);
        let mut steps = 0;
        for (n, scenario) in scenarios.iter().enumerate() {
            db.exec("DELETE FROM market_offers; DELETE FROM web_offers; DELETE FROM price_history").unwrap();
            for step in &scenario.input {
                let Step { at, op, id, market, via, offers, expect } = serde_json::from_str(step).unwrap();
                let via = via.unwrap_or(LIST);
                clock::mock(at);
                steps += 1;
                match op.as_str() {
                    "store" => store(id, &serde_json::from_str::<Vec<Offer>>(&offers.unwrap()).unwrap(), market, via).unwrap(),
                    "unread" => store_unread(id, market, via).unwrap(),
                    "held" => {
                        let got = held(id, market, via).unwrap().map_or(Value::Null, |stored| {
                            json!({
                                "offers": stored.offers.as_ref().map(js::json),
                                "at": stored.at,
                                "seenAt": stored.seen_at,
                                "fresh": stored.fresh,
                                "due": stored.due,
                                "failures": stored.failures,
                                "retryIn": stored.retry_in,
                                "settled": settled(Some(&stored)),
                                "listed": listed_now(&stored),
                            })
                        });
                        assert_eq!(got, expect, "scenario {n}: {step}");
                    }
                    "history" => {
                        let got: Vec<Value> = history(id, market)
                            .unwrap()
                            .into_iter()
                            .map(|p| json!([p.day, bits(p.ml), bits(p.price), bits(p.low), bits(p.high), p.shops, p.currency]))
                            .collect();
                        assert_eq!(Value::from(got), expect, "scenario {n}: {step}");
                    }
                    other => panic!("no step is called {other}"),
                }
            }
            let left =
                Tables { market_offers: offers_rows(&db, "market_offers"), web_offers: offers_rows(&db, "web_offers"), price_history: history_rows(&db) };
            assert_eq!(left, scenario.output, "scenario {n}");
        }
        assert!(steps >= 2500);
    });
}

#[test]
fn the_old_offers_are_taken_over_into_the_rows_the_typescript_makes_of_them() {
    #[derive(Deserialize)]
    struct Before {
        at: i64,
        market: Market,
        old: Vec<(i64, Option<String>, Option<i64>, i64)>,
        sold: IndexMap<String, Option<SoldAs>>,
        there: Vec<There>,
    }
    #[derive(Deserialize)]
    struct There {
        id: i64,
        market: Market,
        offers: String,
    }
    #[derive(Debug, Deserialize, PartialEq)]
    struct After {
        taken: usize,
        again: usize,
        market_offers: Vec<String>,
        history: usize,
    }
    rt::run_paused(async {
        let db = set_up();
        let scenarios = read::<String, After>(include_str!("../../tests/golden/prices/take_over.json"));
        assert!(scenarios.len() >= 120);
        for (n, scenario) in scenarios.iter().enumerate() {
            db.exec("DELETE FROM market_offers; DELETE FROM web_offers; DELETE FROM price_history; DELETE FROM price_offers; DELETE FROM migrations WHERE name = 'offers-by-market'")
                .unwrap();
            let before: Before = serde_json::from_str(&scenario.input).unwrap();
            clock::mock(before.at);
            for (id, offers, fetched_at, tried_at) in &before.old {
                db.run("INSERT INTO price_offers (id, offers, fetched_at, tried_at) VALUES (?, ?, ?, ?)", params![id, offers, fetched_at, tried_at]).unwrap();
            }
            for there in &before.there {
                store(there.id, &serde_json::from_str::<Vec<Offer>>(&there.offers).unwrap(), there.market, LIST).unwrap();
            }
            let sold_as = |id: i64| Ok(before.sold.get(&id.to_string()).and_then(Option::as_ref).map(SoldAs::sold));
            let taken = take_over(before.market, sold_as).unwrap();
            let again = take_over(before.market, sold_as).unwrap();
            let after = After { taken, again, market_offers: offers_rows(&db, "market_offers"), history: history_rows(&db).len() };
            assert_eq!(after, scenario.output, "scenario {n}: {}", scenario.input);
        }
    });
}

const USUAL: [&str; 30] = [
    "USD", "JPY", "BGN", "CZK", "DKK", "GBP", "HUF", "PLN", "RON", "SEK", "CHF", "ISK", "NOK", "TRY", "AUD", "BRL", "CAD", "CNY", "HKD", "IDR", "ILS", "INR",
    "KRW", "MXN", "MYR", "NZD", "PHP", "SGD", "THB", "ZAR",
];

/// The bank's file as the replayed scenarios serve it (tools/golden/prices.cjs: ratesFile)
fn rates_file(day: &str, lines: &[String]) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>
<gesmes:Envelope xmlns:gesmes=\"http://www.gesmes.org/xml/2002-08-01\" xmlns=\"http://www.ecb.int/vocabulary/2002-08-01/eurofxref\">
\t<gesmes:subject>Reference rates</gesmes:subject>
\t<Cube>
\t\t<Cube time='{day}'>
{}
\t\t</Cube>
\t</Cube>
</gesmes:Envelope>",
        lines.join("\n")
    )
}

/// The file of a day (goodFile)
fn good_file(day: &str) -> String {
    rates_file(
        day,
        &USUAL.iter().enumerate().map(|(i, code)| format!("\t\t\t<Cube currency='{code}' rate='{}.{:02}'/>", i + 1, 16 + i * 7)).collect::<Vec<_>>(),
    )
}

/// What the bank answers to a request made now (answerOf)
#[derive(Debug, Clone, Deserialize)]
struct Reply {
    status: Option<u16>,
    #[serde(default)]
    good: bool,
    #[serde(default)]
    short: bool,
    body: Option<String>,
    redirect: Option<String>,
    fails: Option<String>,
    way: Option<String>,
}

impl Reply {
    fn answer(&self) -> Result<PageResponse> {
        if let Some(message) = &self.fails {
            return Err(Error::new(message.clone()));
        }
        if let Some(message) = &self.way {
            return Err(Error::way(message.clone()));
        }
        let day = clock::day(clock::now_ms());
        let body = if self.good {
            good_file(&day)
        } else if self.short {
            rates_file(&day, &USUAL[..12].iter().map(|code| format!("\t\t\t<Cube currency='{code}' rate='2.5'/>")).collect::<Vec<_>>())
        } else {
            self.body.clone().unwrap_or_default()
        };
        Ok(PageResponse { status: self.status.unwrap_or(0), body, redirect: self.redirect.clone().unwrap_or_default() })
    }
}

/// What was warned of since the last look, as the TypeScript's replay kept it
fn warned() -> Vec<String> {
    logger::captured()
        .into_iter()
        .filter_map(|(level, message)| match level {
            Level::Warn => Some(message),
            Level::Error => Some(format!("error: {message}")),
            _ => None,
        })
        .collect()
}

/// The row of the exchange rates, the usual file's rates written "usual" (ratesRow)
fn rates_row(db: &Db) -> Value {
    let usual = js::json(&parse_rates(&good_file("2026-12-01")).unwrap().per_euro);
    db.get("SELECT day, rates, fetched_at, tried_at, typeof(fetched_at) || ' ' || typeof(tried_at) FROM exchange_rates WHERE base = 'EUR'", [], |row| {
        let rates = row.get::<_, Option<String>>(1)?.map(|rates| if rates == usual { "usual".to_owned() } else { rates });
        Ok(json!([row.get::<_, Option<String>>(0)?, rates, row.get::<_, Option<i64>>(2)?, row.get::<_, i64>(3)?, row.get::<_, String>(4)?]))
    })
    .unwrap()
    .unwrap_or(Value::Null)
}

#[test]
fn exchange_rates_looked_for_over_days_are_asked_for_and_stored_when_the_typescript_asks_and_stores() {
    #[derive(Deserialize)]
    struct Step {
        at: i64,
        reply: Reply,
        expect: Expect,
    }
    #[derive(Debug, Deserialize, PartialEq)]
    struct Expect {
        asked: usize,
        url: Option<String>,
        day: Option<String>,
        row: Value,
        warned: Vec<String>,
    }
    rt::run_paused(async {
        let db = set_up();
        transport::set_no_gap(true);
        logger::capture();
        let asked: Rc<RefCell<Vec<String>>> = Rc::default();
        let reply: Rc<RefCell<Option<Reply>>> = Rc::default();
        let (noted, answers) = (asked.clone(), reply.clone());
        transport::stand_in(move |url, _| {
            noted.borrow_mut().push(url);
            let answer = answers.borrow().as_ref().expect("a reply is set before a look").answer();
            async move { answer }
        });
        let scenarios = read::<Vec<String>, usize>(include_str!("../../tests/golden/prices/rates_refreshed.json"));
        assert!(scenarios.len() >= 150);
        let mut looks = 0;
        for (n, scenario) in scenarios.iter().enumerate() {
            db.exec("DELETE FROM upstream_requests; DELETE FROM upstream_state; DELETE FROM exchange_rates").unwrap();
            asked.borrow_mut().clear();
            for step in &scenario.input {
                let Step { at, reply: answer, expect } = serde_json::from_str(step).unwrap();
                clock::mock(at);
                *reply.borrow_mut() = Some(answer);
                let before = asked.borrow().len();
                drop(warned());
                refresh_rates().await.unwrap();
                looks += 1;
                let got = Expect {
                    asked: asked.borrow().len(),
                    url: asked.borrow().get(before).cloned(),
                    day: rates().unwrap().map(|table| table.day),
                    row: rates_row(&db),
                    warned: warned(),
                };
                assert_eq!(got, expect, "scenario {n}: {step}");
            }
            assert_eq!(asked.borrow().len(), scenario.output, "scenario {n}");
        }
        assert!(looks >= 1500);
    });
}

#[test]
fn exchange_rates_kept_fresh_on_the_timer_are_asked_for_at_the_moments_the_typescript_asks() {
    #[derive(Debug, Deserialize)]
    struct Run {
        start: i64,
        replies: Vec<String>,
        steps: Vec<String>,
    }
    #[derive(Deserialize)]
    struct Step {
        advance: u64,
        expect: Expect,
    }
    #[derive(Debug, Deserialize, PartialEq)]
    struct Expect {
        requests: Vec<i64>,
        day: Option<String>,
        row: Value,
    }
    let scenarios = read::<Run, Vec<String>>(include_str!("../../tests/golden/prices/rates_on_the_timer.json"));
    assert!(scenarios.len() >= 40);
    let mut requests_made = 0;
    for (n, scenario) in scenarios.into_iter().enumerate() {
        // Each start of the service is a thread of its own: its own store, timers and rate source
        let made = std::thread::spawn(move || {
            rt::run_paused(async {
                let db = set_up();
                transport::set_no_gap(true);
                logger::capture();
                let start = scenario.input.start;
                clock::mock(start);
                let replies: Vec<Reply> = scenario.input.replies.iter().map(|reply| serde_json::from_str(reply).unwrap()).collect();
                let requests: Rc<RefCell<Vec<i64>>> = Rc::default();
                let noted = requests.clone();
                transport::stand_in(move |_, _| {
                    noted.borrow_mut().push(clock::now_ms() - start);
                    // The first reply to the first request, the last one from then on
                    let answer = replies[noted.borrow().len().min(replies.len()) - 1].answer();
                    async move { answer }
                });
                start_rates();
                for step in &scenario.input.steps {
                    let Step { advance, expect } = serde_json::from_str(step).unwrap();
                    rt::advance(advance).await;
                    let got = Expect { requests: requests.borrow().clone(), day: rates().unwrap().map(|table| table.day), row: rates_row(&db) };
                    assert_eq!(got, expect, "scenario {n}: {step}");
                }
                assert_eq!(warned(), scenario.output, "scenario {n}");
                requests.borrow().len()
            })
        })
        .join()
        .unwrap();
        requests_made += made;
    }
    assert!(requests_made >= 100, "only {requests_made} requests in all");
}

/// A page is read as far as [`MAX_OFFERS`] offers: what is done with a list afterwards
/// compares its offers with each other, and no list of a perfume is near as long.
#[test]
fn an_offers_page_is_read_as_far_as_a_list_of_offers_may_be_long() {
    let cards: Vec<String> = (0..MAX_OFFERS + 3).map(|at| card(&format!("Shop{at}.com"), "71.24", "100 ml")).collect();
    logger::capture();
    let read = parse_offers(&page(&cards), Market::Us);
    assert_eq!(read.len(), MAX_OFFERS);
    assert_eq!(read.last().map(|offer| offer.shop.as_str()), Some(format!("shop{}.com", MAX_OFFERS - 1).as_str()));
    assert_eq!(logger::captured_at(Level::Warn), [format!("An offers page lists more than {MAX_OFFERS} offers: the rest is left out")]);
    // One that is as long as a list may be is read whole, and nothing is said
    assert_eq!(parse_offers(&page(&cards[..MAX_OFFERS]), Market::Us).len(), MAX_OFFERS);
    assert!(logger::captured_at(Level::Warn).is_empty());
    // Every shop of a size is counted once, in the order the sizes first come
    let offers =
        [offer("a", 50.0, 1.0, "USD", None), offer("b", 100.0, 2.0, "USD", None), offer("a", 50.0, 3.0, "USD", None), offer("c", 50.0, 1.0, "USD", None)];
    assert_eq!(shops_listing(&offers), [(50.0, 2), (100.0, 1)]);
}
