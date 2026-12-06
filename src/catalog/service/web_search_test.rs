//! The catalog service’s price-search queue and how it reports availability.

use super::super::offers::world::*;
use super::*;
use crate::catalog::source::ListingItem;
use crate::database;
use crate::logger::Level;
use crate::{clock, rt};

const KEY: &str = "a-key-for-the-tests";

fn rates() -> String {
    rates_file(&[("USD", "1.2500"), ("RON", "5.0000")])
}

/// This server in the US, a way to the EU's shops, and a key for the web search
fn world() -> World {
    World::open(US, &[(EU, EU_PROXY)], Some(KEY), &rates())
}

/// From now on the web search rests for this many seconds: none can be made
fn search_rests(world: &World, seconds: i64) {
    let until = (clock::now_ms() + seconds * 1000).to_string();
    world.db.run("INSERT OR REPLACE INTO upstream_state (key, value) VALUES ('price-search:paused_until', ?)", [until]).unwrap();
}

/// An offer of a shop list: `ml` millilitres at 100
fn listed(ml: f64, currency: &str) -> prices::Offer {
    prices::Offer { shop: "douglas.de".to_owned(), ml, price: 100.0, currency: currency.to_owned(), link: None, title: None, verified: None }
}

fn search_held(id: i64, market: Market) -> Option<prices::Held> {
    prices::held(id, market, Via::Search).unwrap()
}

#[test]
fn a_search_is_open_only_with_a_key_and_rests_with_its_pause_or_its_budget() {
    rt::run_paused(async {
        let without = World::with_eu(&rates());
        assert_eq!(price_search(), Ok(None));
        drop(without);
        let world = world();
        assert_eq!(price_search(), Ok(Some(MarketState::Open)));
        search_rests(&world, 1);
        assert_eq!(price_search(), Ok(Some(MarketState::Resting)));
        search_rests(&world, 0);
        assert_eq!(price_search(), Ok(Some(MarketState::Open)));
        // Five searches in ten minutes leave one; the sixth uses the budget up
        world.spent("price-search", 5);
        assert_eq!(price_search(), Ok(Some(MarketState::Open)));
        world.spent("price-search", 1);
        assert_eq!(price_search(), Ok(Some(MarketState::Resting)));
        // The store cannot be read: that is said, not taken for "open"
        database::fail_when(|sql| sql.contains("upstream_state").then(|| Error::new("malformed database row")));
        assert_eq!(price_search().unwrap_err().message(), "malformed database row");
    });
}

#[test]
fn a_text_names_a_perfume_when_it_is_the_catalogs_first_answer_to_it_and_not_only_its_house() {
    let _world = world();
    let (sauvage, elixir) = (entry("Sauvage"), entry("Sauvage Elixir"));
    assert_eq!(names_it("Dior Sauvage Eau de Toilette Spray 100 ml", sauvage), Ok(true));
    assert_eq!(names_it("Dior Sauvage Eau de Toilette Spray 100 ml", elixir), Ok(false));
    assert_eq!(names_it("Dior Sauvage Elixir 60 ml", elixir), Ok(true));
    assert_eq!(names_it("Dior Sauvage Elixir 60 ml", sauvage), Ok(false));
    // The house alone names none of its perfumes, and a text the catalog knows nothing of names none
    assert_eq!(names_it("Dior", sauvage), Ok(false));
    assert_eq!(names_it("Chanel Bleu de Chanel Eau de Parfum", sauvage), Ok(false));
    assert_eq!(names_it("", sauvage), Ok(false));
    // What the catalog cannot be asked is not "no"
    database::fail_when(|sql| sql.contains("catalog").then(|| Error::new("malformed database row")));
    assert!(names_it("Dior Sauvage", sauvage).is_err());
}

#[test]
fn a_house_is_known_when_the_catalog_has_perfumes_of_it_at_the_first_source_written_exactly_so() {
    let _world = world();
    entry("Sauvage");
    catalog::insert_from_search("Nowhere Sold", "Maison Unlisted", Some(2020), None).unwrap();
    catalog::upsert_item(&ListingItem {
        path: Some("Maison_Tahite/vanexstasy".to_owned()),
        name: "VaneXstasy".to_owned(),
        brand: "Maison Tahité".to_owned(),
        ..ListingItem::default()
    })
    .unwrap();
    assert_eq!(knows_house("Dior"), Ok(true));
    assert_eq!(knows_house("dior"), Ok(true));
    assert_eq!(knows_house("Maison Tahité"), Ok(true));
    // Only by name, with no page at the first source: not known
    assert_eq!(knows_house("Maison Unlisted"), Ok(false));
    assert_eq!(knows_house("Chanel"), Ok(false));
    assert_eq!(knows_house(""), Ok(false));
}

#[test]
fn a_price_is_still_to_be_searched_while_no_list_of_a_market_there_is_a_way_to_gives_one_for_the_usual_bottle() {
    let world = world();
    let id = entry("To Search");
    // Nothing known, lists that list nothing, a reading that failed: still to be searched
    assert_eq!(to_search(id), Ok(true));
    prices::store(id, &[], EU, Via::List).unwrap();
    prices::store_unread(id, US, Via::List).unwrap();
    assert_eq!(to_search(id), Ok(true));
    // Either market's list with a price for a bottle: no longer
    prices::store(id, &[listed(100.0, "USD")], US, Via::List).unwrap();
    assert_eq!(to_search(id), Ok(false));
    world.db.run("DELETE FROM market_offers", ()).unwrap();
    prices::store(id, &[listed(50.0, "EUR")], EU, Via::List).unwrap();
    assert_eq!(to_search(id), Ok(false));
    // What a search itself found does not count: it is the lists that are asked
    world.db.run("DELETE FROM market_offers", ()).unwrap();
    prices::store(id, &[listed(100.0, "EUR")], EU, Via::Search).unwrap();
    assert_eq!(to_search(id), Ok(true));
}

#[test]
fn a_list_of_a_market_there_is_no_way_to_does_not_count_for_what_is_still_to_be_searched() {
    // (Stored when there was a way)
    let _alone = World::open(US, &[], Some(KEY), &rates());
    let id = entry("To Search Alone");
    prices::store(id, &[listed(100.0, "EUR")], EU, Via::List).unwrap();
    assert_eq!(to_search(id), Ok(true));
    prices::store(id, &[listed(100.0, "USD")], US, Via::List).unwrap();
    assert_eq!(to_search(id), Ok(false));
}

#[test]
fn a_queued_search_that_cannot_be_made_now_waits_and_nothing_is_stored_or_said() {
    rt::run_paused(async {
        let world = world();
        logger::capture();
        search_rests(&world, 90);
        let (first, second) = (entry("Waits First"), entry("Waits Second"));
        assert_eq!(search_queue().add(first, EU), Some(0));
        assert_eq!(search_queue().add(second, EU), Some(1));
        // Queued twice, it waits once, in its place
        assert_eq!(search_queue().add(first, EU), Some(0));
        // The other market's searches are a line of their own
        assert_eq!(search_queue().add(first, US), Some(0));
        search_queue().idle().await;
        assert_eq!(search_queue().size(), 3);
        // Still resting a minute on, at the look
        rt::advance(60 * 1000).await;
        assert_eq!(search_queue().size(), 3);
        assert_eq!((search_held(first, EU), search_held(second, EU), search_held(first, US)), (None, None, None));
        assert_eq!(logger::captured(), []);
        assert_eq!(world.urls(), [] as [String; 0]);
        // No budget was spent on what could not be made
        assert_eq!(world.db.get("SELECT COUNT(*) FROM upstream_requests WHERE source = 'price-search'", (), |row| row.get::<_, i64>(0)).unwrap(), Some(0));
    });
}

#[test]
fn a_queued_search_is_let_go_when_the_perfume_is_gone_or_a_list_gives_its_price_by_now() {
    rt::run_paused(async {
        let world = world();
        logger::capture();
        search_rests(&world, 90);
        let (gone, listed_now, waits) = (entry("Search Gone"), entry("Search Listed"), entry("Search Waits"));
        for id in [gone, listed_now, waits] {
            search_queue().add(id, EU);
        }
        search_queue().idle().await;
        assert_eq!(search_queue().size(), 3);
        // While they wait for the search's rest to end: one perfume leaves the catalog, and a list comes to carry another
        world.db.run("DELETE FROM catalog WHERE id = ?", [gone]).unwrap();
        prices::store(listed_now, &[listed(100.0, "USD")], US, Via::List).unwrap();
        rt::advance(60 * 1000).await;
        // The money is not spent on them; the third still waits
        assert_eq!(search_queue().size(), 1);
        assert_eq!((search_held(gone, EU), search_held(listed_now, EU)), (None, None));
        assert_eq!(logger::captured(), []);
    });
}

#[test]
fn a_search_that_fails_is_remembered_and_said_and_one_the_store_cannot_take_is_neither() {
    rt::run_paused(async {
        let world = world();
        logger::capture();
        let id = entry("Search Fails");
        // The search's own state cannot be read: a failure of this search
        database::fail_when(|sql| sql.contains("upstream_state").then(|| Error::new("malformed database row")));
        assert_eq!(search_offers(&catalog::get_by_id(id).unwrap().unwrap(), EU).await, Ok(()));
        database::fail_never();
        let stored = search_held(id, EU).unwrap();
        assert_eq!((stored.offers, stored.failures, stored.retry_in), (None, 1, 86400));
        // Of a failure that is not the search's own, only its kind is said: never a message that may quote what was sent
        assert_eq!(logger::captured(), [(Level::Warn, format!("The web search for the eu price of perfume {id} failed: Other"))]);
        // The database is held by another connection: nothing can be remembered either, and the queue takes it up later
        let other = entry("Search Locked");
        database::fail_when(|sql| sql.contains("upstream_state").then(database::busy));
        assert!(search_offers(&catalog::get_by_id(other).unwrap().unwrap(), EU).await.unwrap_err().is_database_busy());
        // ...as when no search can be made now
        database::fail_never();
        search_rests(&world, 90);
        assert!(search_offers(&catalog::get_by_id(other).unwrap().unwrap(), EU).await.unwrap_err().is_source_busy());
        assert_eq!(search_held(other, EU), None);
        assert_eq!(logger::captured(), []);
    });
}

#[test]
fn what_a_failed_search_says_is_its_own_message_or_only_the_kind_of_any_other_failure() {
    assert_eq!(said(&Error::of(ErrorKind::SearchFailed, "the gateway answered 402")), "the gateway answered 402");
    assert_eq!(said(&Error::new("POST https://gateway.example/v1 with key sk-1234 failed")), "Other");
    assert_eq!(said(&Error::way("request failed: curl: (7)")), "Way");
    assert_eq!(said(&Error::validation("currency: not one of EUR")), "Validation");
}

/// The search's first part is made when the queue calls for it, not when it is first
/// waited for: a search that cannot be made is refused before the queue has given way to
/// anything else.
#[test]
fn a_queued_search_is_begun_when_it_is_queued() {
    rt::run_paused(async {
        let world = world();
        search_rests(&world, 90);
        let id = entry("Begun At Once");
        let run = std::rc::Rc::new(std::cell::Cell::new(0));
        let counted = run.clone();
        database::fail_when(move |sql| {
            if sql.contains("FROM catalog WHERE id = ?") || sql.contains("upstream_state") {
                counted.set(counted.get() + 1);
            }
            None
        });
        search_queue().add(id, EU);
        // The catalog was asked for the perfume and the search's pace for its rest, before anything was waited for
        assert_eq!(run.get(), 2);
        drop(world);
    });
}
