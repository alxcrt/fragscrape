//! tests/api/match.test.ts, test for test: the bottle size in a matched text.

use serde_json::{Value, json};

use super::{Pages, World, answer_pages, assert_holds, no_image_worker, no_page, world};
use crate::catalog::source::ListingItem;
use crate::catalog::{catalog, service};
use crate::database::StoredPerfume;
use crate::http::Request;
use crate::types::Perfume;
use crate::{js, rt};

/// The catalogue of the file's `beforeAll`: one perfume, and no source that answers.
fn set_up() -> World {
    let world = world();
    // Details count as stored and fresh: a match starts no background refresh in these tests
    service::stored_perfume_stand_in(|_| Some(StoredPerfume { perfume: Perfume::default(), age_seconds: 0.0 }));
    no_image_worker();
    aventus();
    // No source answers in these tests: the catalog is all there is
    answer_pages(&Pages::default(), |_| no_page());
    world
}

fn aventus() -> i64 {
    catalog::upsert_item(&ListingItem {
        path: Some("Creed/Aventus".to_owned()),
        name: "Aventus".to_owned(),
        brand: "Creed".to_owned(),
        year: Some(2010),
        rating: Some(8.4),
        votes: Some(9000),
        ..ListingItem::default()
    })
    .unwrap()
}

/// What a text is matched to (`data` of `GET /api/match`)
async fn get(world: &World, text: &str) -> Value {
    world.get(&format!("/api/match?text={}", js::encode_uri_component(text))).await.body_json()["data"].take()
}

/// `data` of `POST /api/match`
async fn post(world: &World, body: Value) -> Value {
    world.post("/api/match", &body).await.body_json()["data"].take()
}

#[test]
fn comes_back_in_millilitres_beside_the_match_so_that_its_price_can_be_asked_for() {
    rt::run(async {
        let world = set_up();
        let answer = get(&world, "CREED AVENTUS eau de parfum 100ml vaporisateur").await;
        assert_holds(&answer["match"], &json!({ "name": "Aventus", "brand": "Creed" }));
        assert_eq!(answer["ml"], json!(100));
        assert_eq!(post(&world, json!({ "text": "Creed Aventus 1.7 FL.OZ." })).await["ml"], json!(50));
    });
}

#[test]
fn is_null_when_the_text_names_none_and_does_not_depend_on_a_perfume_being_found() {
    rt::run(async {
        let world = set_up();
        let plain = get(&world, "Creed Aventus").await;
        assert_holds(&plain["match"], &json!({ "name": "Aventus" }));
        assert_eq!(plain["ml"], Value::Null);
        let unknown = get(&world, "zzqqxxyy 50 ml").await;
        assert_eq!(unknown["match"], Value::Null);
        assert_eq!(unknown["ml"], json!(50));
    });
}

/// (Refused before anything is asked of the service: this one needs none of the set-up's stand-ins.)
#[test]
fn is_not_asked_of_a_request_that_is_refused_which_says_what_is_wrong_with_it() {
    rt::run(async {
        let world = world();
        aventus();
        let refused = async |body: Value| world.ask(Request::post("/api/match").with_json(&body)).await.body_json();
        // One text or several: the fault named is that of the form sent, not "the other form's field is missing"
        let limit = refused(json!({ "text": "Creed Aventus", "limit": 1.5 })).await;
        assert_holds(&limit, &json!({ "success": false, "code": "invalid_request" }));
        assert!(limit["error"].as_str().unwrap().starts_with("limit: "), "{limit}");
        let texts = refused(json!({ "texts": vec!["Creed Aventus"; 21] })).await;
        assert_holds(&texts, &json!({ "success": false, "code": "invalid_request" }));
        assert!(texts["error"].as_str().unwrap().starts_with("texts: "), "{texts}");
        assert_holds(&refused(json!({})).await, &json!({ "success": false, "code": "invalid_request" }));
    });
}

#[test]
fn is_read_for_each_text_of_a_shelf() {
    rt::run(async {
        let world = set_up();
        let shelf = post(&world, json!({ "texts": ["Creed Aventus 100 ml", "Creed Aventus", "Creed Aventus set 100 ml + 10 ml"] })).await;
        let read: Vec<Value> = shelf.as_array().unwrap().iter().map(|result| json!([result["text"], result["match"]["name"], result["ml"]])).collect();
        assert_eq!(
            read,
            [
                json!(["Creed Aventus 100 ml", "Aventus", 100]),
                json!(["Creed Aventus", "Aventus", null]),
                json!(["Creed Aventus set 100 ml + 10 ml", "Aventus", null])
            ]
        );
    });
}
