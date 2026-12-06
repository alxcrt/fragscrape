//! The reading of a market's offers. From Jest: `tests/catalog/service.test.ts`, "what a
//! perfume costs" (1312–1580), and `tests/catalog/marketsHomeEu.test.ts` (56–87), each test
//! under its name there. After them, what Jest did not ask.

use regex::Regex;
use serde_json::json;

use super::super::details::{detail, no_second_detail_stand_in, second_detail_stand_in, stored_perfume_stand_in};
use super::super::pages::forget_fake_pages;
use super::super::price_answers::{offers_queued, prices_of};
use super::world::*;
use super::*;
use crate::catalog::source::ListingItem;
use crate::database::{self, StoredPerfume};
use crate::logger::Level;
use crate::types::{Gender, Perfume};

// ---------- tests/catalog/service.test.ts: what a perfume costs ----------

/// This server alone, in the US; a dollar is 1/1.16 euros and a leu 1/5.09
fn world() -> World {
    World::home_us(&rates_file(&[("USD", "1.1600"), ("RON", "5.0900")]))
}

/// An offer as the first source's offers page has it; the shop's own page names the product
fn offer(shop: &str, price: &str, size: &str, product: &str) -> String {
    offer_through("https://www.dpbolvw.net/click-7518701-14472060?url=", shop, price, size, product, "$")
}

fn offers_page(offers: &[String]) -> String {
    offers_page_of("Sauvage by Dior Preise", offers, "\n    <div class=\"ebay_wrapper\"><div class=\"prices-grid products-grid-ebay mt-0-5 hide\"></div></div>")
}

/// Three shops' offers for the perfume of that name: 100 ml at 135 and 120.50, 30 ml at 75
fn offered(name: &str) -> String {
    let product = format!("christian-dior-mens-{}-edt-spray", name.to_lowercase().replace(' ', "-"));
    offers_page(&[
        offer("sephora.com", "135.00", "100 ml", &product),
        offer("jomashop.com", "120.50", "3.4 oz", &product),
        offer("macys.com", "75.00", "1 oz", &product),
    ])
}

/// A page that is no offers page
const SOMETHING_ELSE: &str = "<html><body>Something else</body></html>";

/// `/^\d{4}-\d{2}-\d{2}T/`
fn is_a_moment(text: &str) -> bool {
    Regex::new(r"^\d{4}-\d{2}-\d{2}T").unwrap().is_match(text)
}

#[test]
fn is_read_from_the_shops_offers_once_and_answered_from_what_is_stored_after_that() {
    rt::run_paused(async {
        let world = world();
        let id = entry("Sauvage");
        world.page(US, "Dior/Sauvage", offered("Sauvage"));
        let first = price(id, plain()).await;
        assert_matches(
            &told(&first),
            json!({
                "complete": true,
                "prices": { "id": id, "currency": "USD", "estimate": { "ml": 100, "price": 127.75, "basis": "shops", "low": 120.5, "high": 135, "shops": 2 }, "sizes": [{ "ml": 30 }, { "ml": 100 }] },
            }),
        );
        assert!(is_a_moment(first.prices.as_of.as_deref().unwrap()));
        let asked = world.urls();
        assert_eq!(asked.len(), 1);
        assert!(asked[0].ends_with("/Perfumes/Dior/Sauvage/prices?provider=&order=prog_name&reset=1"), "{asked:?}");
        assert_matches(&price(id, sized(30.0)).await.prices.estimate, json!({ "ml": 30, "price": 75 }));
        assert_matches(&price(id, sized(50.0)).await.prices.estimate, json!({ "ml": 50, "basis": "scaled" }));
        assert_eq!(world.urls().len(), 1);
    });
}

#[test]
fn is_not_known_when_no_shop_offers_the_perfume_which_is_remembered() {
    rt::run_paused(async {
        let world = world();
        let id = entry("Unsold");
        world.page(US, "Dior/Unsold", offers_page(&[]));
        assert_eq!(
            told(&price(id, sized(100.0)).await),
            json!({ "complete": true, "prices": { "id": id, "currency": null, "estimate": null, "sizes": [], "offers": [] } })
        );
        price(id, plain()).await;
        assert_eq!(world.offers_asked().len(), 1);
        // A perfume without an offers page at all is the same
        let gone = entry("Gone");
        assert_eq!(price(gone, plain()).await.prices.estimate, None);
        price(gone, plain()).await;
        assert_eq!(world.offers_asked().len(), 2);
    });
}

#[test]
fn is_still_to_be_read_when_the_source_cannot_be_asked_now_nothing_is_stored() {
    rt::run_paused(async {
        let world = world();
        let id = entry("Busy");
        world.page(US, "Dior/Busy", offered("Busy"));
        world.spent("first", 12);
        assert_matches(&told(&price(id, plain()).await), json!({ "complete": false, "prices": { "estimate": null } }));
        assert_eq!(world.urls().len(), 0);
        assert_eq!(held(id, US), None);
        world.db.run("DELETE FROM upstream_requests", ()).unwrap();
        assert_matches(&told(&price(id, plain()).await), json!({ "complete": true, "prices": { "estimate": { "ml": 100 } } }));
    });
}

#[test]
fn is_not_looked_for_at_the_first_source_twice_when_that_has_no_such_perfume() {
    rt::run_paused(async {
        let world = world();
        let id = catalog::insert_from_search("Nowhere Sold", "Maison Unlisted", Some(2020), None).unwrap();
        assert_matches(&told(&price(id, plain()).await), json!({ "complete": true, "prices": { "estimate": null } }));
        // It was searched for; no offers page was asked for, since it has no page
        assert!(!world.urls().is_empty());
        assert_eq!(world.offers_asked().len(), 0);
        let before = world.urls().len();
        price(id, plain()).await;
        assert_eq!(world.urls().len(), before);
        // On a shelf it is "no price", not "still to be read" for ever
        let other = catalog::insert_from_search("Nowhere Sold Either", "Maison Unlisted", Some(2021), None).unwrap();
        assert_matches(&prices_of(&[item(other)], None, None).await.unwrap(), json!([{ "id": other, "pending": true }]));
        until(|| held(other, US).is_some()).await;
        let again = prices_of(&[item(other)], None, None).await.unwrap().remove(0);
        assert_matches(&again, json!({ "id": other, "estimate": null }));
        assert_eq!(again.pending, None);
    });
}

#[test]
fn is_never_another_perfumes_such_offers_are_asked_for_once_more_and_then_none_are_kept() {
    rt::run_paused(async {
        let world = world();
        let foreign = || {
            offers_page(&["sephora.com", "jomashop.com", "macys.com", "fragrancex.com"].map(|shop| offer(shop, "99.00", "100 ml", "chanel-bleu-de-chanel-edp")))
                .replacen("</body>", r#"<img class="p-main-img" src="https://media.parfumo.com/perfumes/ab/abcdef-bleu-de-chanel_1200.jpg"></body>"#, 1)
        };
        let id = entry("Marked");
        world.pages(US, "Dior/Marked", [foreign().into(), foreign().into()]);
        // Not "no shop offers it": the reading failed, and is worth another try in six hours
        let marked = price(id, plain()).await;
        assert_matches(&told(&marked), json!({ "complete": false, "prices": { "estimate": null, "sizes": [] } }));
        assert!(marked.retry_after.unwrap() > 6 * 3600 - 10);
        assert_eq!(world.offers_asked().len(), 2);
        let stored = held(id, US).unwrap();
        assert_eq!((stored.offers, stored.failures), (None, 1));
        // ...and the page is left alone until then
        price(id, plain()).await;
        assert_eq!(world.offers_asked().len(), 2);

        // Its own offers at the second request are kept
        let next = entry("Sauvage Again");
        world.pages(US, "Dior/Sauvage Again", [foreign().into(), offered("Sauvage Again").into()]);
        assert_matches(&price(next, plain()).await.prices.estimate, json!({ "ml": 100, "price": 127.75 }));
        assert_eq!(world.offers_asked().len(), 4);
    });
}

#[test]
fn checks_a_list_photo_even_with_zero_or_two_readable_shop_addresses() {
    rt::run_paused(async {
        let world = world();
        let pictured = |html: &str, slug: &str, rated: bool| {
            let rating = if rated {
                r#"<div itemtype="https://schema.org/AggregateRating"><span itemprop="ratingValue">8</span><span itemprop="ratingCount">100</span></div>"#
            } else {
                ""
            };
            html.replacen(
                "</body>",
                &format!("\n      <img class=\"p-main-img\" src=\"https://media.parfumo.com/perfumes/ab/abcdef-{slug}_1200.jpg\">\n      {rating}</body>"),
                1,
            )
        };
        let links_to_shops = Regex::new(r#"href="[^"]*""#).unwrap();
        for links in [0, 2] {
            let name = format!("Sparse {links}");
            let id = entry(&name);
            let offers: Vec<String> = (0..links.max(1)).map(|i| offer(&format!("shop{i}.com"), "99.00", "100 ml", "dior-sparse")).collect();
            let mut html = offers_page(&offers);
            if links == 0 {
                html = links_to_shops.replace_all(&html, r#"href="https://affiliate.example/123""#).into_owned();
            }
            let foreign = pictured(&html, "bleu-de-chanel", false);
            world.pages(US, &format!("Dior/{name}"), [foreign.clone().into(), foreign.into()]);
            assert_matches(&told(&price(id, plain()).await), json!({ "complete": false, "prices": { "estimate": null, "sizes": [], "offers": [] } }));
            let stored = held(id, US).unwrap();
            assert_eq!((stored.offers, stored.failures), (None, 1));
        }
        assert_eq!(world.offers_asked().len(), 4);

        let recovered = entry("Sparse Recovered");
        let own = pictured(&offers_page(&[offer("a.com", "99.00", "100 ml", "123")]), "sparse-recovered-dior", false);
        world.pages(US, "Dior/Sparse Recovered", [own.replacen("abcdef-sparse-recovered-dior", "abcdef-bleu-de-chanel", 1).into(), own.into()]);
        assert_matches(&price(recovered, plain()).await.prices.estimate, json!({ "price": 99, "shops": 1 }));
        assert_eq!(world.offers_asked().len(), 6);

        for rated in [false, true] {
            let name = format!("Partial {rated}");
            let id = entry(&name);
            let partial = pictured(&offers_page(&[offer("a.com", "90.00", "100 ml", "123")]), "other-dior", rated);
            world.pages(US, &format!("Dior/{name}"), [partial.clone().into(), partial.into()]);
            assert_eq!(price(id, plain()).await.prices.estimate.map(|estimate| estimate.price), rated.then_some(90.0));
        }
    });
}

#[test]
fn is_not_asked_for_again_and_again_when_the_page_is_not_an_offers_page() {
    rt::run_paused(async {
        let world = world();
        let id = entry("Changed");
        world.page(US, "Dior/Changed", SOMETHING_ELSE);
        assert_matches(&told(&price(id, plain()).await), json!({ "complete": false, "prices": { "estimate": null } }));
        price(id, plain()).await;
        assert_eq!(world.offers_asked().len(), 1);
        // Six hours on it is tried again
        world.db.run("UPDATE market_offers SET tried_at = ? WHERE id = ?", (now() - 7 * 3600, id)).unwrap();
        world.page(US, "Dior/Changed", offered("Changed"));
        assert_matches(&told(&price(id, plain()).await), json!({ "complete": true, "prices": { "estimate": { "price": 127.75 } } }));
    });
}

#[test]
fn is_no_price_for_good_once_the_page_has_failed_three_times_running_and_still_tried_again() {
    rt::run_paused(async {
        let world = world();
        let id = entry("Broken");
        world.page(US, "Dior/Broken", SOMETHING_ELSE);
        let later = || world.db.run("UPDATE market_offers SET tried_at = ? WHERE id = ?", (now() - 7 * 3600, id)).unwrap();
        assert_matches(&told(&price(id, plain()).await), json!({ "complete": false }));
        later();
        assert_matches(&told(&price(id, plain()).await), json!({ "complete": false }));
        later();
        assert_matches(&told(&price(id, plain()).await), json!({ "complete": true, "prices": { "estimate": null } }));
        assert_eq!(world.offers_asked().len(), 3);
        // On a shelf it is "no price" then, not "still to be read" for ever
        assert_eq!(prices_of(&[item(id)], None, None).await.unwrap()[0].pending, None);
        later();
        world.page(US, "Dior/Broken", offered("Broken"));
        assert_matches(&told(&price(id, plain()).await), json!({ "complete": true, "prices": { "estimate": { "price": 127.75 } } }));
    });
}

#[test]
fn is_answered_at_once_from_offers_a_week_old_which_are_read_again_behind_the_answer() {
    rt::run_paused(async {
        let world = world();
        let id = entry("Aged");
        world.page(US, "Dior/Aged", offered("Aged"));
        price(id, plain()).await;
        world.db.run("UPDATE market_offers SET fetched_at = ? WHERE id = ?", (now() - 8 * 86400, id)).unwrap();
        world.page(US, "Dior/Aged", offers_page(&[offer("sephora.com", "150.00", "100 ml", "dior-aged-edt")]));
        assert_matches(&price(id, plain()).await.prices.estimate, json!({ "price": 127.75 }));
        until(|| held(id, US).is_some_and(|stored| !stored.due)).await;
        assert_eq!(world.offers_asked().len(), 2);
        assert_matches(&told(&price(id, plain()).await), json!({ "complete": true, "prices": { "estimate": { "price": 150, "shops": 1 } } }));
        assert_eq!(world.offers_asked().len(), 2);
    });
}

#[test]
fn is_answered_for_a_whole_shelf_from_what_is_stored_the_rest_being_read_in_the_background() {
    rt::run_paused(async {
        let world = world();
        let (known, fresh) = (entry("Shelf Known"), entry("Shelf New"));
        world.page(US, "Dior/Shelf Known", offered("Shelf Known"));
        world.page(US, "Dior/Shelf New", offers_page(&[offer("sephora.com", "200.00", "50 ml", "dior-shelf-new")]));
        price(known, plain()).await;
        let shelf = prices_of(&[item_of(known, 30.0), item(99_999_999), item(fresh)], None, None).await.unwrap();
        // In the order given, the unknown id left out; nothing was waited for
        assert_matches(&shelf, json!([{ "id": known, "estimate": { "ml": 30, "price": 75 } }, { "id": fresh, "estimate": null, "pending": true }]));
        assert_eq!(shelf[0].pending, None);
        until(|| offers_read(fresh, US)).await;
        let read = prices_of(&[item(fresh)], None, None).await.unwrap();
        assert_matches(&read, json!([{ "id": fresh, "estimate": { "ml": 50, "price": 200 } }]));
        assert_eq!(world.offers_asked().len(), 2);
    });
}

#[test]
fn is_given_in_another_currency_at_the_days_exchange_rate_read_when_it_never_was() {
    rt::run_paused(async {
        let world = world();
        let id = entry("Converted");
        world.page(US, "Dior/Converted", offered("Converted"));
        let answer = price(id, in_currency("EUR")).await;
        assert_matches(&answer.prices, json!({ "currency": "EUR", "rateDay": "2026-12-01", "estimate": { "ml": 100, "price": 110.13 } }));
        assert_eq!(world.bank_asked(), 1);
        assert_eq!(price(id, in_currency("RON")).await.prices.estimate.unwrap().price, 560.56);
        assert_matches(&price(id, in_currency("USD")).await.prices, json!({ "currency": "USD", "estimate": { "price": 127.75 } }));
        assert_eq!(world.bank_asked(), 1);
        // A currency the rates do not list is refused, not answered with nothing
        let failed = refused(id, in_currency("XXX")).await;
        assert_eq!(failed.status(), Some(400));
        assert!(failed.message().contains("RON"), "{failed}");
    });
}

#[test]
fn refuses_a_currency_that_does_not_exist_also_when_it_is_the_first_currency_ever_asked_for() {
    rt::run_paused(async {
        let world = world();
        let id = entry("Unlisted Currency");
        world.page(US, "Dior/Unlisted Currency", offered("Unlisted Currency"));
        assert_eq!(refused(id, in_currency("XXX")).await.status(), Some(400));
        // ...before the perfume's offers were asked for
        assert_eq!(world.offers_asked().len(), 0);
    });
}

#[test]
fn cannot_be_converted_while_the_exchange_rates_cannot_be_read_and_says_so() {
    rt::run_paused(async {
        let world = world();
        let id = entry("Unconverted");
        world.page(US, "Dior/Unconverted", offered("Unconverted"));
        world.bank_answers(500);
        assert_eq!(refused(id, in_currency("EUR")).await.status(), Some(503));
        // In the shops' own currency it is answered all the same
        assert_matches(&price(id, plain()).await.prices, json!({ "currency": "USD", "estimate": { "price": 127.75 } }));
        assert_matches(&price(id, in_currency("USD")).await.prices.estimate, json!({ "price": 127.75 }));
    });
}

#[test]
fn is_not_found_for_a_perfume_the_catalog_does_not_hold() {
    rt::run_paused(async {
        let _world = world();
        assert_eq!(refused(99_999_999, plain()).await.status(), Some(404));
    });
}

#[test]
fn is_left_unread_while_perfume_pages_rest_after_the_source_answered_with_another_perfumes_page() {
    rt::run_paused(async {
        let world = world();
        // (The Jest tests' database answered every address with details stored and fresh)
        stored_perfume_stand_in(|_| Some(StoredPerfume { perfume: Perfume::default(), age_seconds: 0.0 }));
        let marked = catalog::upsert_item(&ListingItem {
            path: Some("Dior/Resting".to_owned()),
            media_key: Some("cc33d1".to_owned()),
            image: Some("perfumes/cc/cc33d1_resting-dior_1200.jpg".to_owned()),
            name: "Resting".to_owned(),
            brand: "Dior".to_owned(),
            year: Some(2015),
            gender: Some(Gender::Male),
            rating: Some(8.0),
            votes: Some(100),
            ..ListingItem::default()
        })
        .unwrap();
        let id = entry("Rested");
        world.page(US, "Dior/Rested", offered("Rested"));
        second_detail_stand_in(|_, _| Ok(None));
        world.perfume_page(
            "Dior/Resting",
            r#"<html><h1 class="p_name_h1" itemprop="name">Resting</h1><img class="p-main-img" itemprop="image" src="https://media.parfumo.com/perfumes/0d/0d9e6c-ippi-patchouli-carrement-belle_1200.jpg"></html>"#,
        );
        assert_eq!(detail(marked, "https://h").await.unwrap_err().status(), Some(503));
        assert_matches(&told(&price(id, plain()).await), json!({ "complete": false, "prices": { "estimate": null } }));
        assert_eq!(world.offers_asked().len(), 0);
        assert_eq!(held(id, US), None);
        no_second_detail_stand_in();
        forget_fake_pages();
    });
}

// ---------- tests/catalog/marketsHomeEu.test.ts: a server whose own market is the EU ----------

/// The same service standing in the EU: it sees the EU's shops by itself, and reaches the
/// US's through a proxy. Nothing in it may take for granted which market is which.
mod a_server_whose_own_market_is_the_eu {
    use super::*;

    fn offer(shop: &str, price: &str, size: &str, sign: &str) -> String {
        let (whole, part) = price.split_once('.').unwrap();
        let link = crate::js::encode_uri_component(&format!("https://www.{shop}/dior-home-eau-de-toilette.html"));
        format!(
            r#"<div class="col"><a href="https://www.awin1.com/cread.php?url={link}" class="card">
  <img class="prog_img" alt="{shop}"><div class="price pblue bold"><span class="price-split"><span class="price-int">{whole}</span><span class="price-sup">{part}<span class="price-cur">{sign}</span></span></span> <span class="label_a small">{size}</span></div></a></div>"#
        )
    }

    fn offers_page(offers: &[String]) -> String {
        let listed = if offers.is_empty() { "No offers found".to_owned() } else { format!(r#"<div class="prices-grid">{}</div>"#, offers.concat()) };
        format!(r#"<html><body><div class="prices-header-actions"></div>{listed}</body></html>"#)
    }

    fn eu_shops() -> String {
        offers_page(&[offer("douglas.de", "96.00", "100 ml", "€"), offer("flaconi.de", "104.00", "100 ml", "€")])
    }

    fn us_shops() -> String {
        offers_page(&[offer("sephora.com", "135.00", "100 ml", "$"), offer("macys.com", "125.00", "3.4 oz", "")])
    }

    fn entry(name: &str) -> i64 {
        catalog::upsert_item(&ListingItem {
            path: Some(format!("Dior/{name}")),
            name: name.to_owned(),
            brand: "Dior".to_owned(),
            year: Some(2015),
            ..ListingItem::default()
        })
        .unwrap()
    }

    /// (`beforeAll`) Offers stored by the release before there were markets, this server's
    /// own readings, are in the store when the service starts and takes them over
    fn world() -> World {
        let world = World::open_after(EU, &[(US, US_PROXY)], None, &rates_file(&[("USD", "1.2500")]), |db| {
            db.exec("CREATE TABLE price_offers (id INTEGER PRIMARY KEY, offers TEXT, fetched_at INTEGER, tried_at INTEGER NOT NULL DEFAULT 0)").unwrap();
            let offers = json!([{ "shop": "douglas.de", "ml": 100, "price": 90, "currency": "EUR", "link": null }]).to_string();
            db.run("INSERT INTO price_offers (id, offers, fetched_at) VALUES (777, ?, 1000)", [offers]).unwrap();
        });
        take_over_old_offers().unwrap();
        world
    }

    /// Every request but the bank's, with the proxy it was asked through and the perfume
    /// whose offers page it asks for ("" for any other page)
    fn asked(world: &World) -> Vec<(Option<String>, String)> {
        let path = |url: &str| url.split_once("/Perfumes/").and_then(|(_, rest)| rest.split_once("/prices?")).map_or("", |(path, _)| path).to_owned();
        world.asked().into_iter().filter(|asked| !asked.url.contains("ecb.europa.eu")).map(|asked| (asked.proxy, path(&asked.url))).collect()
    }

    fn markets() -> Vec<(Market, MarketState)> {
        price_markets().unwrap().into_iter().collect()
    }

    #[test]
    fn reads_the_eus_shops_by_itself_and_the_uss_through_the_proxy() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Home");
            world.page(EU, "Dior/Home", eu_shops());
            world.page(US, "Dior/Home", us_shops());
            assert_matches(&price(id, in_currency("EUR")).await.prices, json!({ "market": "eu", "currency": "EUR", "estimate": { "price": 100, "shops": 2 } }));
            assert_eq!(asked(&world), [(None, "Dior/Home".to_owned())]);
            // An unsigned price read as the US shops' is in dollars
            assert_matches(&price(id, in_currency("USD")).await.prices, json!({ "market": "us", "currency": "USD", "estimate": { "price": 130, "shops": 2 } }));
            assert_eq!(asked(&world)[1], (Some(US_PROXY.to_owned()), "Dior/Home".to_owned()));
        });
    }

    #[test]
    fn answers_a_request_that_names_neither_currency_nor_market_from_its_own_market_in_euros() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Plain");
            world.page(EU, "Dior/Plain", eu_shops());
            assert_matches(&price(id, plain()).await.prices, json!({ "market": "eu", "currency": "EUR", "estimate": { "price": 100 } }));
            assert_eq!(asked(&world), [(None, "Dior/Plain".to_owned())]);
        });
    }

    #[test]
    fn took_over_the_offers_stored_before_as_its_own_markets() {
        let _world = world();
        let taken = held(777, EU).unwrap();
        let offers = taken.offers.unwrap();
        assert_eq!(offers.len(), 1);
        assert_eq!((offers[0].shop.as_str(), offers[0].price), ("douglas.de", 90.0));
        assert_eq!(taken.seen_at, Some(1000));
        assert_eq!(held(777, US), None);
    }

    #[test]
    fn says_which_markets_can_be_asked_and_when_the_way_to_one_rests() {
        rt::run_paused(async {
            let world = world();
            assert_eq!(markets(), [(EU, MarketState::Open), (US, MarketState::Open)]);
            let id = entry("Down");
            world.page(US, "Dior/Down", Error::way("request failed: curl: (7) Failed to connect"));
            assert_matches(&told(&price(id, in_currency("USD")).await), json!({ "complete": false }));
            assert_eq!(markets(), [(EU, MarketState::Open), (US, MarketState::Resting)]);
        });
    }
}

// ---------- not in Jest ----------

/// A perfume the catalog has only by name: its page at the first source is still to be found
fn unplaced(name: &str) -> i64 {
    catalog::insert_from_search(name, "Dior", Some(2020), None).unwrap()
}

fn row(id: i64) -> CatalogRow {
    catalog::get_by_id(id).unwrap().unwrap()
}

/// This server in the US with a way to the EU's shops, as in `tests/catalog/markets.test.ts`
fn two_markets() -> World {
    World::with_eu(&rates_file(&[("USD", "1.2500"), ("RON", "5.0000")]))
}

/// Before anything is asked, in this order: is there a way to the market at all; has it
/// budget left for whoever asks. Only then is the perfume's page looked for, which costs a
/// request from here.
#[test]
fn the_checks_of_a_reading_are_made_in_their_order_before_anything_is_asked() {
    rt::run_paused(async {
        let world = world();
        logger::capture();
        // No way to the market: not "busy", a failure of the reading, which is remembered. No
        // budget is asked about and no page looked for, though both would say no too.
        let id = unplaced("No Way");
        world.spent("first", 12);
        assert_eq!(load_offers(&row(id), EU, Urgency::Waiting).await, Ok(()));
        let stored = prices::held(id, EU, Via::List).unwrap().unwrap();
        assert_eq!((stored.offers, stored.failures), (None, 1));
        assert_eq!(logger::captured_at(Level::Warn), [format!("The eu offers of perfume {id} could not be read: no way to the eu shops is set")]);
        // The way's budget is used up: busy, at once and for everyone, and the page of a
        // perfume that has none yet is not even looked for
        for urgency in [Urgency::Waiting, Urgency::Background] {
            let failed = load_offers(&row(id), US, urgency).await.unwrap_err();
            assert!(failed.is_source_busy(), "{failed:?}");
        }
        assert_eq!(world.urls(), [] as [String; 0]);
        assert_eq!(held(id, US), None);
        assert_eq!(logger::captured_at(Level::Warn), [] as [String; 0]);
        // With budget the page is looked for first (a search at the first source), and with
        // none found "no shop offers it" is stored without an offers page being asked for
        world.db.run("DELETE FROM upstream_requests", ()).unwrap();
        assert_eq!(load_offers(&row(id), US, Urgency::Waiting).await, Ok(()));
        assert!(!world.urls().is_empty());
        assert_eq!(world.offers_asked().len(), 0);
        assert_eq!(held(id, US).unwrap().offers, Some(Vec::new()));
    });
}

/// The budget is checked when the reading is asked for, not when it is first waited for:
/// what is refused has taken no place in the source's line, and what is begun has.
#[test]
fn a_reading_is_begun_when_it_is_asked_for_not_when_it_is_first_waited_for() {
    rt::run_paused(async {
        let world = two_markets();
        let (first, second) = (entry("Begun First"), entry("Begun Second"));
        world.page(EU, "Dior/Begun First", offers_page(&[]));
        world.page(EU, "Dior/Begun Second", offers_page(&[]));
        // One request is left on the way for a caller who waits
        world.spent("first-eu", 3);
        let reading = load_offers(&row(first), EU, Urgency::Waiting);
        // The first reading has spent it, though nobody has waited for it yet
        let refused = load_offers(&row(second), EU, Urgency::Waiting);
        assert!(refused.await.unwrap_err().is_source_busy());
        assert_eq!(reading.await, Ok(()));
        assert_eq!(world.of(EU), ["Dior/Begun First"]);
    });
}

/// The share of a way's requests kept for callers who wait is not spent on background work.
#[test]
fn background_work_is_refused_where_a_waiting_caller_is_still_served() {
    rt::run_paused(async {
        let world = two_markets();
        let id = entry("Shares");
        world.page(EU, "Dior/Shares", offers_page(&[]));
        world.spent("first-eu", 3);
        assert!(load_offers(&row(id), EU, Urgency::Background).await.unwrap_err().is_source_busy());
        assert_eq!(world.of(EU), [] as [String; 0]);
        assert_eq!(load_offers(&row(id), EU, Urgency::Waiting).await, Ok(()));
        assert_eq!(world.of(EU), ["Dior/Shares"]);
    });
}

/// Perfume pages rest after fake ones: this server's own market is then not read, checked
/// after the way's budget and before the perfume's page is looked for; a way through
/// another country leaves from another address and is read.
#[test]
fn a_reading_from_here_waits_while_perfume_pages_rest_before_its_page_is_looked_for() {
    rt::run_paused(async {
        let world = two_markets();
        stored_perfume_stand_in(|_| Some(StoredPerfume { perfume: Perfume::default(), age_seconds: 0.0 }));
        second_detail_stand_in(|_, _| Ok(None));
        let marked = catalog::upsert_item(&ListingItem {
            path: Some("Dior/Resting".to_owned()),
            media_key: Some("cc33d1".to_owned()),
            image: Some("perfumes/cc/cc33d1_resting-dior_1200.jpg".to_owned()),
            name: "Resting".to_owned(),
            brand: "Dior".to_owned(),
            ..ListingItem::default()
        })
        .unwrap();
        world.perfume_page(
            "Dior/Resting",
            r#"<html><h1 class="p_name_h1" itemprop="name">Resting</h1><img class="p-main-img" itemprop="image" src="https://media.parfumo.com/perfumes/0d/0d9e6c-ippi-patchouli-carrement-belle_1200.jpg"></html>"#,
        );
        assert_eq!(detail(marked, "https://h").await.unwrap_err().status(), Some(503));
        world.forget_asked();
        let id = unplaced("Rests Unplaced");
        assert!(load_offers(&row(id), US, Urgency::Waiting).await.unwrap_err().is_source_busy());
        assert_eq!(world.urls(), [] as [String; 0]);
        // The rest is two minutes, in whole seconds rounded up, and only this server's own market's
        let rest = resting_for(US).unwrap();
        assert!((119..=120).contains(&rest), "{rest}");
        assert_eq!(resting_for(EU), Ok(0));
        assert_eq!(price_markets().unwrap().into_iter().collect::<Vec<_>>(), [(EU, MarketState::Open), (US, MarketState::Resting)]);
        // Through the EU the perfume's page is looked for
        drop(load_offers(&row(id), EU, Urgency::Waiting).await);
        assert!(!world.urls().is_empty());
    });
}

/// However many ask at once, a perfume's offers in a market are read once; another
/// market's, and another perfume's, are readings of their own.
#[test]
fn one_reading_per_perfume_and_market_however_many_ask_at_once() {
    rt::run_paused(async {
        let world = two_markets();
        let (id, other) = (entry("Shared"), entry("Shared Other"));
        world.page(EU, "Dior/Shared", offers_page(&[]));
        world.page(US, "Dior/Shared", offered("Shared"));
        world.page(EU, "Dior/Shared Other", offers_page(&[]));
        let held_back = world.hold_back("/Perfumes/Dior/Shared");
        let reading = load_offers(&row(id), EU, Urgency::Waiting);
        // Whoever comes while it is read joins it, whatever they come for
        assert!(load_offers(&row(id), EU, Urgency::Background).same(&reading));
        assert!(load_offers(&row(id), EU, Urgency::Waiting).same(&reading));
        assert_eq!(offers_being_read(), 1);
        // ...and so does a caller of `prices`, and the queue's own reading behind a shelf
        let waiting = rt::Promise::new(async move { price(id, in_currency("EUR")).await.complete });
        drop(prices_of(&[item(id)], Some("EUR"), None).await.unwrap());
        rt::settle().await;
        assert_eq!(offers_being_read(), 1);
        // Another market's and another perfume's are not the same reading
        let abroad = load_offers(&row(id), US, Urgency::Waiting);
        let another = load_offers(&row(other), EU, Urgency::Waiting);
        assert!(!abroad.same(&reading) && !another.same(&reading));
        assert_eq!(offers_being_read(), 3);
        rt::settle().await;
        assert_eq!(world.offers_asked().len(), 0);
        held_back.let_go();
        assert_eq!((reading.clone().await, abroad.await, another.await), (Ok(()), Ok(()), Ok(())));
        assert!(waiting.await);
        rt::settle().await;
        // One request for each reading, however many waited
        assert_eq!(world.of(EU), ["Dior/Shared", "Dior/Shared Other"]);
        assert_eq!(world.of(US), ["Dior/Shared"]);
        assert_eq!(offers_being_read(), 0);
        // Once it has ended, the next one asked for is a reading of its own
        assert!(!load_offers(&row(id), EU, Urgency::Waiting).same(&reading));
    });
}

/// The map of readings under way holds a reading for as long as it is made, and no longer,
/// however it ends.
#[test]
fn a_reading_is_under_way_only_until_it_ends_however_it_ends() {
    rt::run_paused(async {
        let world = two_markets();
        logger::capture();
        let ended = |reading: rt::Promise<Result<()>>| async move {
            assert_eq!(offers_being_read(), 1);
            let ended = reading.await;
            assert_eq!(offers_being_read(), 0);
            ended
        };
        // Read and stored
        let read = entry("Ends Read");
        world.page(EU, "Dior/Ends Read", offers_page(&[]));
        assert_eq!(ended(load_offers(&row(read), EU, Urgency::Waiting)).await, Ok(()));
        // The page failed: remembered, and the reading itself does not fail
        let failed = entry("Ends Failed");
        world.page(EU, "Dior/Ends Failed", Answer::Status(500, "error"));
        assert_eq!(ended(load_offers(&row(failed), EU, Urgency::Waiting)).await, Ok(()));
        assert_eq!(held(failed, EU).unwrap().failures, 1);
        // The way failed: busy, nothing remembered
        let way = entry("Ends Way");
        world.page(EU, "Dior/Ends Way", Error::way("request failed: curl: (7) Failed to connect"));
        assert!(ended(load_offers(&row(way), EU, Urgency::Waiting)).await.unwrap_err().is_source_busy());
        assert_eq!(held(way, EU), None);
        // Refused before anything was asked (the way rests now)
        let refused = entry("Ends Refused");
        assert!(ended(load_offers(&row(refused), EU, Urgency::Waiting)).await.unwrap_err().is_source_busy());
        // The store cannot be written when the offers are to be kept
        let locked = entry("Ends Locked");
        world.page(US, "Dior/Ends Locked", offered("Ends Locked"));
        database::fail_when(|sql| sql.contains("market_offers").then(database::busy));
        assert!(ended(load_offers(&row(locked), US, Urgency::Waiting)).await.unwrap_err().is_database_busy());
        // ...nor when the failure of another reading is to be remembered
        let unkept = entry("Ends Unkept");
        world.page(US, "Dior/Ends Unkept", SOMETHING_ELSE);
        assert!(ended(load_offers(&row(unkept), US, Urgency::Waiting)).await.unwrap_err().is_database_busy());
        database::fail_never();
        assert_eq!(held(locked, US), None);
        assert_eq!(held(unkept, US), None);
    });
}

/// A reading that ends by a panic (a fault of the service) is no longer under way either:
/// the next request for the perfume's offers starts a reading of its own.
#[test]
fn a_reading_that_panics_is_no_longer_under_way() {
    rt::run_paused(async {
        let world = two_markets();
        let id = entry("Ends Badly");
        world.page(US, "Dior/Ends Badly", offered("Ends Badly"));
        database::fail_when(|sql| {
            if sql.contains("INSERT INTO market_offers") || sql.contains("UPDATE market_offers") { panic!("a fault while the offers are stored") } else { None }
        });
        let reading = load_offers(&row(id), US, Urgency::Waiting);
        assert_eq!(offers_being_read(), 1);
        rt::settle().await;
        // It has ended, without a result: whoever waited for it is told of the fault
        assert!(reading.is_settled());
        assert_eq!(reading.peek(), None);
        assert_eq!(offers_being_read(), 0);
        database::fail_never();
        assert_eq!(load_offers(&row(id), US, Urgency::Waiting).await, Ok(()));
        assert_eq!(held(id, US).unwrap().offers.unwrap().len(), 3);
        assert_eq!(offers_being_read(), 0);
    });
}

/// What a market's rest is made of: a whole number of seconds, rounded up, never negative.
#[test]
fn a_markets_rest_is_the_ways_pause_in_whole_seconds() {
    rt::run_paused(async {
        let world = two_markets();
        assert_eq!((resting_for(EU), resting_for(US)), (Ok(0), Ok(0)));
        // A pause that is over is no rest
        world.db.run("INSERT INTO upstream_state (key, value) VALUES ('first-eu:paused_until', ?)", [(clock::now_ms() - 5000).to_string()]).unwrap();
        assert_eq!(resting_for(EU), Ok(0));
        world.db.run("UPDATE upstream_state SET value = ? WHERE key = 'first-eu:paused_until'", [(clock::now_ms() + 90_001).to_string()]).unwrap();
        assert_eq!(resting_for(EU), Ok(91));
        assert_eq!(resting_for(US), Ok(0));
        assert_eq!(price_markets().unwrap().into_iter().collect::<Vec<_>>(), [(EU, MarketState::Resting), (US, MarketState::Open)]);
    });
}

/// Without a way to a market there is nothing to say of it, and nothing to ask.
#[test]
fn a_market_without_a_way_is_not_among_the_markets() {
    let _world = world();
    assert_eq!(open_markets(), [US]);
    assert_eq!(price_markets().unwrap().into_iter().collect::<Vec<_>>(), [(US, MarketState::Open)]);
    assert_eq!(resting_for(EU).unwrap_err().message(), "no way to the eu shops is set");
}

/// The offers of before there were markets are taken over once, with a line in the log
/// when there were any, and without the other products among them.
#[test]
fn old_offers_are_taken_over_once_and_said_so() {
    let world = world();
    let id = entry("Taken");
    logger::capture();
    take_over_old_offers().unwrap();
    assert_eq!(logger::captured(), []);
    world.db.exec("DELETE FROM migrations").unwrap();
    let old = json!([
        { "shop": "sephora.com", "ml": 100, "price": 135, "currency": "USD", "link": "https://www.sephora.com/dior-taken-eau-de-toilette" },
        { "shop": "jomashop.com", "ml": 100, "price": 60, "currency": "USD", "link": "https://www.jomashop.com/dior-taken-edt-tester" },
    ]);
    world.db.run("INSERT INTO price_offers (id, offers, fetched_at) VALUES (?, ?, ?)", (id, old.to_string(), now() - 3600)).unwrap();
    take_over_old_offers().unwrap();
    assert_eq!(logger::captured(), [(Level::Info, "Shop prices of 1 perfumes, stored before there were markets, are now the us market's".to_owned())]);
    let taken = held(id, US).unwrap().offers.unwrap();
    assert_eq!(taken.iter().map(|offer| offer.shop.as_str()).collect::<Vec<_>>(), ["sephora.com"]);
    take_over_old_offers().unwrap();
    assert_eq!(logger::captured(), []);
}

/// What the queue does with a reading: none for a perfume the catalog no longer has, none
/// for offers read meanwhile, and what cannot be read now stays queued.
#[test]
fn a_queued_reading_is_made_only_while_it_is_still_needed() {
    rt::run_paused(async {
        let world = two_markets();
        let (gone, read, busy) = (entry("Queued Gone"), entry("Queued Read"), entry("Queued Busy"));
        world.page(EU, "Dior/Queued Read", offers_page(&[]));
        price(read, in_currency("EUR")).await;
        world.forget_asked();
        world.db.run("DELETE FROM catalog WHERE id = ?", [gone]).unwrap();
        world.spent("first-eu", 4);
        for id in [gone, read, busy] {
            offer_queue().add(id, EU);
        }
        offer_queue().idle().await;
        // Only the one that is still to be read waits, for the way's budget
        assert_eq!(offers_queued(), 1);
        assert_eq!(world.urls(), [] as [String; 0]);
        assert_eq!(offers_being_read(), 0);
    });
}
