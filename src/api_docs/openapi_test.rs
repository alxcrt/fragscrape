use regex::Regex;
use serde_json::{Value, json};

use super::*;

fn text() -> String {
    js::json(&openapi_spec())
}

#[test]
fn does_not_name_any_upstream_data_source() {
    let text = text().to_lowercase();
    for word in ["parfumo", "fragrantica", "decodo", "scraping"] {
        assert!(!text.contains(word), "{word}");
    }
}

#[test]
fn documents_the_simple_api_only() {
    let spec = openapi_spec();
    let mut paths: Vec<&String> = spec["paths"].as_object().unwrap().keys().collect();
    paths.sort();
    assert_eq!(
        paths,
        [
            "/api/autocomplete",
            "/api/brands/{name}",
            "/api/changes",
            "/api/match",
            "/api/perfumes",
            "/api/perfumes/{id}",
            "/api/perfumes/{id}/prices",
            "/api/prices",
            "/api/rankings",
            "/api/stats",
            "/health",
            "/images/{id}.webp"
        ]
    );
}

#[test]
fn declares_api_key_auth_and_leaves_health_and_images_open() {
    let spec = openapi_spec();
    let key = &spec["components"]["securitySchemes"]["ApiKey"];
    assert_eq!((&key["in"], &key["name"]), (&json!("header"), &json!("X-API-Key")));
    assert_eq!(spec["paths"]["/health"]["get"]["security"], json!([]));
    assert_eq!(spec["paths"]["/images/{id}.webp"]["get"]["security"], json!([]));
}

#[test]
fn only_references_components_that_exist() {
    let spec = openapi_spec();
    let references = Regex::new(r##""#/components/(\w+)/(\w+)""##).unwrap();
    let text = text();
    assert!(references.is_match(&text));
    for found in references.captures_iter(&text) {
        assert!(!spec["components"][&found[1]][&found[2]].is_null(), "{}", &found[0]);
    }
}

/// The description the TypeScript serves (API 2.12.0), and its guide.
fn theirs() -> (Value, String) {
    let golden: Value = serde_json::from_str(include_str!("../../tests/golden/api_docs/documents.json")).unwrap();
    (serde_json::from_str(golden[2]["output"].as_str().unwrap()).unwrap(), golden[1]["output"].as_str().unwrap().to_owned())
}

/// The two descriptions side by side: what ours says that theirs does not (`added`, named
/// by where the addition begins), which descriptions of ours go on after theirs' words
/// (`longer`), and what theirs says that ours does not say as it does (`lost`).
#[derive(Default, Debug)]
struct Compared {
    added: Vec<String>,
    longer: Vec<String>,
    lost: Vec<String>,
}

/// Whether an element of a list of ours stands for this element of theirs: the same name
/// where they have names (a parameter, a tag), the same value where they are plain, and
/// otherwise the same place.
fn counterpart(theirs: &Value, ours: &Value) -> bool {
    match (theirs, ours) {
        (Value::Object(theirs), Value::Object(ours)) => theirs.get("name") == ours.get("name"),
        (Value::Array(_), Value::Array(_)) => true,
        _ => theirs == ours,
    }
}

/// Set `ours` beside `theirs`, which is at `path` under the key `key`. The version and the
/// text above the routes are compared by themselves (the guide has a test of its own).
fn compare(path: &str, key: &str, theirs: &Value, ours: &Value, found: &mut Compared) {
    match (theirs, ours) {
        (Value::Object(theirs), Value::Object(ours)) => {
            for (name, value) in theirs {
                let place = if path.is_empty() { name.clone() } else { format!("{path} > {name}") };
                if place == "info > version" || place == "info > description" {
                    continue;
                }
                match ours.get(name) {
                    Some(ours) => compare(&place, name, value, ours, found),
                    None => found.lost.push(place),
                }
            }
            // Theirs in their order, with ours between them
            let mut rest = ours.keys();
            if !theirs.keys().all(|name| rest.any(|ours| ours == name)) {
                found.lost.push(format!("{path} (the order of its keys)"));
            }
            found.added.extend(
                ours.keys().filter(|name| !theirs.contains_key(*name)).map(|name| if path.is_empty() { name.clone() } else { format!("{path} > {name}") }),
            );
        }
        // An example is a value, not a list of things said
        (Value::Array(theirs), Value::Array(ours)) if key != "example" => {
            let mut wanted = theirs.iter().enumerate().peekable();
            for (at, element) in ours.iter().enumerate() {
                match wanted.peek() {
                    Some((_, theirs)) if counterpart(theirs, element) => {
                        compare(&format!("{path} > {at}"), "", theirs, element, found);
                        wanted.next();
                    }
                    _ => found.added.push(format!("{path} > {at}")),
                }
            }
            found.lost.extend(wanted.map(|(at, _)| format!("{path} > {at} (of theirs)")));
        }
        (Value::String(theirs), Value::String(ours)) if key == "description" && theirs != ours => {
            if ours.starts_with(theirs.as_str()) {
                found.longer.push(path.to_owned())
            } else {
                found.lost.push(path.to_owned())
            }
        }
        _ => {
            if theirs != ours {
                found.lost.push(path.to_owned());
            }
        }
    }
}

fn compared() -> Compared {
    let mut found = Compared::default();
    compare("", "", &theirs().0, &openapi_spec(), &mut found);
    found.added.sort();
    found.longer.sort();
    found
}

#[test]
fn everything_the_typescript_s_document_says_ours_says_in_its_words_and_its_order() {
    let found = compared();
    assert!(found.lost.is_empty(), "{:#?}", found.lost);
    // Above the routes: the version that adds to theirs, and their words before the guide of this version
    let ((theirs, their_guide), ours) = (theirs(), openapi_spec());
    assert_eq!((&theirs["info"]["version"], &ours["info"]["version"]), (&json!("2.12.0"), &json!("3.0.0")));
    let above = theirs["info"]["description"].as_str().unwrap().strip_suffix(their_guide.as_str()).expect("their guide ends their description");
    assert_eq!(ours["info"]["description"], json!(format!("{above}{INTEGRATION_GUIDE}")));
    // What is served is this document, written once
    assert_eq!(document(), text().as_bytes());
    assert_eq!(document().as_ptr(), document().as_ptr());
}

#[test]
fn what_ours_says_more_is_what_api_3_0_adds_and_nothing_else() {
    let found = compared();
    let envelope = "get > responses > 200 > content > application/json > schema > properties";
    let mut added = vec![
        // The new route, its tag and what it answers
        "paths > /api/changes".to_owned(),
        "tags > 4".to_owned(),
        "components > schemas > Changes".to_owned(),
        // On every record
        "components > schemas > Perfume > properties > label".to_owned(),
        "components > schemas > Perfume > properties > picture".to_owned(),
        // On one perfume's prices as on a shelf's entry
        "components > schemas > Prices > properties > pending".to_owned(),
        // Beside `data`
        format!("paths > /api/perfumes > {envelope} > missing"),
        format!("paths > /api/perfumes/{{id}}/prices > {envelope} > pricingRevision"),
        format!("paths > /api/prices > {} > missing", envelope.replacen("get", "post", 1)),
        format!("paths > /api/prices > {} > pricingRevision", envelope.replacen("get", "post", 1)),
        // The header: on every 429 and 503, and on every answer that can say `retryAfter`
        "components > headers".to_owned(),
        "components > responses > TooManyRequests > headers".to_owned(),
        "components > responses > Unavailable > headers".to_owned(),
        "paths > /images/{id}.webp > get > responses > 429 > headers".to_owned(),
        "paths > /health > get > responses > 503 > headers".to_owned(),
        "paths > /api/autocomplete > get > responses > 200 > headers".to_owned(),
        "paths > /api/perfumes > get > responses > 200 > headers".to_owned(),
        "paths > /api/perfumes/{id}/prices > get > responses > 200 > headers".to_owned(),
        "paths > /api/prices > post > responses > 200 > headers".to_owned(),
    ];
    added.sort();
    assert_eq!(found.added, added);
    // Their descriptions that go on, each with a sentence that begins "Since 3.0"
    assert_eq!(
        found.longer,
        ["paths > /api/perfumes > get > description", "paths > /api/perfumes/{id}/prices > get > description", "paths > /api/prices > post > description"]
    );
    let (theirs, ours) = (theirs().0, openapi_spec());
    for (path, method) in [("/api/perfumes", "get"), ("/api/perfumes/{id}/prices", "get"), ("/api/prices", "post")] {
        let (theirs, ours) = (theirs["paths"][path][method]["description"].as_str().unwrap(), ours["paths"][path][method]["description"].as_str().unwrap());
        assert!(ours[theirs.len()..].starts_with(" Since 3.0 "), "{path}");
    }
}

/// The names of what a value written as JSON says.
fn keys<T: serde::Serialize>(value: &T) -> Vec<String> {
    let written: Value = serde_json::from_str(&js::json(value)).unwrap();
    written.as_object().expect("an object").keys().cloned().collect()
}

fn described(schema: &Value) -> Vec<String> {
    schema["properties"].as_object().expect("properties").keys().cloned().collect()
}

#[test]
fn the_additions_are_described_as_the_service_writes_them() {
    use crate::catalog::changes::{Change, Changes, DEFAULT_LIMIT, KINDS, Kinds, MAX_LIMIT};
    use crate::catalog::source::ListingItem;
    use crate::catalog::{catalog, pinned, service};
    let spec = openapi_spec();
    let schemas = &spec["components"]["schemas"];

    // A record's picture and label: what the service writes for a perfume without a picture,
    // and for one whose cut-out is finished
    let (without, finished) = crate::rt::run(async {
        let _db = crate::database::initialize_in_memory();
        catalog::init_catalog().unwrap();
        let perfume = |name: &str, image: Option<&str>| ListingItem {
            path: Some(format!("Kurkdjian/{name}")),
            image: image.map(str::to_owned),
            name: name.to_owned(),
            brand: "Kurkdjian".to_owned(),
            year: Some(2017),
            ..ListingItem::default()
        };
        let record = |id: i64| service::to_item(&catalog::get_by_id(id).unwrap().unwrap(), "https://fragrance.example.com").unwrap();
        let bare = catalog::upsert_item(&perfume("Unseen", None)).unwrap();
        let shown = catalog::upsert_item(&perfume("Baccarat Rouge 540", Some("https://media.example.com/540.jpg"))).unwrap();
        let cutout = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/pinned/files/jest-cutout-254.png")).unwrap();
        pinned::pin_cutout(shown, cutout, "file", None).await.unwrap();
        (record(bare), record(shown))
    });
    let described_picture = &schemas["Perfume"]["properties"]["picture"];
    assert_eq!(described(described_picture), keys(&finished.picture));
    // Without a picture it says the three that are required, and no more
    assert_eq!(json!(keys(&without.picture)), described_picture["required"]);
    assert_eq!((finished.picture.is_final, without.picture.is_final), (true, false));
    assert_eq!(schemas["Perfume"]["properties"]["label"]["type"], "string");
    assert_eq!(finished.label, "Kurkdjian Baccarat Rouge 540 (2017)");
    // The two are the last a record says, after everything API 2.12 said
    let said = keys(&finished);
    assert_eq!(said[said.len() - 2..], ["label", "picture"]);
    assert!(said.iter().all(|key| !schemas["Perfume"]["properties"][key].is_null()), "{said:?}");

    // The changes: the answer's keys, an entry's keys, the kinds and the limits
    let entry = Change { id: 42, kinds: Kinds::of(&["picture"]), seq: 1291 };
    let answer = Changes { changes: vec![entry], cursor: 1291, more: false, reset: true };
    assert_eq!(described(&schemas["Changes"]), keys(&answer));
    assert_eq!(json!(keys(&Changes { reset: false, ..answer.clone() })), schemas["Changes"]["required"]);
    let described_entry = &schemas["Changes"]["properties"]["changes"]["items"];
    assert_eq!(described(described_entry), keys(&entry));
    assert_eq!(described_entry["properties"]["kinds"]["items"]["enum"], json!(KINDS));
    let route = &spec["paths"]["/api/changes"]["get"];
    let limit = &route["parameters"][1];
    assert_eq!(
        (&limit["name"], &limit["schema"]["minimum"], &limit["schema"]["maximum"], &limit["schema"]["default"]),
        (&json!("limit"), &json!(1), &json!(MAX_LIMIT), &json!(DEFAULT_LIMIT))
    );
    assert_eq!(route["parameters"][0]["name"], "since");
    assert_eq!(spec["tags"][4]["name"], route["tags"][0]);

    // Beside `data`, in the order the answers are written in
    let beside = |path: &str, method: &str| described(&spec["paths"][path][method]["responses"]["200"]["content"]["application/json"]["schema"]);
    assert_eq!(beside("/api/prices", "post"), ["success", "data", "incomplete", "retryAfter", "missing", "pricingRevision", "timestamp"]);
    assert_eq!(beside("/api/perfumes/{id}/prices", "get"), ["success", "data", "incomplete", "retryAfter", "pricingRevision", "timestamp"]);
    assert_eq!(beside("/api/perfumes", "get"), ["success", "data", "incomplete", "retryAfter", "missing", "timestamp"]);
    assert_eq!(beside("/api/changes", "get"), ["success", "data", "timestamp"]);
    let revision = &spec["paths"]["/api/prices"]["post"]["responses"]["200"]["content"]["application/json"]["schema"]["properties"]["pricingRevision"];
    assert_eq!(revision["example"], json!(crate::catalog::prices::REVISION));
}

#[test]
fn every_answer_that_tells_to_wait_is_described_with_the_header_that_says_how_long() {
    let spec = openapi_spec();
    let header = json!({ "Retry-After": { "$ref": "#/components/headers/RetryAfter" } });
    let (mut waiting, mut statuses) = (0, 0);
    for (path, methods) in spec["paths"].as_object().unwrap() {
        for (method, route) in methods.as_object().unwrap() {
            let responses = route["responses"].as_object().unwrap();
            // As JavaScript lists them: rising
            let listed: Vec<u16> = responses.keys().map(|status| status.parse().unwrap()).collect();
            assert!(listed.windows(2).all(|pair| pair[0] < pair[1]), "{method} {path}: {listed:?}");
            for (status, answer) in responses {
                let answer = match answer["$ref"].as_str() {
                    Some(named) => &spec["components"]["responses"][named.rsplit('/').next().unwrap()],
                    None => answer,
                };
                let says_when = !answer["content"]["application/json"]["schema"]["properties"]["retryAfter"].is_null();
                if status == "429" || status == "503" || says_when {
                    assert_eq!(answer["headers"], header, "{method} {path} {status}");
                    waiting += usize::from(says_when);
                    statuses += usize::from(!says_when);
                } else {
                    assert!(answer["headers"].is_null(), "{method} {path} {status}");
                }
            }
        }
    }
    // Suggestions, the batch of records and both price answers; a 429 of every route but the health check, a 503 of three
    assert_eq!((waiting, statuses), (4, 15));
    assert_eq!(spec["components"]["headers"]["RetryAfter"]["schema"]["type"], "integer");
}
