//! Stats use the stored catalog and counts, with a private cache header.

use http::header::CACHE_CONTROL;
use rusqlite::params;
use serde_json::json;

use super::{assert_holds, listed, world};
use crate::catalog::catalog;
use crate::{clock, rt};

#[test]
fn answers_before_any_count_has_been_read_with_what_the_catalog_holds() {
    rt::run(async {
        let world = world();
        catalog::upsert_item(&listed("Creed/aventus", "Aventus", "Creed", 2010)).unwrap();
        let response = world.get("/api/stats").await;
        assert_eq!(response.status, 200);
        assert_eq!(response.header(CACHE_CONTROL), Some("private, max-age=3600"));
        assert_holds(&response.body_json(), &json!({ "success": true, "data": { "world": null, "catalog": { "perfumes": 1, "brands": 1, "images": 0 } } }));
    });
}

#[test]
fn answers_from_the_stored_counts_with_no_request_to_a_source() {
    rt::run(async {
        let world = world();
        let first = json!({ "perfumes": 240_056, "brands": 15_071, "years": { "2025": 13_239, "2024": 11_187 } });
        let read_at = clock::from_parts(2026, 11, 29, 0, 0, 0, 0).unwrap() / 1000;
        world.db.run("INSERT INTO source_counts (source, data, fetched_at) VALUES (?, ?, ?)", params!["first", first.to_string(), read_at]).unwrap();
        let body = world.get("/api/stats").await.body_json();
        assert_holds(&body["data"]["world"], &json!({ "asOf": "2026-11-29", "perfumes": 240_056, "brands": 15_071, "gender": null, "notes": [] }));
        let requests = world.db.get("SELECT COUNT(*) FROM upstream_requests", [], |row| row.get::<_, i64>(0)).unwrap();
        assert_eq!(requests, Some(0));
    });
}
