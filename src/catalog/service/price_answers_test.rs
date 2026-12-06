//! What a perfume costs, as it is answered. From Jest: `tests/catalog/markets.test.ts`, each
//! test under its name there, in a module named as its `describe`. After them, what Jest
//! did not ask.

use std::cell::Cell;
use std::rc::Rc;

use serde_json::json;

use super::super::details::{detail, stored_perfume_stand_in};
use super::super::offers::world::*;
use super::super::offers::{MarketState, price_markets, take_over_old_offers};
use super::super::web_search::price_search;
use super::*;
use crate::catalog::source::ListingItem;
use crate::database::{self, StoredPerfume};
use crate::logger::{self, Level};
use crate::types::{Gender, Perfume};
use crate::{clock, rt};

// ---------- tests/catalog/markets.test.ts ----------

/// A way to the EU's shops is set: the offers of both markets can be read. A dollar is
/// 1/1.25 euros and a leu 1/5
fn world() -> World {
    World::with_eu(&rates_file(&[("USD", "1.2500"), ("RON", "5.0000")]))
}

fn offer(shop: &str, price: &str, size: &str, product: &str, sign: &str) -> String {
    offer_through("https://www.awin1.com/cread.php?awinmid=1&url=", shop, price, size, product, sign)
}

fn offers_page(offers: &[String]) -> String {
    offers_page_of("X by Dior Preise", offers, "")
}

fn product(name: &str) -> String {
    format!("dior-{}-eau-de-toilette", name.to_lowercase().replace(' ', "-"))
}

/// German shops: 100 ml at 96 and 102.99, 60 ml at 67.99
fn eu_shops(name: &str) -> String {
    let product = product(name);
    offers_page(&[
        offer("douglas.de", "96.00", "100 ml", &product, "€"),
        offer("flaconi.de", "102.99", "100 ml", &product, "€"),
        offer("douglas.de", "67.99", "60 ml", &product, "€"),
    ])
}

/// US shops: 100 ml at 135 and 120.50, 30 ml at 75
fn us_shops(name: &str) -> String {
    let product = product(name);
    offers_page(&[
        offer("sephora.com", "135.00", "100 ml", &product, "$"),
        offer("jomashop.com", "120.50", "3.4 oz", &product, "$"),
        offer("macys.com", "75.00", "1 oz", &product, "$"),
    ])
}

fn markets() -> Vec<(Market, MarketState)> {
    price_markets().unwrap().into_iter().collect()
}

const BOTH_OPEN: [(Market, MarketState); 2] = [(EU, MarketState::Open), (US, MarketState::Open)];

/// `await service.pricesOf(items, currency, market)`
async fn shelf_prices(items: &[ShelfItem], currency: &str) -> Vec<ShelfPrices> {
    prices_of(items, Some(currency), None).await.unwrap()
}

const NONE: [String; 0] = [];

mod a_price_asked_for_in_euros {
    use super::*;

    #[test]
    fn is_what_the_eus_shops_ask_read_through_the_way_there_and_the_us_shops_are_not_asked() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Sauvage");
            world.page(EU, "Dior/Sauvage", eu_shops("Sauvage"));
            world.page(US, "Dior/Sauvage", us_shops("Sauvage"));
            let first = price(id, in_currency("EUR")).await;
            assert_matches(
                &told(&first),
                json!({
                    "complete": true,
                    "prices": { "id": id, "currency": "EUR", "market": "eu", "listed": true, "estimate": { "ml": 100, "price": 99.5, "basis": "shops", "low": 96, "high": 102.99, "shops": 2 }, "sizes": [{ "ml": 60 }, { "ml": 100 }] },
                }),
            );
            // Euro prices of euro shops: nothing was converted
            assert_eq!(first.prices.rate_day, None);
            assert_eq!(world.of(EU), ["Dior/Sauvage"]);
            assert_eq!(world.of(US), NONE);
            // Stored: asked of nobody again
            assert_matches(&price(id, PriceOptions { ml: Some(60.0), ..in_currency("EUR") }).await.prices.estimate, json!({ "ml": 60, "price": 67.99 }));
            assert_eq!(world.offers_asked().len(), 1);
            assert_eq!(held(id, US), None);
        });
    }

    #[test]
    fn is_what_the_us_shops_ask_converted_when_no_eu_shop_lists_the_perfume() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Overseas");
            world.page(EU, "Dior/Overseas", offers_page(&[]));
            world.page(US, "Dior/Overseas", us_shops("Overseas"));
            let found = price(id, in_currency("EUR")).await;
            // 127.75 USD at 1.25 USD to the euro
            assert_matches(
                &told(&found),
                json!({ "complete": true, "prices": { "currency": "EUR", "market": "us", "rateDay": "2026-12-01", "estimate": { "ml": 100, "price": 102.2, "shops": 2 } } }),
            );
            assert_eq!(world.offers_asked(), [(EU, "Dior/Overseas".to_owned()), (US, "Dior/Overseas".to_owned())]);
            // Both are stored, the EU's as "no shop offers it"
            assert_eq!(held(id, EU).unwrap().offers, Some(Vec::new()));
            price(id, in_currency("EUR")).await;
            assert_eq!(world.offers_asked().len(), 2);
        });
    }

    #[test]
    fn is_the_us_shops_when_the_eus_list_it_without_a_price_for_the_size_only_samples_there() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Samples");
            world.page(EU, "Dior/Samples", offers_page(&[offer("douglas.de", "4.00", "2 ml", &product("Samples"), "€")]));
            world.page(US, "Dior/Samples", us_shops("Samples"));
            assert_matches(&price(id, in_currency("EUR")).await.prices, json!({ "market": "us", "estimate": { "ml": 100 } }));
            // The sample itself is priced by the shops that list it
            assert_matches(
                &price(id, PriceOptions { ml: Some(2.0), ..in_currency("EUR") }).await.prices,
                json!({ "market": "eu", "estimate": { "ml": 2, "price": 4, "basis": "shops" } }),
            );
        });
    }

    #[test]
    fn is_the_eu_shops_list_without_a_price_when_it_is_all_there_is() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Only Samples");
            world.page(EU, "Dior/Only Samples", offers_page(&[offer("douglas.de", "4.00", "2 ml", &product("Only Samples"), "€")]));
            world.page(US, "Dior/Only Samples", offers_page(&[]));
            assert_matches(&price(id, in_currency("EUR")).await.prices, json!({ "market": "eu", "estimate": null, "sizes": [{ "ml": 2 }] }));
        });
    }

    #[test]
    fn is_the_us_shops_list_when_the_eus_shops_list_nothing_and_the_uss_only_a_sample() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Sample Overseas");
            world.page(EU, "Dior/Sample Overseas", offers_page(&[]));
            world.page(US, "Dior/Sample Overseas", offers_page(&[offer("microperfumes.com", "6.00", "2 ml", &product("Sample Overseas"), "$")]));
            assert_matches(&price(id, in_currency("EUR")).await.prices, json!({ "market": "us", "estimate": null, "sizes": [{ "ml": 2, "price": 4.8 }] }));
        });
    }

    #[test]
    fn is_not_known_when_neither_market_lists_it() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Nowhere");
            world.page(EU, "Dior/Nowhere", offers_page(&[]));
            world.page(US, "Dior/Nowhere", offers_page(&[]));
            assert_eq!(
                told(&price(id, in_currency("EUR")).await),
                json!({ "complete": true, "prices": { "id": id, "currency": "EUR", "estimate": null, "sizes": [], "offers": [] } })
            );
            assert_eq!(world.offers_asked().len(), 2);
            // Without a key for it there is no search of the web: "no price" is final at once, and nothing waits
            assert_eq!(price_search(), Ok(None));
            assert_eq!(offers_queued(), 0);
        });
    }

    #[test]
    fn says_how_the_prices_were_found_on_a_shop_list() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Found On A List");
            world.page(EU, "Dior/Found On A List", eu_shops("Found On A List"));
            assert_matches(&price(id, in_currency("EUR")).await.prices, json!({ "market": "eu", "via": "list" }));
        });
    }
}

mod an_answer_that_needs_a_rate_there_is_none_for {
    use super::*;

    #[test]
    fn is_not_no_price_with_no_currency_named_it_is_not_final_and_with_one_named_the_caller_is_told() {
        rt::run_paused(async {
            let world = world();
            let id = entry("No Rates");
            world.page(EU, "Dior/No Rates", eu_shops("No Rates"));
            world.page(US, "Dior/No Rates", offers_page(&[]));
            world.bank_answers(500);
            // Dollars are the answer's currency, the EU's shops have the price, and there is no rate
            assert_matches(&told(&price(id, plain()).await), json!({ "complete": false, "prices": { "market": "eu", "currency": "USD", "estimate": null } }));
            assert_eq!(refused(id, in_currency("USD")).await.status(), Some(503));
            // In the shops' own currency nothing has to be converted
            assert_matches(&told(&price(id, in_currency("EUR")).await), json!({ "complete": true, "prices": { "estimate": { "price": 99.5 } } }));
        });
    }
}

mod which_market_is_asked_first {
    use super::*;

    #[test]
    fn the_us_shops_for_dollars_and_the_eus_are_then_not_asked() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Dollars");
            world.page(EU, "Dior/Dollars", eu_shops("Dollars"));
            world.page(US, "Dior/Dollars", us_shops("Dollars"));
            assert_matches(&price(id, in_currency("USD")).await.prices, json!({ "currency": "USD", "market": "us", "estimate": { "price": 127.75 } }));
            assert_eq!(world.of(EU), NONE);
        });
    }

    #[test]
    fn the_eus_for_any_other_currency_with_none_named_the_us_shops_in_dollars_as_before() {
        rt::run_paused(async {
            let world = world();
            // Each shop's price is converted, then the middle taken: (96 + 102.99) / 2 * 5 lei
            let id = entry("Lei");
            world.page(EU, "Dior/Lei", eu_shops("Lei"));
            assert_matches(
                &price(id, in_currency("RON")).await.prices,
                json!({ "currency": "RON", "market": "eu", "rateDay": "2026-12-01", "estimate": { "price": 497.48 } }),
            );
            assert_eq!(world.of(US), NONE);
            world.page(US, "Dior/Lei", us_shops("Lei"));
            assert_matches(&price(id, plain()).await.prices, json!({ "currency": "USD", "market": "us", "estimate": { "price": 127.75 } }));
            assert_eq!(world.of(EU).len(), 1);
            // ...and in dollars also when only the EU's shops have it: a caller that never named a currency reads dollars
            let eu_only = entry("Lei EU");
            world.page(EU, "Dior/Lei EU", eu_shops("Lei EU"));
            world.page(US, "Dior/Lei EU", offers_page(&[]));
            assert_matches(
                &price(eu_only, plain()).await.prices,
                json!({ "currency": "USD", "market": "eu", "rateDay": "2026-12-01", "estimate": { "price": 124.37 } }),
            );
            // Nothing known: no currency either
            let nowhere = entry("Lei Nowhere");
            world.page(EU, "Dior/Lei Nowhere", offers_page(&[]));
            world.page(US, "Dior/Lei Nowhere", offers_page(&[]));
            assert_eq!(json!(price(nowhere, plain()).await.prices), json!({ "id": nowhere, "currency": null, "estimate": null, "sizes": [], "offers": [] }));
        });
    }

    #[test]
    fn the_one_asked_for_by_name_whatever_the_currency() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Named");
            world.page(EU, "Dior/Named", eu_shops("Named"));
            world.page(US, "Dior/Named", us_shops("Named"));
            assert_matches(&price(id, from_market("EUR", US)).await.prices, json!({ "currency": "EUR", "market": "us", "estimate": { "price": 102.2 } }));
            assert_eq!(world.of(EU), NONE);
            assert_matches(&price(id, from_market("USD", EU)).await.prices, json!({ "currency": "USD", "market": "eu", "estimate": { "price": 124.37 } }));
        });
    }
}

mod a_market_that_cannot_be_read {
    use super::*;

    #[test]
    fn is_not_answered_with_another_markets_shops_under_its_name_such_a_page_is_not_kept_and_the_answer_is_not_final() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Misrouted");
            // Asked through the EU, answered as if from here: US shops in dollars
            world.page(EU, "Dior/Misrouted", us_shops("Misrouted"));
            world.page(US, "Dior/Misrouted", us_shops("Misrouted"));
            let answer = price(id, in_currency("EUR")).await;
            assert_matches(&told(&answer), json!({ "complete": false, "prices": { "estimate": null } }));
            assert!(answer.retry_after.unwrap() > 6 * 3600 - 10);
            let stored = held(id, EU).unwrap();
            assert_eq!((stored.offers, stored.failures), (None, 1));
            // ...and neither asked for again at once, nor replaced by the US shops' price
            price(id, in_currency("EUR")).await;
            assert_eq!(world.of(EU).len(), 1);
            assert_eq!(world.of(US), NONE);
        });
    }

    #[test]
    fn when_the_source_fails_on_its_page_not_final_to_be_asked_again_in_six_hours_after_three_failures_running_the_other_market_answers_for_good() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Page Error");
            let failed = || Answer::Status(500, "error");
            world.pages(EU, "Dior/Page Error", [failed(), failed(), failed(), eu_shops("Page Error").into()]);
            world.page(US, "Dior/Page Error", us_shops("Page Error"));
            let later = || world.db.run("UPDATE market_offers SET tried_at = ? WHERE id = ? AND market = 'eu'", (now() - 7 * 3600, id)).unwrap();
            let first = price(id, in_currency("EUR")).await;
            assert_matches(&told(&first), json!({ "complete": false, "prices": { "estimate": null } }));
            assert!(first.retry_after.unwrap() > 6 * 3600 - 10);
            assert!(first.retry_after.unwrap() <= 6 * 3600);
            // The US shops' price would be kept by an app as the bottle's price: they are not asked in the EU's place
            assert_eq!(world.of(US), NONE);
            price(id, in_currency("EUR")).await;
            assert_eq!(world.offers_asked().len(), 1);
            later();
            assert_matches(&told(&price(id, in_currency("EUR")).await), json!({ "complete": false }));
            later();
            // The third failure running: the EU's page is passed over, and the US shops' price is the answer
            assert_matches(
                &told(&price(id, in_currency("EUR")).await),
                json!({ "complete": true, "prices": { "market": "us", "estimate": { "price": 102.2 } } }),
            );
            assert_eq!(world.of(EU).len(), 3);
            // ...until the EU's page can be read again
            later();
            assert_matches(
                &told(&price(id, in_currency("EUR")).await),
                json!({ "complete": true, "prices": { "market": "eu", "estimate": { "price": 99.5 } } }),
            );
        });
    }

    #[test]
    fn what_is_stored_of_the_other_market_answers_meanwhile_marked_as_not_final() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Interim");
            world.page(US, "Dior/Interim", us_shops("Interim"));
            price(id, in_currency("USD")).await;
            world.page(EU, "Dior/Interim", Answer::Status(500, "error"));
            let interim = price(id, in_currency("EUR")).await;
            assert_matches(&told(&interim), json!({ "complete": false, "prices": { "market": "us", "currency": "EUR", "estimate": { "price": 102.2 } } }));
            assert!(interim.retry_after.unwrap() > 6 * 3600 - 10);
            // On a shelf the same: a price to show for now, and `pending`
            assert_matches(&shelf_prices(&[item(id)], "EUR").await[0], json!({ "market": "us", "pending": true, "estimate": { "price": 102.2 } }));
        });
    }

    #[test]
    fn the_eus_shops_list_nothing_is_believed_for_a_week_then_they_are_asked_again_before_the_us_shops_price_is_final() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Listed Later");
            world.pages(EU, "Dior/Listed Later", [offers_page(&[]).into(), eu_shops("Listed Later").into()]);
            world.page(US, "Dior/Listed Later", us_shops("Listed Later"));
            assert_matches(&told(&price(id, in_currency("EUR")).await), json!({ "complete": true, "prices": { "market": "us" } }));
            world.db.run("UPDATE market_offers SET fetched_at = ? WHERE id = ? AND market = 'eu'", (now() - 8 * 86400, id)).unwrap();
            // A shelf is not told the old answer as final while the EU's shops are read again
            assert_matches(&shelf_prices(&[item(id)], "EUR").await[0], json!({ "market": "us", "pending": true }));
            until(|| held(id, EU).unwrap().fresh).await;
            assert_matches(
                &told(&price(id, in_currency("EUR")).await),
                json!({ "complete": true, "prices": { "market": "eu", "estimate": { "price": 99.5 } } }),
            );
            assert_eq!(world.of(EU).len(), 2);
        });
    }

    #[test]
    fn with_the_way_to_it_down_the_answer_is_not_final_nothing_is_marked_as_failed_and_it_is_read_once_the_way_is_back() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Proxy Down");
            world.pages(
                EU,
                "Dior/Proxy Down",
                [Error::way("request failed: curl: (7) Failed to connect to 100.64.0.9 port 8888").into(), eu_shops("Proxy Down").into()],
            );
            world.page(US, "Dior/Proxy Down", us_shops("Proxy Down"));
            assert_matches(&told(&price(id, in_currency("EUR")).await), json!({ "complete": false, "prices": { "estimate": null } }));
            // The page was not at fault: it is not put off for six hours, and the US shops are not asked in its place
            assert_eq!(held(id, EU), None);
            assert_eq!(world.of(US), NONE);
            // The way rests for a moment: nothing is sent on it
            assert_matches(&told(&price(id, in_currency("EUR")).await), json!({ "complete": false }));
            assert_eq!(world.of(EU).len(), 1);
            // Back: read, and answered from the EU's shops
            world.db.run("UPDATE upstream_state SET value = '0' WHERE key = 'first-eu:paused_until'", ()).unwrap();
            assert_matches(
                &told(&price(id, in_currency("EUR")).await),
                json!({ "complete": true, "prices": { "market": "eu", "estimate": { "price": 99.5 } } }),
            );
        });
    }

    #[test]
    fn refusing_the_way_to_it_rests_that_way_only_the_answer_is_not_final_and_the_other_market_is_not_read_for_it_meanwhile() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Refused");
            world.page(EU, "Dior/Refused", Answer::Status(403, ""));
            world.page(US, "Dior/Refused", us_shops("Refused"));
            assert_matches(&told(&price(id, in_currency("EUR")).await), json!({ "complete": false, "prices": { "estimate": null } }));
            assert_eq!(world.offers_asked(), [(EU, "Dior/Refused".to_owned())]);
            // The way is resting: nothing is asked through it, and still not of the US shops
            assert_matches(&told(&price(id, in_currency("EUR")).await), json!({ "complete": false }));
            assert_eq!(world.offers_asked().len(), 1);
            // This server's own requests are not resting: a price in dollars is read and answered
            assert_matches(
                &told(&price(id, in_currency("USD")).await),
                json!({ "complete": true, "prices": { "market": "us", "estimate": { "price": 127.75 } } }),
            );
            // What is now stored of the US shops answers the euro price meanwhile, marked as not final
            assert_matches(
                &told(&price(id, in_currency("EUR")).await),
                json!({ "complete": false, "prices": { "market": "us", "estimate": { "price": 102.2 } } }),
            );
            assert_eq!(world.of(EU).len(), 1);
        });
    }
}

mod while_this_servers_own_requests_rest_after_a_fake_page {
    use super::*;

    #[test]
    fn the_eus_shops_are_still_read_for_a_perfume_whose_page_is_known_the_us_shops_wait() {
        rt::run_paused(async {
            let world = world();
            // (The Jest tests' database answered every address with details stored and fresh)
            stored_perfume_stand_in(|_| Some(StoredPerfume { perfume: Perfume::default(), age_seconds: 0.0 }));
            // A perfume page answered twice with another perfume's photo: this server's address is marked
            let marked = catalog::upsert_item(&ListingItem {
                path: Some("Creed/fakepage".to_owned()),
                media_key: Some("aa11b1".to_owned()),
                image: Some("perfumes/aa/aa11b1_fakepage-creed_1200.jpg".to_owned()),
                name: "fakepage".to_owned(),
                brand: "Creed".to_owned(),
                year: Some(2010),
                gender: Some(Gender::Male),
                rating: Some(8.4),
                votes: Some(8903),
                ..ListingItem::default()
            })
            .unwrap();
            world.perfume_page(
                "Creed/fakepage",
                r#"<html><head><title>Aventus by Creed</title></head><body><div itemscope itemtype="https://schema.org/Product">
      <h1 class="p_name_h1" itemprop="name">Aventus <span itemprop="brand"><span itemprop="name">Creed</span></span></h1>
      <a class="p_img"><img class="p-main-img" itemprop="image" src="https://media.parfumo.com/perfumes/0d/0d9e6c-ippi-patchouli-essence-de-parfum-carrement-belle_1200.jpg?width=720&aspect_ratio=1:1"></a>
      </div></body></html>"#,
            );
            assert_eq!(detail(marked, "https://h").await.unwrap_err().status(), Some(503));
            let id = entry("Resting");
            world.page(EU, "Dior/Resting", eu_shops("Resting"));
            world.page(US, "Dior/Resting", us_shops("Resting"));
            // Through the EU the request leaves from another address
            assert_matches(
                &told(&price(id, in_currency("EUR")).await),
                json!({ "complete": true, "prices": { "market": "eu", "estimate": { "price": 99.5 } } }),
            );
            // From here nothing is asked: the dollar price is not final, and the EU shops' answers meanwhile
            let dollars = price(id, in_currency("USD")).await;
            assert_matches(&told(&dollars), json!({ "complete": false, "prices": { "market": "eu", "currency": "USD" } }));
            assert_eq!(world.of(US), NONE);
            // ...for the two minutes that this server's perfume pages rest, as the answer and /health say
            assert!(dollars.retry_after.unwrap() > 110);
            assert!(dollars.retry_after.unwrap() <= 120);
            assert_eq!(markets(), [(EU, MarketState::Open), (US, MarketState::Resting)]);
        });
    }
}

mod when_to_ask_again {
    use super::*;

    /// The EU's way has used up its minute
    fn busy(world: &World) {
        world.spent("first-eu", 4);
    }

    #[test]
    fn is_what_the_first_market_that_is_waited_for_says_soon_when_it_is_merely_busy_whatever_a_later_market_has_to_wait_for() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Busy First");
            world.page(EU, "Dior/Busy First", eu_shops("Busy First"));
            // The US shops' page failed a moment ago: six hours until it is tried again. The EU's way has used up its minute
            prices::store_unread(id, US, Via::List).unwrap();
            busy(&world);
            let answer = price(id, in_currency("EUR")).await;
            assert_matches(&told(&answer), json!({ "complete": false, "prices": { "estimate": null } }));
            assert_eq!(answer.retry_after, None);
            // ...and the reading that could not be made now waits to be made by itself: the caller need not ask again
            rt::sleep(20).await;
            assert_eq!(offers_queued(), 1);
            assert_eq!(world.of(EU), NONE);
        });
    }

    #[test]
    fn a_reading_that_could_not_be_made_while_the_caller_waited_is_made_by_itself_a_minute_on() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Busy Then Read");
            world.page(EU, "Dior/Busy Then Read", eu_shops("Busy Then Read"));
            busy(&world);
            assert_matches(&told(&price(id, in_currency("EUR")).await), json!({ "complete": false }));
            rt::advance(0).await;
            assert_eq!(world.of(EU), NONE);
            // A minute on the way's minute is over: the look that was set reads it
            rt::advance(61 * 1000).await;
            assert_eq!(world.of(EU), ["Dior/Busy Then Read"]);
            assert_eq!(held(id, EU).unwrap().offers.unwrap().len(), 3);
            assert_matches(
                &told(&price(id, in_currency("EUR")).await),
                json!({ "complete": true, "prices": { "market": "eu", "estimate": { "price": 99.5 } } }),
            );
        });
    }

    #[test]
    fn is_the_six_hours_of_a_failed_reading_when_that_is_what_is_waited_for_first_on_a_shelf_as_well() {
        rt::run_paused(async {
            let world = world();
            let (id, other) = (entry("Failed First"), entry("Failed First Other"));
            prices::store_unread(id, EU, Via::List).unwrap();
            assert!(price(id, in_currency("EUR")).await.retry_after.unwrap() > 6 * 3600 - 10);
            let on_shelf = |items: Vec<ShelfItem>| async move { shelf(&items, Some("EUR"), None).await.unwrap() };
            let alone = on_shelf(vec![item(id)]).await;
            assert!(alone.retry_after.unwrap() > 6 * 3600 - 10);
            // A perfume beside it whose answer is final changes nothing: only what is still to come counts
            let done = entry("Failed First Done");
            world.page(EU, "Dior/Failed First Done", eu_shops("Failed First Done"));
            assert_matches(&told(&price(done, in_currency("EUR")).await), json!({ "complete": true }));
            assert!(on_shelf(vec![item(done), item(id)]).await.retry_after.unwrap() > 6 * 3600 - 10);
            assert!(on_shelf(vec![item(id), item(done)]).await.retry_after.unwrap() > 6 * 3600 - 10);
            // With a perfume beside it that is merely being read, the shelf is worth asking for again soon
            world.page(EU, "Dior/Failed First Other", eu_shops("Failed First Other"));
            assert_eq!(on_shelf(vec![item(id), item(other)]).await.retry_after, None);
            // Nothing waited for: nothing to say
            until(|| offers_read(other, EU)).await;
            let read = on_shelf(vec![item(other)]).await;
            assert_eq!(read.retry_after, None);
            assert_matches(&told_shelf(&read), json!({ "prices": [{ "id": other, "market": "eu" }] }));
            assert_eq!(read.prices[0].pending, None);
        });
    }
}

mod prices_that_the_shops_no_longer_list {
    use super::*;

    /// A perfume the EU's shops listed a month ago and list no longer
    async fn delisted(world: &World, name: &str) -> (i64, i64) {
        let id = entry(name);
        world.pages(EU, &format!("Dior/{name}"), [eu_shops(name).into(), offers_page(&[]).into()]);
        price(id, in_currency("EUR")).await;
        let seen = now() - 30 * 86400;
        world.db.run("UPDATE market_offers SET seen_at = ?, fetched_at = ? WHERE id = ? AND market = 'eu'", (seen, seen, id)).unwrap();
        // Old: answered at once and read again behind the answer; the page now lists nothing
        price(id, in_currency("EUR")).await;
        until(|| !held(id, EU).unwrap().due).await;
        (id, seen)
    }

    #[test]
    fn stay_as_the_last_ones_seen_marked_so_when_no_other_market_lists_the_perfume_either() {
        rt::run_paused(async {
            let world = world();
            world.page(US, "Dior/Discontinued", offers_page(&[]));
            let (id, seen) = delisted(&world, "Discontinued").await;
            let after = price(id, in_currency("EUR")).await;
            assert_matches(
                &told(&after),
                json!({ "complete": true, "prices": { "market": "eu", "listed": false, "asOf": clock::iso(seen * 1000), "estimate": { "ml": 100, "price": 99.5 } } }),
            );
            // The other market was asked before the old prices were given as the answer
            assert_eq!(world.of(US), ["Dior/Discontinued"]);
        });
    }

    #[test]
    fn give_way_to_a_market_whose_shops_list_it_today() {
        rt::run_paused(async {
            let world = world();
            world.page(US, "Dior/Moved On", us_shops("Moved On"));
            let (id, _) = delisted(&world, "Moved On").await;
            assert_matches(
                &told(&price(id, in_currency("EUR")).await),
                json!({ "complete": true, "prices": { "market": "us", "listed": true, "estimate": { "ml": 100, "price": 102.2 } } }),
            );
        });
    }

    #[test]
    fn do_not_give_way_to_a_market_that_lists_it_today_without_a_price_for_the_size() {
        rt::run_paused(async {
            let world = world();
            world.page(US, "Dior/Samples Now", offers_page(&[offer("microperfumes.com", "6.00", "2 ml", &product("Samples Now"), "$")]));
            let (id, _) = delisted(&world, "Samples Now").await;
            assert_matches(
                &told(&price(id, in_currency("EUR")).await),
                json!({ "complete": true, "prices": { "market": "eu", "listed": false, "estimate": { "ml": 100, "price": 99.5 } } }),
            );
        });
    }

    #[test]
    fn are_not_final_while_the_other_market_is_still_to_be_read() {
        rt::run_paused(async {
            let world = world();
            world.page(US, "Dior/Unsure", us_shops("Unsure"));
            let (id, _) = delisted(&world, "Unsure").await;
            let on_shelf = shelf_prices(&[item(id)], "EUR").await.remove(0);
            assert_matches(&on_shelf, json!({ "market": "eu", "listed": false, "pending": true }));
            until(|| offers_read(id, US)).await;
            assert_matches(&shelf_prices(&[item(id)], "EUR").await[0], json!({ "market": "us", "listed": true }));
        });
    }
}

mod a_market_whose_way_stays_closed {
    use super::*;

    fn fail() -> Answer {
        Error::way("request failed: curl: (7) Failed to connect to 100.64.0.9 port 8888 after 2 ms: Could not connect to server").into()
    }

    /// Later: the way's rest is over, and the requests of before no longer count against its pace
    fn rest_over(world: &World) {
        world.db.run("UPDATE upstream_state SET value = '0' WHERE key = 'first-eu:paused_until'", ()).unwrap();
        world.db.run("DELETE FROM upstream_requests WHERE source = 'first-eu'", ()).unwrap();
    }

    #[test]
    fn never_makes_another_markets_price_final_however_long_the_answer_says_when_the_way_is_tried_again() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Outage");
            world.pages(EU, "Dior/Outage", (0..8).map(|_| fail()));
            world.page(US, "Dior/Outage", us_shops("Outage"));
            for minutes in [2.0, 4.0, 8.0, 16.0, 30.0, 30.0] {
                let answer = price(id, in_currency("EUR")).await;
                assert_matches(&told(&answer), json!({ "complete": false, "prices": { "estimate": null } }));
                assert_eq!((answer.retry_after.unwrap() as f64 / 60.0).round(), minutes);
                assert_eq!(markets(), [(EU, MarketState::Resting), (US, MarketState::Open)]);
                rest_over(&world);
            }
            assert_eq!(world.of(EU).len(), 6);
            assert_eq!(world.of(US), NONE);
            // The rest over, the way counts as open again: it is tried at the next reading
            assert_eq!(markets(), BOTH_OPEN);
        });
    }

    #[test]
    fn what_is_stored_of_it_answers_all_the_while_as_final() {
        rt::run_paused(async {
            let world = world();
            let (known, unread) = (entry("Outage Known"), entry("Outage Unread"));
            world.page(EU, "Dior/Outage Known", eu_shops("Outage Known"));
            price(known, in_currency("EUR")).await;
            world.page(EU, "Dior/Outage Unread", fail());
            assert_matches(&told(&price(unread, in_currency("EUR")).await), json!({ "complete": false }));
            assert_eq!(markets()[0], (EU, MarketState::Resting));
            assert_matches(
                &told(&price(known, in_currency("EUR")).await),
                json!({ "complete": true, "prices": { "market": "eu", "estimate": { "price": 99.5 } } }),
            );
            assert_matches(
                &shelf_prices(&[item(known), item(unread)], "EUR").await,
                json!([{ "id": known, "market": "eu", "estimate": { "price": 99.5 } }, { "id": unread, "pending": true }]),
            );
        });
    }

    #[test]
    fn is_taken_up_again_by_itself_what_was_asked_for_meanwhile_is_read_a_minute_after_the_way_is_back_with_nobody_asking_again() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Outage Recovers");
            world.pages(EU, "Dior/Outage Recovers", [fail(), eu_shops("Outage Recovers").into()]);
            assert_matches(&shelf_prices(&[item(id)], "EUR").await[0], json!({ "pending": true }));
            rt::advance(0).await;
            assert_eq!(world.of(EU).len(), 1);
            assert_eq!(held(id, EU), None);
            // Still resting: the look a minute on reads nothing
            rt::advance(60 * 1000).await;
            assert_eq!(world.of(EU).len(), 1);
            // Its rest over (two minutes after the failure): the next look reads what waits
            rt::advance(2 * 60 * 1000).await;
            assert_eq!(world.of(EU).len(), 2);
            let shops: Vec<String> = held(id, EU).unwrap().offers.unwrap().into_iter().map(|offer| offer.shop).collect();
            assert_eq!(shops, ["douglas.de", "flaconi.de", "douglas.de"]);
            assert_eq!(offers_queued(), 0);
            assert_eq!(markets(), BOTH_OPEN);
        });
    }

    #[test]
    fn a_page_that_takes_too_long_through_the_proxy_is_that_pages_failure_not_the_ways() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Slow Page");
            world.page(EU, "Dior/Slow Page", Error::new("request failed: curl: (28) Operation timed out after 25001 milliseconds with 0 bytes received"));
            let answer = price(id, in_currency("EUR")).await;
            assert_matches(&told(&answer), json!({ "complete": false }));
            // Counted against the page, to be tried again in six hours; the way is open for every other perfume
            let stored = held(id, EU).unwrap();
            assert_eq!((stored.offers, stored.failures), (None, 1));
            assert!(answer.retry_after.unwrap() > 6 * 3600 - 10);
            assert_eq!(markets(), BOTH_OPEN);
        });
    }

    #[test]
    fn a_way_that_cannot_be_asked_costs_no_request_from_here_a_perfumes_page_is_not_even_looked_for() {
        rt::run_paused(async {
            let world = world();
            let id = catalog::upsert_item(&ListingItem { name: "Unplaced".to_owned(), brand: "Dior".to_owned(), year: Some(2020), ..ListingItem::default() })
                .unwrap();
            world.page(EU, "Dior/Any", fail());
            price(entry("Any"), in_currency("EUR")).await;
            world.forget_asked();
            assert_matches(&told(&price(id, in_currency("EUR")).await), json!({ "complete": false }));
            assert_eq!(world.others(), NONE);
        });
    }
}

mod a_shelf {
    use super::*;

    /// How often the catalog was asked for a perfume by its id, from now on
    /// (`jest.spyOn(catalog, 'getById')`, which calls through)
    fn catalog_reads() -> Rc<Cell<usize>> {
        let reads = Rc::new(Cell::new(0));
        let counted = reads.clone();
        database::fail_when(move |sql| {
            if sql.contains("FROM catalog WHERE id = ?") {
                counted.set(counted.get() + 1);
            }
            None
        });
        reads
    }

    #[test]
    fn is_read_market_by_market_as_background_work_first_each_perfumes_eu_shops_then_the_us_shops_of_those_without() {
        rt::run_paused(async {
            let world = world();
            let (both, overseas, nowhere) = (entry("Shelf Both"), entry("Shelf Overseas"), entry("Shelf Nowhere"));
            world.page(EU, "Dior/Shelf Both", eu_shops("Shelf Both"));
            world.page(EU, "Dior/Shelf Overseas", offers_page(&[]));
            world.page(US, "Dior/Shelf Overseas", us_shops("Shelf Overseas"));
            world.page(EU, "Dior/Shelf Nowhere", offers_page(&[]));
            world.page(US, "Dior/Shelf Nowhere", offers_page(&[]));
            let items = [item(both), item_of(overseas, 30.0), item(nowhere)];
            // Nothing is waited for
            assert_matches(
                &shelf_prices(&items, "EUR").await,
                json!([{ "id": both, "pending": true }, { "id": overseas, "pending": true }, { "id": nowhere, "pending": true }]),
            );
            until(|| [both, overseas, nowhere].into_iter().all(|id| offers_read(id, EU))).await;
            assert_eq!(world.of(US), NONE);
            // The second look finds the EU's answers, and sends for the US shops of the two without
            let second = shelf_prices(&items, "EUR").await;
            assert_matches(
                &second,
                json!([{ "id": both, "market": "eu", "estimate": { "price": 99.5 } }, { "id": overseas, "pending": true }, { "id": nowhere, "pending": true }]),
            );
            assert_eq!(second[0].pending, None);
            until(|| [overseas, nowhere].into_iter().all(|id| offers_read(id, US))).await;
            let third = shelf_prices(&items, "EUR").await;
            assert_matches(
                &third,
                json!([{ "id": both, "market": "eu" }, { "id": overseas, "market": "us", "estimate": { "ml": 30, "price": 60 } }, { "id": nowhere, "estimate": null }]),
            );
            assert!(third.iter().all(|prices| prices.pending.is_none()));
            assert_eq!(world.of(EU).len(), 3);
            let mut abroad = world.of(US);
            abroad.sort();
            assert_eq!(abroad, ["Dior/Shelf Nowhere", "Dior/Shelf Overseas"]);
            // The US shops of the perfume the EU's shops list were never asked
            assert_eq!(held(both, US), None);
        });
    }

    #[test]
    fn is_asked_of_the_market_named_for_it_whatever_the_currency() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Shelf Named");
            world.page(EU, "Dior/Shelf Named", eu_shops("Shelf Named"));
            world.page(US, "Dior/Shelf Named", us_shops("Shelf Named"));
            prices_of(&[item(id)], Some("EUR"), Some(US)).await.unwrap();
            until(|| offers_read(id, US)).await;
            assert_matches(
                &prices_of(&[item(id)], Some("EUR"), Some(US)).await.unwrap()[0],
                json!({ "market": "us", "currency": "EUR", "estimate": { "price": 102.2 } }),
            );
            assert_eq!(world.of(EU), NONE);
        });
    }

    /// (The Jest test counted the timers of a minute that were set. From here a look shows
    /// by what it does when it comes: the queue asks the catalog for the perfume it is to
    /// read, once in each pass. Between two requests the test lets everything else run, as
    /// every `await` of the Jest test did: a request that is answered without waiting for
    /// anything gives nothing else a turn here.)
    #[test]
    fn asked_again_and_again_while_a_way_rests_sets_one_look_for_later_not_one_per_request() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Queue Timers");
            world.page(EU, "Dior/Queue Timers", Answer::Status(429, ""));
            shelf_prices(&[item(id)], "EUR").await;
            until(|| world.of(EU).len() == 1).await;
            offers_idle().await;
            let reads = catalog_reads();
            for _ in 0..20 {
                shelf_prices(&[item(id)], "EUR").await;
                rt::settle().await;
            }
            // Each request read the catalog for itself and started a pass, which found the way resting
            assert_eq!(reads.get(), 40);
            // ...and of all those passes one look is set: one pass is made a minute on, and it sets the next look
            rt::advance(60 * 1000).await;
            assert_eq!(reads.get(), 41);
            rt::advance(60 * 1000).await;
            assert_eq!(reads.get(), 42);
            assert_eq!(world.of(EU).len(), 1);
            assert_eq!(offers_queued(), 1);
        });
    }

    #[test]
    fn a_reading_queued_while_another_markets_is_being_read_is_read_as_soon_as_that_one_is_done_with_nobody_asking_again() {
        rt::run_paused(async {
            let world = world();
            let (dollar, euro) = (entry("Race Dollar"), entry("Race Euro"));
            world.page(US, "Dior/Race Dollar", us_shops("Race Dollar"));
            world.page(EU, "Dior/Race Euro", eu_shops("Race Euro"));
            // The US shops' page is slow: it answers only when let go
            let slow = world.hold_back("Race Dollar");
            shelf_prices(&[item(dollar)], "USD").await;
            rt::settle().await;
            // While that reading is under way, a euro shelf queues one of the EU's shops, which the pass has already been through
            shelf_prices(&[item(euro)], "EUR").await;
            rt::settle().await;
            assert_eq!(world.of(EU), NONE);
            assert_eq!(offers_queued(), 2);
            slow.let_go();
            until(|| offers_read(euro, EU)).await;
            assert_eq!(offers_queued(), 0);
            assert_eq!(held(dollar, US).unwrap().offers.unwrap().len(), 3);
        });
    }

    #[test]
    fn with_the_database_held_by_another_connection_a_pass_ends_at_its_first_reading_no_reading_after_it_waits_on_the_lock_too_nothing_is_marked_as_failed_and_a_minute_on_it_is_taken_up()
     {
        rt::run_paused(async {
            let world = world();
            // The exchange rates are there already: the only requests in this test are for offers
            prices::refresh_rates().await.unwrap();
            world.forget_asked();
            logger::capture();
            // The lock shows at a reading's first write: the request it is about to make is counted
            let (held_by_another, writes) = (Rc::new(Cell::new(true)), Rc::new(Cell::new(0)));
            let (locked, tried) = (held_by_another.clone(), writes.clone());
            database::fail_when(move |sql| {
                (locked.get() && sql.trim_start().starts_with("INSERT INTO upstream_requests")).then(|| {
                    tried.set(tried.get() + 1);
                    database::busy()
                })
            });
            let (one, two, dollar) = (entry("Locked One"), entry("Locked Two"), entry("Locked Dollar"));
            world.page(EU, "Dior/Locked One", eu_shops("Locked One"));
            world.page(EU, "Dior/Locked Two", eu_shops("Locked Two"));
            world.page(US, "Dior/Locked Dollar", us_shops("Locked Dollar"));
            shelf_prices(&[item(one), item(two)], "EUR").await;
            shelf_prices(&[item(dollar)], "USD").await;
            rt::advance(0).await;
            // One write was tried, of three readings in two markets; nothing was asked of the source
            assert_eq!(writes.get(), 1);
            assert_eq!(world.offers_asked(), []);
            assert_eq!(offers_queued(), 3);
            // Not a failure of the perfume it happened to: nothing is stored about it, and nothing is said
            assert_eq!(held(one, EU), None);
            assert_eq!(logger::captured_at(Level::Warn), NONE);
            // A minute on, still held: one more write is tried (one look was set, not one for each reading)
            rt::advance(60 * 1000).await;
            assert_eq!(writes.get(), 2);
            assert_eq!(offers_queued(), 3);
            held_by_another.set(false);
            rt::advance(60 * 1000).await;
            let mut read = world.of(EU);
            read.sort();
            assert_eq!(read, ["Dior/Locked One", "Dior/Locked Two"]);
            assert_eq!(world.of(US), ["Dior/Locked Dollar"]);
            assert_eq!(offers_queued(), 0);
            assert_eq!(logger::captured_at(Level::Warn), NONE);
        });
    }

    #[test]
    fn a_caller_who_waits_while_the_database_is_held_is_told_not_yet_and_the_reading_is_made_by_itself_afterwards() {
        rt::run_paused(async {
            let world = world();
            prices::refresh_rates().await.unwrap();
            let held_by_another = Rc::new(Cell::new(true));
            let locked = held_by_another.clone();
            database::fail_when(move |sql| (locked.get() && sql.trim_start().starts_with("INSERT INTO upstream_requests")).then(database::busy));
            let id = entry("Locked Waiting");
            world.page(EU, "Dior/Locked Waiting", eu_shops("Locked Waiting"));
            assert_matches(&told(&price(id, in_currency("EUR")).await), json!({ "complete": false, "prices": { "estimate": null } }));
            assert_eq!(held(id, EU), None);
            assert_eq!(offers_queued(), 1);
            held_by_another.set(false);
            rt::advance(61 * 1000).await;
            assert_matches(
                &told(&price(id, in_currency("EUR")).await),
                json!({ "complete": true, "prices": { "market": "eu", "estimate": { "price": 99.5 } } }),
            );
        });
    }

    /// (In the TypeScript the request itself read the catalog twice, the shelf and then
    /// `prices`; here once. The Jest test also counted the timers of a minute: that one look
    /// was set shows by one pass, and no more, being made when it comes.)
    #[test]
    fn a_pass_in_which_a_reading_fails_for_a_reason_of_its_own_the_catalog_cannot_be_read_is_taken_up_a_minute_on_not_at_once_and_not_again_and_again() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Busy Database");
            world.page(EU, "Dior/Busy Database", eu_shops("Busy Database"));
            // The request itself reads the catalog once; every reading of it after that fails until it can be read again
            let (calls, busy) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(true)));
            let (counted, failing) = (calls.clone(), busy.clone());
            database::fail_when(move |sql| {
                if !sql.contains("FROM catalog WHERE id = ?") {
                    return None;
                }
                counted.set(counted.get() + 1);
                (failing.get() && counted.get() > 1).then(|| Error::new("malformed database row"))
            });
            shelf_prices(&[item(id)], "EUR").await;
            rt::advance(0).await;
            // One failed pass, one look set for a minute on, the reading still queued; nothing ran away
            assert_eq!(calls.get(), 2);
            assert_eq!(offers_queued(), 1);
            assert_eq!(world.of(EU), NONE);
            rt::advance(59 * 1000).await;
            assert_eq!(calls.get(), 2);
            busy.set(false);
            rt::advance(1000).await;
            assert_eq!(world.of(EU), ["Dior/Busy Database"]);
            assert_eq!(offers_queued(), 0);
        });
    }

    #[test]
    fn is_read_inside_the_share_of_requests_kept_for_background_work_the_rest_is_for_callers_who_wait() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Background Share");
            world.page(EU, "Dior/Background Share", eu_shops("Background Share"));
            // Three requests on the way to the EU in this minute: the background share of a minute is used up, and one is left for a caller who waits
            world.spent("first-eu", 3);
            shelf_prices(&[item(id)], "EUR").await;
            rt::sleep(30).await;
            assert_eq!(world.of(EU), NONE);
            assert_eq!(offers_queued(), 1);
            // The caller who waits is served with what was left
            assert_matches(
                &told(&price(id, in_currency("EUR")).await),
                json!({ "complete": true, "prices": { "market": "eu", "estimate": { "price": 99.5 } } }),
            );
            assert_eq!(world.of(EU), ["Dior/Background Share"]);
        });
    }

    #[test]
    fn a_queued_reading_that_a_waiting_caller_made_meanwhile_is_not_made_again() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Made Meanwhile");
            world.page(EU, "Dior/Made Meanwhile", eu_shops("Made Meanwhile"));
            world.spent("first-eu", 3);
            shelf_prices(&[item(id)], "EUR").await;
            rt::advance(0).await;
            assert_eq!(offers_queued(), 1);
            assert_eq!(world.of(EU), NONE);
            price(id, in_currency("EUR")).await;
            assert_eq!(world.of(EU).len(), 1);
            // The look a minute on finds it read: it asks for nothing, and the reading waits no longer
            rt::advance(61 * 1000).await;
            assert_eq!(world.of(EU).len(), 1);
            assert_eq!(offers_queued(), 0);
        });
    }

    #[test]
    fn a_queued_reading_of_a_perfume_that_is_no_longer_in_the_catalog_is_let_go_quietly() {
        rt::run_paused(async {
            let world = world();
            logger::capture();
            let id = entry("Gone Meanwhile");
            world.page(EU, "Dior/Gone Meanwhile", eu_shops("Gone Meanwhile"));
            world.spent("first-eu", 3);
            shelf_prices(&[item(id)], "EUR").await;
            rt::advance(0).await;
            assert_eq!(offers_queued(), 1);
            world.db.run("DELETE FROM catalog WHERE id = ?", [id]).unwrap();
            assert_eq!(catalog::get_by_id(id), Ok(None));
            rt::advance(61 * 1000).await;
            assert_eq!(offers_queued(), 0);
            assert_eq!(world.of(EU), NONE);
            assert_eq!(logger::captured_at(Level::Warn), NONE);
        });
    }

    #[test]
    fn with_the_way_to_the_eu_resting_the_us_shops_of_a_dollar_shelf_are_still_read() {
        rt::run_paused(async {
            let world = world();
            let (euro, dollar) = (entry("Queue Euro"), entry("Queue Dollar"));
            world.page(EU, "Dior/Queue Euro", Answer::Status(429, ""));
            world.page(US, "Dior/Queue Dollar", us_shops("Queue Dollar"));
            shelf_prices(&[item(euro)], "EUR").await;
            until(|| world.of(EU).len() == 1).await;
            shelf_prices(&[item(dollar)], "USD").await;
            until(|| offers_read(dollar, US)).await;
            assert_matches(&shelf_prices(&[item(dollar)], "USD").await[0], json!({ "market": "us", "estimate": { "price": 127.75 } }));
            assert_matches(&shelf_prices(&[item(euro)], "EUR").await[0], json!({ "pending": true }));
        });
    }
}

mod what_is_read_is_the_perfumes_own {
    use super::*;

    #[test]
    fn offers_stored_before_there_were_markets_are_taken_over_without_the_other_products_among_them_and_read_again_behind_their_first_answer() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Stored Raw");
            let at = now() - 3600;
            let raw = json!([
                { "shop": "sephora.com", "ml": 100, "price": 135, "currency": "USD", "link": "https://www.sephora.com/dior-stored-raw-eau-de-toilette" },
                { "shop": "macys.com", "ml": 100, "price": 125, "currency": "USD", "link": "https://www.macys.com/dior-stored-raw-edt" },
                { "shop": "jomashop.com", "ml": 100, "price": 60, "currency": "USD", "link": "https://www.jomashop.com/dior-stored-raw-edt-tester" },
            ]);
            world.db.run("INSERT INTO price_offers (id, offers, fetched_at) VALUES (?, ?, ?)", (id, raw.to_string(), at)).unwrap();
            take_over_old_offers().unwrap();
            world.page(US, "Dior/Stored Raw", us_shops("Stored Raw"));
            assert_matches(
                &price(id, in_currency("USD")).await.prices,
                json!({ "market": "us", "estimate": { "ml": 100, "price": 130, "low": 125, "shops": 2 }, "asOf": clock::iso(at * 1000) }),
            );
            // ...and behind that answer the shops are read again, by today's rules
            until(|| held(id, US).unwrap().fresh).await;
            assert_eq!(world.of(US), ["Dior/Stored Raw"]);
            assert_matches(&price(id, in_currency("USD")).await.prices.estimate, json!({ "price": 127.75 }));
        });
    }

    #[test]
    fn the_perfumes_version_tells_the_other_strength_an_eau_de_toilette_is_not_stored_under_the_parfum() {
        rt::run_paused(async {
            let world = world();
            let id = catalog::upsert_item(&ListingItem {
                path: Some("Dior/Strong".to_owned()),
                name: "Strong".to_owned(),
                brand: "Dior".to_owned(),
                variant: Some("Parfum".to_owned()),
                year: Some(2020),
                ..ListingItem::default()
            })
            .unwrap();
            world.page(
                EU,
                "Dior/Strong",
                offers_page(&[
                    offer("douglas.de", "150.00", "100 ml", "dior-strong-parfum", "€"),
                    offer("flaconi.de", "152.00", "100 ml", "dior-strong-parfum-100-ml", "€"),
                    offer("notino.de", "96.00", "100 ml", "dior-strong-eau-de-toilette", "€"),
                ]),
            );
            assert_matches(&price(id, in_currency("EUR")).await.prices.estimate, json!({ "price": 151, "low": 150, "shops": 2 }));
            let shops: Vec<String> = held(id, EU).unwrap().offers.unwrap().into_iter().map(|offer| offer.shop).collect();
            assert_eq!(shops, ["douglas.de", "flaconi.de"]);
        });
    }

    #[test]
    fn another_edition_a_tester_or_a_set_among_the_offers_is_not_stored_nor_counted() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Cedrat");
            let p = product("Cedrat");
            world.page(
                EU,
                "Dior/Cedrat",
                offers_page(&[
                    offer("douglas.de", "139.00", "120 ml", &p, "€"),
                    offer("flaconi.de", "139.00", "120 ml", &p, "€"),
                    offer("easycosmetic.de", "97.99", "120 ml", &format!("{p}-intense").replacen("dior-cedrat", "dior-intense-cedrat", 1), "€"),
                    offer("notino.de", "60.00", "120 ml", &format!("{p}-tester"), "€"),
                ]),
            );
            let found = price(id, in_currency("EUR")).await;
            assert_matches(&found.prices, json!({ "estimate": { "ml": 120, "price": 139, "low": 139, "high": 139, "shops": 2 } }));
            let shops: Vec<String> = held(id, EU).unwrap().offers.unwrap().into_iter().map(|offer| offer.shop).collect();
            assert_eq!(shops, ["douglas.de", "flaconi.de"]);
            assert_matches(&prices::history(id, EU).unwrap(), json!([{ "ml": 120, "price": 139, "shops": 2, "currency": "EUR" }]));
        });
    }
}

// ---------- not in Jest ----------

/// As [`world`], with a key for the web search for prices: one is set up
fn world_with_search() -> World {
    World::open(US, &[(EU, EU_PROXY)], Some("a-key-for-the-tests"), &rates_file(&[("USD", "1.2500"), ("RON", "5.0000")]))
}

/// From now on the web search rests for this many seconds: none can be made
fn search_rests(world: &World, seconds: i64) {
    let until = (clock::now_ms() + seconds * 1000).to_string();
    world.db.run("INSERT OR REPLACE INTO upstream_state (key, value) VALUES ('price-search:paused_until', ?)", [until]).unwrap();
}

/// From now on the way to a market rests for this many seconds
fn way_rests(world: &World, source: &str, seconds: i64) {
    let until = (clock::now_ms() + seconds * 1000).to_string();
    world.db.run("INSERT OR REPLACE INTO upstream_state (key, value) VALUES (?, ?)", (format!("{source}:paused_until"), until)).unwrap();
}

/// A perfume no shop list of either market carries, as both were read a moment ago
fn unlisted(name: &str) -> i64 {
    let id = entry(name);
    for market in [EU, US] {
        prices::store(id, &[], market, Via::List).unwrap();
    }
    id
}

/// What a search found: a shop's own page with a price for 100 ml
fn found_on_the_web(shop: &str, price: f64, currency: &str) -> prices::Offer {
    prices::Offer {
        shop: shop.to_owned(),
        ml: 100.0,
        price,
        currency: currency.to_owned(),
        link: Some(format!("https://www.{shop}/dior-eau-de-toilette-100-ml")),
        title: Some("Dior Eau de Toilette 100 ml".to_owned()),
        verified: None,
    }
}

/// Every statement that is run from now on
fn statements() -> Rc<std::cell::RefCell<Vec<String>>> {
    let run = Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = run.clone();
    database::fail_when(move |sql| {
        seen.borrow_mut().push(sql.to_owned());
        None
    });
    run
}

fn count(statements: &Rc<std::cell::RefCell<Vec<String>>>, part: &str) -> usize {
    statements.borrow().iter().filter(|sql| sql.contains(part)).count()
}

mod when_to_ask_again_as_far_as_jest_did_not_ask {
    use super::*;

    /// The first market that is waited for says when: the later of its failed reading's next
    /// try and the end of its way's rest.
    #[test]
    fn is_the_later_of_the_failed_readings_next_try_and_the_end_of_the_ways_rest() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Failed And Resting");
            prices::store_unread(id, EU, Via::List).unwrap();
            // The way rests for less long than the reading waits
            way_rests(&world, "first-eu", 1000);
            assert_eq!(price(id, in_currency("EUR")).await.retry_after, Some(6 * 3600));
            // ...and for longer
            way_rests(&world, "first-eu", 30_000);
            let answer = price(id, in_currency("EUR")).await;
            assert_eq!((answer.complete, answer.retry_after), (false, Some(30_000)));
            // A way that rests, and nothing known of the perfume: the rest alone
            let other = entry("Only Resting");
            assert_eq!(price(other, in_currency("EUR")).await.retry_after, Some(30_000));
            assert_eq!(shelf(&[item(other)], Some("EUR"), None).await.unwrap().retry_after, Some(30_000));
            assert_eq!(world.offers_asked(), []);
        });
    }

    /// A market that has said "none" does not count: the first one that is waited for may
    /// be the second one asked.
    #[test]
    fn is_the_second_markets_when_the_first_is_settled() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Second Waits");
            prices::store(id, &[], EU, Via::List).unwrap();
            prices::store_unread(id, US, Via::List).unwrap();
            let answer = price(id, in_currency("EUR")).await;
            assert_eq!((answer.complete, answer.retry_after), (false, Some(6 * 3600)));
            // The other way round the same market is asked first, and says the same
            assert_eq!(price(id, in_currency("USD")).await.retry_after, Some(6 * 3600));
            assert_eq!(world.offers_asked(), []);
        });
    }

    /// An answer that is final names no time, whatever the markets behind the one that
    /// answered would have to wait for.
    #[test]
    fn is_never_said_of_an_answer_that_is_final() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Final");
            world.page(EU, "Dior/Final", eu_shops("Final"));
            prices::store_unread(id, US, Via::List).unwrap();
            way_rests(&world, "first", 500);
            let answer = price(id, in_currency("EUR")).await;
            assert_eq!((answer.complete, answer.retry_after), (true, None));
            let on_shelf = shelf(&[item(id)], Some("EUR"), None).await.unwrap();
            assert_eq!((on_shelf.prices[0].pending, on_shelf.retry_after), (None, None));
        });
    }

    /// An answer that is not final only for want of an exchange rate names no time.
    #[test]
    fn is_not_known_when_only_the_exchange_rate_is_missing() {
        rt::run_paused(async {
            let world = world();
            let id = entry("No Rate No Time");
            world.page(EU, "Dior/No Rate No Time", eu_shops("No Rate No Time"));
            world.page(US, "Dior/No Rate No Time", offers_page(&[]));
            world.bank_answers(500);
            let answer = price(id, plain()).await;
            assert_eq!((answer.complete, answer.retry_after), (false, None));
            let on_shelf = shelf(&[item(id)], None, None).await.unwrap();
            assert_eq!((on_shelf.prices[0].pending, on_shelf.retry_after), (Some(true), None));
        });
    }

    /// A shelf says the soonest time any of its pending answers names.
    #[test]
    fn is_on_a_shelf_the_soonest_of_what_its_perfumes_say() {
        rt::run_paused(async {
            let world = world();
            let (failed, resting, done) = (entry("Shelf Failed"), entry("Shelf Resting"), unlisted("Shelf Done"));
            prices::store_unread(failed, EU, Via::List).unwrap();
            way_rests(&world, "first-eu", 300);
            let said = |items: Vec<ShelfItem>| async move { shelf(&items, Some("EUR"), None).await.unwrap().retry_after };
            assert_eq!(said(vec![item(failed)]).await, Some(6 * 3600));
            assert_eq!(said(vec![item(resting)]).await, Some(300));
            assert_eq!(said(vec![item(failed), item(done), item(resting)]).await, Some(300));
            assert_eq!(said(vec![item(resting), item(failed)]).await, Some(300));
            assert_eq!(said(vec![item(done)]).await, None);
            assert_eq!(said(Vec::new()).await, None);
        });
    }
}

mod a_price_found_by_a_web_search {
    use super::*;

    /// A search that is in the line and can be made within minutes keeps the answer open:
    /// the sooner the nearer the front of the line it stands, and not at all from the place
    /// on that no search made in the next ten minutes reaches.
    #[test]
    fn keeps_no_price_open_while_the_search_can_be_made_soon_by_its_place_in_the_line() {
        rt::run_paused(async {
            let world = world_with_search();
            search_rests(&world, 30);
            let ids: Vec<i64> = (0..8).map(|n| unlisted(&format!("Searched {n}"))).collect();
            let mut said = Vec::new();
            for &id in &ids {
                let answer = price(id, in_currency("EUR")).await;
                assert_eq!(answer.prices.estimate, None);
                said.push((answer.complete, answer.retry_after));
            }
            let soon = |seconds| (false, Some(seconds));
            assert_eq!(said, [soon(45), soon(90), soon(135), soon(180), soon(225), soon(270), (true, None), (true, None)]);
            // All of them wait for their search, also those whose answer did not say so
            assert_eq!(search_queue().size(), 8);
            assert_eq!(offer_queue().size(), 0);
            // Asked again, each says the same of its place
            assert_eq!(price(ids[0], in_currency("EUR")).await.retry_after, Some(45));
            assert_eq!(price(ids[5], in_currency("EUR")).await.retry_after, Some(270));
            assert_eq!(price(ids[6], in_currency("EUR")).await.retry_after, None);
            // On a shelf: pending, and the soonest
            let on_shelf = shelf(&[item(ids[7]), item(ids[2]), item(ids[1])], Some("EUR"), None).await.unwrap();
            assert_eq!(on_shelf.prices.iter().map(|prices| prices.pending).collect::<Vec<_>>(), [None, Some(true), Some(true)]);
            assert_eq!(on_shelf.retry_after, Some(90));
            // The search is for the market asked first: in dollars it is another search
            assert_eq!(price(ids[0], in_currency("USD")).await.retry_after, Some(45));
            assert_eq!(search_queue().size(), 9);
            // Nothing was asked of anyone but the bank, for its rates
            assert_eq!((world.offers_asked().len(), world.others().len(), world.bank_asked()), (0, 0, 1));
        });
    }

    /// How long the next search has to wait counts too: the answer names the later of the two,
    /// and one that is more than ten minutes off is not worth an open answer.
    #[test]
    fn says_when_the_next_search_can_be_made_if_that_is_later_and_is_final_when_it_is_too_long() {
        rt::run_paused(async {
            let world = world_with_search();
            let ask = |name: &'static str| async move {
                let answer = price(unlisted(name), in_currency("EUR")).await;
                (answer.complete, answer.retry_after)
            };
            search_rests(&world, 500);
            assert_eq!(ask("Rest 500").await, (false, Some(500)));
            search_rests(&world, 600);
            assert_eq!(ask("Rest 600").await, (false, Some(600)));
            search_rests(&world, 601);
            assert_eq!(ask("Rest 601").await, (true, None));
            // ...and it is still made when its time comes: it waits in the line
            assert_eq!(search_queue().size(), 3);
            // The budget of ten minutes used up: until the first of its searches is ten minutes old
            search_rests(&world, 0);
            for _ in 0..web_discovery::PER_TEN_MINUTES {
                world.db.run("INSERT INTO upstream_requests (source, at) VALUES ('price-search', ?)", [now() - 480]).unwrap();
            }
            forget_queued_offers();
            assert_eq!(ask("Budget").await, (false, Some(120)));
            assert_eq!(price_search(), Ok(Some(MarketState::Resting)));
        });
    }

    /// A search that failed is tried again a day on: "no price" stands until then, and the
    /// search is not queued. Once it is due it is, and the answer is open again; unless it
    /// has failed so often that it is passed over.
    #[test]
    fn that_failed_leaves_no_price_final_until_it_is_tried_again() {
        rt::run_paused(async {
            let world = world_with_search();
            search_rests(&world, 30);
            let id = unlisted("Search Failed");
            prices::store_unread(id, EU, Via::Search).unwrap();
            let answer = price(id, in_currency("EUR")).await;
            assert_eq!((answer.complete, answer.retry_after), (true, None));
            assert_eq!(search_queue().size(), 0);
            // A day on
            let later = || world.db.run("UPDATE web_offers SET tried_at = ? WHERE id = ?", (now() - 31 * 86400, id)).unwrap();
            later();
            let answer = price(id, in_currency("EUR")).await;
            assert_eq!((answer.complete, answer.retry_after), (false, Some(45)));
            assert_eq!(search_queue().size(), 1);
            // Failed three times running: searched again when due, and "no price" is final meanwhile
            forget_queued_offers();
            prices::store_unread(id, EU, Via::Search).unwrap();
            prices::store_unread(id, EU, Via::Search).unwrap();
            later();
            let answer = price(id, in_currency("EUR")).await;
            assert_eq!((answer.complete, answer.retry_after), (true, None));
            assert_eq!(search_queue().size(), 1);
        });
    }

    /// What a search found answers when no list gives a price, and is said to be found so.
    #[test]
    fn answers_when_no_list_gives_a_price_and_only_then() {
        rt::run_paused(async {
            let world = world_with_search();
            search_rests(&world, 30);
            let id = unlisted("Found By Search");
            prices::store(id, &[found_on_the_web("douglas.de", 88.0, "EUR")], EU, Via::Search).unwrap();
            let answer = price(id, in_currency("EUR")).await;
            assert_matches(
                &told(&answer),
                json!({ "complete": true, "prices": { "market": "eu", "via": "search", "currency": "EUR", "estimate": { "ml": 100, "price": 88 } } }),
            );
            assert_eq!(answer.retry_after, None);
            // Found a moment ago: no search is queued
            assert_eq!(search_queue().size(), 0);
            // It is the search for the market asked first that answers: none was made for the US shops
            let dollars = price(id, in_currency("USD")).await;
            assert_eq!((dollars.prices.estimate, dollars.complete, dollars.retry_after), (None, false, Some(45)));
            // What a search found without a price for a bottle (a sample alone) is not an answer
            let sample = unlisted("Sample By Search");
            prices::store(sample, &[prices::Offer { ml: 2.0, price: 4.0, ..found_on_the_web("douglas.de", 0.0, "EUR") }], EU, Via::Search).unwrap();
            let answer = price(sample, in_currency("EUR")).await;
            assert_eq!((answer.prices.estimate, answer.prices.via, answer.prices.sizes.len()), (None, None, 0));
            // ...but it is one for the sample itself
            assert_matches(
                &price(sample, PriceOptions { ml: Some(2.0), ..in_currency("EUR") }).await.prices,
                json!({ "via": "search", "estimate": { "ml": 2, "price": 4 } }),
            );
            // A list that only has samples gives way to it
            prices::store(id, &[prices::Offer { ml: 2.0, price: 4.0, ..found_on_the_web("flaconi.de", 0.0, "EUR") }], EU, Via::List).unwrap();
            assert_matches(&price(id, in_currency("EUR")).await.prices, json!({ "via": "search", "estimate": { "price": 88 } }));
            // ...and a list with a price for the bottle does not
            world.db.run("DELETE FROM market_offers WHERE id = ?", [id]).unwrap();
            world.page(EU, "Dior/Found By Search", eu_shops("Found By Search"));
            assert_matches(&price(id, in_currency("EUR")).await.prices, json!({ "via": "list", "estimate": { "price": 99.5 } }));
        });
    }

    /// While a list is still to be read, what a search found answers for now; no search is
    /// queued before every list has been asked.
    #[test]
    fn answers_while_a_list_is_read_again_and_none_is_queued_before_every_list_was_asked() {
        rt::run_paused(async {
            let world = world_with_search();
            search_rests(&world, 30);
            let (found, nothing) = (entry("Found Meanwhile"), entry("Nothing Meanwhile"));
            prices::store(found, &[found_on_the_web("douglas.de", 88.0, "EUR")], EU, Via::Search).unwrap();
            // The way to the EU's shops has used up its minute: its list is still to come
            world.spent("first-eu", 4);
            let answer = price(found, in_currency("EUR")).await;
            assert_matches(&told(&answer), json!({ "complete": false, "prices": { "via": "search", "estimate": { "price": 88 } } }));
            assert_eq!(answer.retry_after, None);
            let answer = price(nothing, in_currency("EUR")).await;
            assert_eq!((answer.prices.estimate, answer.complete, answer.retry_after), (None, false, None));
            rt::settle().await;
            // The readings wait; no search does
            assert_eq!((offer_queue().size(), search_queue().size()), (2, 0));
        });
    }

    /// The line of searches is bounded: a search that is not taken does not keep an answer open.
    #[test]
    fn is_final_when_the_line_of_searches_is_full() {
        rt::run_paused(async {
            let world = world_with_search();
            search_rests(&world, 30);
            for n in 0..200 {
                assert_eq!(search_queue().add(unlisted(&format!("In Line {n}")), EU), Some(n));
            }
            let id = unlisted("Not Taken");
            let answer = price(id, in_currency("EUR")).await;
            assert_eq!((answer.complete, answer.retry_after), (true, None));
            rt::settle().await;
            assert_eq!(search_queue().size(), 200);
            assert_eq!(offers_queued(), 200);
            drop(world);
        });
    }

    /// Without a key there is no search: nothing of it is looked at, stored or queued.
    #[test]
    fn is_not_looked_for_where_no_search_is_set_up() {
        rt::run_paused(async {
            let _world = world();
            let id = unlisted("No Search");
            prices::store(id, &[found_on_the_web("douglas.de", 88.0, "EUR")], EU, Via::Search).unwrap();
            let run = statements();
            let answer = price(id, in_currency("EUR")).await;
            assert_eq!((answer.prices.estimate, answer.complete, answer.retry_after), (None, true, None));
            assert_eq!(count(&run, "web_offers"), 0);
            assert_eq!(search_queue().size(), 0);
        });
    }
}

mod a_reading_someone_waited_for {
    use super::*;

    /// The caller has gone (the request was dropped) while the reading was made; it fails
    /// because the way is down. It is queued all the same, to be made by itself.
    #[test]
    fn is_queued_when_it_fails_also_when_nobody_waits_any_more() {
        rt::run_paused(async {
            let world = world();
            prices::refresh_rates().await.unwrap();
            let id = entry("Caller Gone");
            world.page(EU, "Dior/Caller Gone", Error::way("request failed: curl: (7) Failed to connect"));
            let slow = world.hold_back("Caller Gone");
            let options = in_currency("EUR");
            let mut asking = Box::pin(prices(id, &options, true));
            assert!(futures::poll!(asking.as_mut()).is_pending());
            rt::settle().await;
            assert_eq!(offers_queued(), 0);
            drop(asking);
            slow.let_go();
            rt::settle().await;
            assert_eq!(world.of(EU), ["Dior/Caller Gone"]);
            assert_eq!(offers_queued(), 1);
            assert_eq!(held(id, EU), None);
        });
    }

    /// The same for a reading that could not even be begun (the way's minute is used up),
    /// when the caller goes before anything else has run.
    #[test]
    fn is_queued_when_it_could_not_be_begun_and_the_caller_went_at_once() {
        rt::run_paused(async {
            let world = world();
            prices::refresh_rates().await.unwrap();
            let id = entry("Caller Gone At Once");
            world.spent("first-eu", 4);
            let options = in_currency("EUR");
            let mut asking = Box::pin(prices(id, &options, true));
            assert!(futures::poll!(asking.as_mut()).is_pending());
            drop(asking);
            assert_eq!(offers_queued(), 0);
            rt::settle().await;
            assert_eq!(offers_queued(), 1);
            assert_eq!(world.offers_asked(), []);
        });
    }

    /// A reading that works is stored though the caller has gone, and nothing is queued.
    #[test]
    fn is_stored_when_it_works_also_when_nobody_waits_any_more() {
        rt::run_paused(async {
            let world = world();
            prices::refresh_rates().await.unwrap();
            let id = entry("Caller Gone Read");
            world.page(EU, "Dior/Caller Gone Read", eu_shops("Caller Gone Read"));
            let slow = world.hold_back("Caller Gone Read");
            let options = in_currency("EUR");
            let mut asking = Box::pin(prices(id, &options, true));
            assert!(futures::poll!(asking.as_mut()).is_pending());
            rt::settle().await;
            drop(asking);
            slow.let_go();
            rt::settle().await;
            assert_eq!(held(id, EU).unwrap().offers.unwrap().len(), 3);
            assert_eq!(offers_queued(), 0);
        });
    }

    /// Two callers who wait at once share the reading, and one who does not wait is
    /// answered meanwhile.
    #[test]
    fn is_shared_by_everyone_who_waits_and_those_who_do_not_are_answered_meanwhile() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Two Wait");
            world.page(EU, "Dior/Two Wait", eu_shops("Two Wait"));
            let slow = world.hold_back("Two Wait");
            let waiting = |_| rt::Promise::new(async move { price(id, in_currency("EUR")).await.prices.estimate.map(|estimate| estimate.price) });
            let (first, second) = (waiting(1), waiting(2));
            rt::settle().await;
            assert!(!first.is_settled() && !second.is_settled());
            // On a shelf it is pending, and its reading is queued behind the one under way
            let on_shelf = shelf(&[item(id)], Some("EUR"), None).await.unwrap();
            assert_eq!((on_shelf.prices[0].pending, on_shelf.retry_after), (Some(true), None));
            slow.let_go();
            assert_eq!((first.await, second.await), (Some(99.5), Some(99.5)));
            rt::settle().await;
            assert_eq!(world.of(EU), ["Dior/Two Wait"]);
            assert_eq!(offers_queued(), 0);
        });
    }
}

mod a_shelf_as_far_as_jest_did_not_ask {
    use super::*;

    /// Ids the catalog does not have are left out, wherever they stand; an id given twice
    /// is answered twice, each with its own size, and read once.
    #[test]
    fn leaves_out_unknown_ids_and_answers_a_repeated_one_each_time() {
        rt::run_paused(async {
            let world = world();
            let (known, fresh) = (entry("Twice Known"), entry("Twice New"));
            world.page(US, "Dior/Twice Known", us_shops("Twice Known"));
            world.page(US, "Dior/Twice New", us_shops("Twice New"));
            price(known, in_currency("USD")).await;
            let items = [item(-1), item(known), item(0), item_of(fresh, 30.0), item(99_999_999), item_of(known, 30.0), item(fresh), item(i64::MAX)];
            let on_shelf = shelf(&items, Some("USD"), None).await.unwrap();
            assert_matches(
                &on_shelf.prices,
                json!([
                    { "id": known, "estimate": { "ml": 100, "price": 127.75 } },
                    { "id": fresh, "estimate": null, "pending": true },
                    { "id": known, "estimate": { "ml": 30, "price": 75 } },
                    { "id": fresh, "estimate": null, "pending": true },
                ]),
            );
            assert_eq!(on_shelf.retry_after, None);
            // One reading waits, however often the perfume stands on the shelf
            assert_eq!(offers_queued(), 1);
            until(|| offers_read(fresh, US)).await;
            assert_eq!(world.of(US), ["Dior/Twice Known", "Dior/Twice New"]);
            // Only ids the catalog does not have: an empty shelf, and nothing to wait for
            let none = shelf(&[item(-1), item(99_999_999)], Some("USD"), None).await.unwrap();
            assert_eq!((none.prices.len(), none.retry_after), (0, None));
            assert_eq!(shelf(&[], None, None).await.unwrap().prices, []);
        });
    }

    /// A reading that ends without asking anything (the perfume is known not to be at the
    /// first source) is stored once the shelf has been put together: a perfume that stands
    /// on a shelf more than once is answered from one state of the store, the same each
    /// time. (In the TypeScript every perfume of a shelf was an `await`, which gave such a
    /// reading its turn: there the first of them was answered as pending and the repeats as
    /// final, in one answer. The golden scenarios leave that one case out, and say so.)
    #[test]
    fn answers_a_repeated_perfume_the_same_each_time_though_its_reading_ends_at_once() {
        rt::run_paused(async {
            let world = world();
            let id = catalog::insert_from_search("Nuit Cachee", "Atelier Ombre", Some(2019), Some("unisex")).unwrap();
            catalog::mark_missing_at_first(id).unwrap();
            let pending = |on_shelf: &Shelf| on_shelf.prices.iter().map(|prices| prices.pending).collect::<Vec<_>>();
            // This server's own market is asked first: "none", stored after the shelf is answered
            let first = shelf(&[item(id), item(id), item(id)], None, None).await.unwrap();
            assert_eq!(pending(&first), [Some(true); 3]);
            assert!(!offers_read(id, US));
            rt::settle().await;
            assert!(offers_read(id, US) && !offers_read(id, EU));
            // ...then the other market, the same way
            let second = shelf(&[item(id), item(id)], None, None).await.unwrap();
            assert_eq!(pending(&second), [Some(true); 2]);
            rt::settle().await;
            let last = shelf(&[item(id), item(id)], None, None).await.unwrap();
            assert_eq!(pending(&last), [None; 2]);
            // Nothing was asked of either market, and nothing waits
            assert_eq!((world.offers_asked(), world.others(), offers_queued()), (vec![], vec![], 0));
        });
    }

    /// The line of readings is bounded: of more perfumes than it takes, all are answered as
    /// pending, and those that found no place are queued by a later request.
    #[test]
    fn of_more_perfumes_than_the_line_takes_is_answered_whole_and_queues_what_the_line_takes() {
        rt::run_paused(async {
            let world = world();
            let _slow = world.hold_back("/Perfumes/");
            let items: Vec<ShelfItem> = (0..1005).map(|n| item(entry(&format!("Many {n}")))).collect();
            let on_shelf = shelf(&items, Some("USD"), None).await.unwrap();
            assert_eq!(on_shelf.prices.len(), 1005);
            assert!(on_shelf.prices.iter().all(|prices| prices.pending == Some(true)));
            assert_eq!(on_shelf.retry_after, None);
            assert_eq!(offers_queued(), 1000);
            rt::settle().await;
            assert_eq!(offers_queued(), 1000);
            // One reading at a time is made of them
            assert_eq!(super::super::super::offers::offers_being_read(), 1);
            assert_eq!(world.offers_asked(), []);
        });
    }

    /// A currency the rates do not have is refused for the whole shelf, before anything is queued.
    #[test]
    fn refuses_a_currency_the_rates_do_not_have_before_anything_is_queued() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Shelf Refused");
            let failed = shelf(&[item(id)], Some("XXX"), None).await.unwrap_err();
            assert_eq!(failed.status(), Some(400));
            assert_eq!(
                failed.message(),
                "currency: not one of AUD, BGN, BRL, CAD, CHF, CNY, CZK, DKK, EUR, GBP, HKD, HUF, IDR, ISK, JPY, NOK, PLN, RON, SEK, TRY, USD"
            );
            assert_eq!(offers_queued(), 0);
            assert_eq!(world.offers_asked(), []);
            // With only unknown ids nothing is checked, as in the TypeScript: there is nobody to refuse
            assert_eq!(shelf(&[item(-1)], Some("XXX"), None).await.unwrap().prices, []);
        });
    }
}

mod what_one_answer_asks_of_the_store {
    use super::*;

    /// The perfume's entry is read once for an answer, and the exchange rates once for a
    /// whole shelf, however many of its prices are converted.
    #[test]
    fn the_catalog_once_for_each_perfume_and_the_exchange_rates_once() {
        rt::run_paused(async {
            let world = world();
            let ids: Vec<i64> = ["Asked Once A", "Asked Once B", "Asked Once C"].into_iter().map(entry).collect();
            for (id, name) in ids.iter().zip(["Asked Once A", "Asked Once B", "Asked Once C"]) {
                world.page(US, &format!("Dior/{name}"), us_shops(name));
                price(*id, in_currency("USD")).await;
            }
            prices::refresh_rates().await.unwrap();
            let run = statements();
            // In euros from the US shops: asked by name, so that every price is converted
            let answer = prices(ids[0], &from_market("EUR", US), true).await.unwrap();
            assert_eq!(answer.prices.rate_day.as_deref(), Some("2026-12-01"));
            assert_eq!((count(&run, "FROM catalog WHERE id = ?"), count(&run, "FROM exchange_rates")), (1, 1));
            run.borrow_mut().clear();
            let items: Vec<ShelfItem> = ids.iter().map(|&id| item(id)).collect();
            let on_shelf = shelf(&items, Some("EUR"), Some(US)).await.unwrap();
            assert!(on_shelf.prices.iter().all(|prices| prices.prices.rate_day.is_some() && prices.pending.is_none()));
            assert_eq!((count(&run, "FROM catalog WHERE id = ?"), count(&run, "FROM exchange_rates")), (3, 1));
            // Nothing was written, and nothing asked about the search there is none of
            assert_eq!(count(&run, "INSERT") + count(&run, "UPDATE") + count(&run, "DELETE"), 0);
            assert_eq!(count(&run, "web_offers"), 0);
        });
    }

    /// The rates are read again after anything was waited for: they may have been read
    /// from the bank meanwhile.
    #[test]
    fn the_exchange_rates_again_after_a_wait() {
        rt::run_paused(async {
            let world = world();
            let id = entry("Rates After A Wait");
            world.page(EU, "Dior/Rates After A Wait", offers_page(&[]));
            world.page(US, "Dior/Rates After A Wait", us_shops("Rates After A Wait"));
            // No rates yet: they are read from the bank for the currency named, then both lists are waited for
            let answer = price(id, in_currency("EUR")).await;
            assert_matches(&told(&answer), json!({ "complete": true, "prices": { "market": "us", "rateDay": "2026-12-01", "estimate": { "price": 102.2 } } }));
            assert_eq!(world.bank_asked(), 1);
        });
    }
}

mod what_the_routes_asked {
    use super::*;

    #[test]
    fn is_kept_for_a_test_from_the_moment_it_asks_for_that_and_given_once() {
        rt::run_paused(async {
            let _world = world();
            let id = unlisted("Asked");
            // Nothing is kept before a test asks for it
            price(id, plain()).await;
            assert_eq!(asked(), []);
            capture_asked();
            let options = PriceOptions { ml: Some(50.0), currency: Some("EUR".to_owned()), market: Some(US) };
            prices(id, &options, false).await.unwrap();
            assert!(prices(99_999_999, &plain(), true).await.is_err());
            let items = [item(id), item_of(id, 30.0), item(99_999_999)];
            shelf(&items, Some("USD"), Some(EU)).await.unwrap();
            shelf(&[], None, None).await.unwrap();
            // `prices_of` is not `shelf`, and a shelf's own asking for each price is not a call from outside
            prices_of(&items, None, None).await.unwrap();
            assert_eq!(
                asked(),
                [
                    Asked::Prices { id, options, wait: false },
                    Asked::Prices { id: 99_999_999, options: plain(), wait: true },
                    Asked::Shelf { items: items.to_vec(), currency: Some("USD".to_owned()), market: Some(EU) },
                    Asked::Shelf { items: Vec::new(), currency: None, market: None },
                ]
            );
            // Given once
            assert_eq!(asked(), []);
            price(id, plain()).await;
            assert_eq!(asked().len(), 1);
            // A new capture starts empty
            price(id, plain()).await;
            capture_asked();
            assert_eq!(asked(), []);
        });
    }
}
