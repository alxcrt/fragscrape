//! tests/catalog/webSearch.test.ts 624–680, test for test: "a shelf and the API", the two
//! tests of the web price search that go through the routes.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use futures::FutureExt;
use futures::future::{LocalBoxFuture, Shared};
use indexmap::IndexMap;
use serde_json::{Value, json};

use super::{World, assert_holds, no_image_worker, settings_with_search, world_with};
use crate::catalog::markets::Market;
use crate::catalog::prices::{self, Held, Via};
use crate::catalog::source::ListingItem;
use crate::catalog::upstream::{PageResponse, transport};
use crate::catalog::web_discovery::{self, Failure, Searched, WebAsk, address};
use crate::catalog::{catalog, service};
use crate::database::StoredPerfume;
use crate::types::{Gender, Perfume};
use crate::{js, logger, rt};

/// What a search answers for one perfume
type Finder = Rc<dyn Fn() -> LocalBoxFuture<'static, Result<Searched, Failure>>>;

/// What the stand-ins answer from, and what they were asked.
#[derive(Default)]
struct Web {
    /// Every offers page asked for, with the market it was asked of: through the proxy is the EU
    asked: RefCell<Vec<(Market, String)>>,
    /// The offers pages of each market, by the perfume's path
    pages: RefCell<HashMap<(Market, String), String>>,
    /// What the search answers, per perfume name; and every search made
    on_the_web: RefCell<HashMap<String, Finder>>,
    searched: RefCell<Vec<WebAsk>>,
    /// The shops' own pages, by address
    bodies: RefCell<HashMap<String, String>>,
    /// Readings a test holds back. Each is let go when its test ends
    held: RefCell<Vec<Option<rt::Resolve<()>>>>,
}

struct Shelf {
    world: World,
    web: Rc<Web>,
}

fn card(shop: &str, price: &str, size: &str, product: &str, sign: &str) -> String {
    let (whole, part) = price.split_once('.').unwrap_or((price, "undefined"));
    let link = js::encode_uri_component(&format!("https://www.{shop}/{product}.html"));
    format!(
        r#"<div class="col">
  <a href="https://www.awin1.com/cread.php?awinmid=1&url={link}" class="card" target="_blank">
  <img src="https://img.parfumo.de/programs/20.png" class="prog_img" alt="{shop}">
  <div class="price pblue bold"><span class="price-split"><span class="price-int">{whole}</span><span class="price-sup">{part}<span class="price-cur">{sign}</span></span></span> <span class="label_a small ml-0-5">{size}</span></div>
  </a></div>"#
    )
}

fn offers_page(cards: &[String]) -> String {
    let grid = if cards.is_empty() { "No offers found".to_owned() } else { format!(r#"<div class="prices-grid mt-0-5 mb-4">{}</div>"#, cards.concat()) };
    format!("<html><head><title>X by Dior Preise</title></head><body><div class=\"prices-header-actions\"></div>\n  {grid}</body></html>")
}

fn slug(name: &str) -> String {
    format!("dior-{}-eau-de-toilette", name.to_lowercase().replace(' ', "-"))
}

/// German shops' list: 100 ml at 96 and 102.99
fn eu_shops(name: &str) -> String {
    offers_page(&[card("douglas.de", "96.00", "100 ml", &slug(name), "€"), card("flaconi.de", "102.99", "100 ml", &slug(name), "€")])
}

fn rates_file() -> String {
    let others: String = "JPY BGN CZK DKK GBP HUF PLN SEK CHF ISK NOK TRY AUD BRL CAD CNY HKD IDR"
        .split(' ')
        .map(|code| format!("<Cube currency='{code}' rate='2'/>"))
        .collect();
    format!("<Cube><Cube time='2026-12-01'><Cube currency='USD' rate='1.2500'/><Cube currency='RON' rate='5.0000'/>{others}</Cube></Cube>")
}

/// A synthetic product page, separate from the discovery result.
struct BottlePage {
    url: String,
    title: String,
    ml: f64,
    price: f64,
}

fn listing(shop: &str, name: &str, price: f64) -> BottlePage {
    BottlePage { url: format!("https://{shop}/{}-100ml", slug(name)), title: format!("Dior {name} Eau de Toilette 100 ml"), ml: 100.0, price }
}

fn answered(status: u16, body: &str) -> PageResponse {
    PageResponse { status, body: body.to_owned(), redirect: String::new() }
}

/// The path of the perfume an offers page is asked for (`/\/Perfumes\/([^?]+)\/prices\?/`)
fn offers_path(url: &str) -> Option<&str> {
    let after = url.split_once("/Perfumes/")?.1;
    let (path, _) = after.split_once("/prices?")?;
    (!path.is_empty() && !path.contains('?')).then_some(path)
}

fn set_up() -> Shelf {
    // A way to the EU's shops, and a key for the search: both markets' lists can be read, and the web can be asked
    let world = world_with(settings_with_search());
    service::stored_perfume_stand_in(|_| Some(StoredPerfume { perfume: Perfume::default(), age_seconds: 0.0 }));
    no_image_worker();
    let web = Rc::new(Web::default());
    crate::catalog::web_pages::lookup_stand_in(|_| std::future::ready(Ok(vec![std::net::Ipv4Addr::new(93, 184, 216, 34).into()])));
    {
        let web = Rc::clone(&web);
        crate::catalog::web_pages::get_stand_in(move |url, _| {
            let answer = if url.ends_with("/robots.txt") {
                Ok(answered(404, ""))
            } else {
                web.bodies.borrow().get(&url).map(|body| answered(200, body)).ok_or_else(|| crate::errors::Error::new("connect ECONNREFUSED"))
            };
            std::future::ready(answer)
        });
    }
    service::forget_fake_pages();
    service::forget_queued_offers();
    {
        let web = Rc::clone(&web);
        transport::stand_in(move |url, request| {
            let answer = (|| {
                if url.ends_with("/robots.txt") {
                    return answered(404, "");
                }
                if let Some(body) = web.bodies.borrow().get(&url) {
                    return answered(200, body);
                }
                if url.contains("ecb.europa.eu") {
                    return answered(200, &rates_file());
                }
                let Some(path) = offers_path(&url) else { return answered(404, "") };
                let market = if request.proxy.is_some() { Market::Eu } else { Market::Us };
                web.asked.borrow_mut().push((market, path.to_owned()));
                match web.pages.borrow().get(&(market, path.to_owned())) {
                    Some(page) => answered(200, page),
                    None => answered(404, ""),
                }
            })();
            std::future::ready(Ok(answer))
        });
    }
    {
        let web = Rc::clone(&web);
        web_discovery::leads_stand_in(move |ask: WebAsk| {
            web.searched.borrow_mut().push(ask.clone());
            let finder = web.on_the_web.borrow().get(&ask.sold.name).cloned();
            match finder {
                Some(finder) => finder(),
                None => std::future::ready(Ok(web.found(&[]))).boxed_local(),
            }
        });
    }
    // `jest.spyOn(logger, 'warn').mockImplementation(() => logger)`
    logger::capture();
    Shelf { world, web }
}

impl Web {
    /// What a search answers that found these pages: each is then a page its shop has
    fn found(&self, offers: &[BottlePage]) -> Searched {
        for offer in offers {
            let product = json!({
                "@type": "Product", "name": offer.title, "brand": "Dior",
                "offers": { "@type": "Offer", "size": format!("{} ml", js::json(&offer.ml)), "price": offer.price, "priceCurrency": "EUR", "availability": "https://schema.org/InStock" },
            });
            self.bodies.borrow_mut().insert(offer.url.clone(), format!(r#"<script type="application/ld+json">{}</script>"#, js::json(&product)));
        }
        Searched {
            pages: IndexMap::new(),
            addresses: offers.iter().filter_map(|offer| address(&offer.url)).collect(),
            searches: Some(1),
            ..Searched::default()
        }
    }

    /// A reading a test holds back: `slow` ends when `let_go` is called, or when the test ends
    fn held_back(&self) -> (Shared<LocalBoxFuture<'static, ()>>, usize) {
        let (let_go, slow) = rt::deferred::<()>();
        let mut held = self.held.borrow_mut();
        held.push(Some(let_go));
        (slow.boxed_local().shared(), held.len() - 1)
    }
}

impl Shelf {
    fn entry(&self, name: &str) -> i64 {
        catalog::upsert_item(&ListingItem {
            path: Some(format!("Dior/{name}")),
            name: name.to_owned(),
            brand: "Dior".to_owned(),
            year: Some(2015),
            gender: Some(Gender::Male),
            rating: Some(8.0),
            votes: Some(100),
            ..ListingItem::default()
        })
        .unwrap()
    }

    /// A perfume neither market's list carries
    fn unlisted(&self, name: &str) -> i64 {
        let id = self.entry(name);
        for market in [Market::Eu, Market::Us] {
            self.web.pages.borrow_mut().insert((market, format!("Dior/{name}")), offers_page(&[]));
        }
        id
    }

    /// The search for `name` waits for `slow`, then finds the perfume at one shop for 70
    fn found_slowly(&self, name: &'static str, slow: Shared<LocalBoxFuture<'static, ()>>) {
        let web = Rc::clone(&self.web);
        let finder: Finder = Rc::new(move || {
            let (web, slow) = (Rc::clone(&web), slow.clone());
            async move {
                slow.await;
                Ok(web.found(&[listing("shop.example", name, 70.0)]))
            }
            .boxed_local()
        });
        self.web.on_the_web.borrow_mut().insert(name.to_owned(), finder);
    }

    /// Let the held reading at `place` go
    fn let_go(&self, place: usize) {
        let held = self.web.held.borrow_mut().get_mut(place).and_then(Option::take);
        if let Some(let_go) = held {
            let_go.resolve(());
        }
    }

    async fn shelf_of(&self, ids: &[i64]) -> Value {
        let items: Vec<Value> = ids.iter().map(|id| json!({ "id": id })).collect();
        self.world.post("/api/prices", &json!({ "items": items, "currency": "EUR" })).await.body_json()
    }

    async fn one(&self, id: i64) -> Value {
        self.world.get(&format!("/api/perfumes/{id}/prices?currency=EUR")).await.body_json()
    }

    /// The file's `afterEach`: every held reading is let go, and the test ends only once
    /// nothing is in flight
    async fn done(self) {
        for let_go in self.web.held.take().into_iter().flatten() {
            let_go.resolve(());
        }
        service::offers_idle().await;
    }
}

/// What a search stored of a perfume's offers
fn web_row(id: i64) -> Option<Held> {
    prices::held(id, Market::Eu, Via::Search).unwrap()
}

fn read(id: i64, market: Market, via: Via) -> bool {
    prices::held(id, market, via).unwrap().is_some_and(|held| held.offers.is_some())
}

/// Wait until `done` says so, up to ten seconds
async fn until(done: impl Fn() -> bool) {
    for _ in 0..2000 {
        if done() {
            break;
        }
        rt::sleep(5).await;
    }
    assert!(done());
}

#[test]
fn a_perfume_being_searched_for_is_pending_on_a_shelf_with_when_to_ask_again_and_then_answers_like_any_other() {
    rt::run(async {
        let shelf = set_up();
        let (id, listed) = (shelf.unlisted("Web Shelf"), shelf.entry("Shelf Listed"));
        shelf.web.pages.borrow_mut().insert((Market::Eu, "Dior/Shelf Listed".to_owned()), eu_shops("Shelf Listed"));
        let (slow, held) = shelf.web.held_back();
        shelf.found_slowly("Web Shelf", slow);
        // A shelf waits for nothing: the EU's lists are read first
        assert_holds(&shelf.shelf_of(&[id, listed]).await["data"], &json!([{ "id": id, "pending": true }, { "id": listed, "pending": true }]));
        until(|| read(id, Market::Eu, Via::List) && read(listed, Market::Eu, Via::List)).await;
        // ...then the US shops' list of the one the EU's shops do not carry
        assert_holds(&shelf.shelf_of(&[id, listed]).await["data"], &json!([{ "id": id, "pending": true }, { "id": listed, "market": "eu", "via": "list" }]));
        until(|| read(id, Market::Us, Via::List)).await;
        assert!(shelf.web.searched.borrow().is_empty());
        // ...and only then the web: pending while the search runs, with when to ask again
        let third = shelf.shelf_of(&[id, listed]).await;
        assert_holds(&third["data"], &json!([{ "id": id, "pending": true, "estimate": null }, { "id": listed, "via": "list" }]));
        assert_holds(&third, &json!({ "incomplete": true, "retryAfter": 60 }));
        until(|| shelf.web.searched.borrow().len() == 1).await;
        shelf.let_go(held);
        until(|| web_row(id).is_some_and(|held| held.offers.is_some())).await;
        let fourth = shelf.shelf_of(&[id, listed]).await;
        assert_holds(
            &fourth["data"],
            &json!([{ "id": id, "market": "eu", "via": "search", "estimate": { "price": 70, "basis": "shops", "shops": 1 } }, { "id": listed, "via": "list" }]),
        );
        assert!(fourth["data"][0].get("pending").is_none(), "{fourth}");
        assert!(fourth.get("incomplete").is_none(), "{fourth}");
        // One perfume asked for by itself says the same
        let one = shelf.one(id).await;
        assert_holds(&one, &json!({ "success": true, "data": { "via": "search", "market": "eu", "listed": true } }));
        assert!(one.get("incomplete").is_none(), "{one}");
        shelf.done().await;
    });
}

#[test]
fn asked_for_by_itself_while_the_search_runs_not_final_to_be_asked_again_in_45_seconds() {
    rt::run(async {
        let shelf = set_up();
        let id = shelf.unlisted("Web Single");
        let (slow, held) = shelf.web.held_back();
        shelf.found_slowly("Web Single", slow);
        let first = shelf.one(id).await;
        assert_holds(&first, &json!({ "incomplete": true, "retryAfter": 45, "data": { "estimate": null } }));
        // Asked again while it runs: still one search
        shelf.one(id).await;
        rt::sleep(20).await;
        assert_eq!(shelf.web.searched.borrow().len(), 1);
        shelf.let_go(held);
        until(|| web_row(id).is_some_and(|held| held.offers.is_some())).await;
        shelf.done().await;
    });
}
