use http::header::{CACHE_CONTROL, CONTENT_TYPE, LOCATION};
use http::{Method, StatusCode};
use serde_json::Value;

use super::*;
use crate::http::Trust;
use crate::rt;

fn golden(name: &str) -> String {
    let golden: Vec<Value> = serde_json::from_str(include_str!("../../tests/golden/api_docs/swagger.json")).unwrap();
    golden.iter().find(|case| case["input"] == name).unwrap()["output"].as_str().unwrap().to_owned()
}

fn app() -> App {
    let mut app = App::new(Trust::None);
    routes(&mut app);
    app
}

fn ask(app: &App, request: Request) -> Response {
    rt::run(async { app.handle(request).await })
}

/// The files the page names as lying beside it.
fn named_by_the_page() -> Vec<&'static str> {
    PAGE.split("=\"./").skip(1).filter_map(|rest| rest.split('"').next()).collect()
}

/// The document the TypeScript serves (API 2.12.0), as text.
fn their_document() -> String {
    let documents: Vec<Value> = serde_json::from_str(include_str!("../../tests/golden/api_docs/documents.json")).unwrap();
    documents[2]["output"].as_str().unwrap().to_owned()
}

#[test]
fn the_page_and_its_script_are_those_swagger_ui_express_made() {
    assert_eq!(PAGE, golden("page"));
    // The script as swagger-ui-express writes it: given the TypeScript's document, it is the
    // TypeScript's script to the byte. Ours is the same script around this version's document
    assert_eq!(script_of(serde_json::from_str(&their_document()).unwrap()), golden("swagger-ui-init.js"));
    assert_eq!(script(), script_of(openapi::openapi_spec()));
    assert!(script().contains("\"version\": \"3.0.0\"") && script().contains("\"/api/changes\": {"));
}

#[test]
fn the_page_is_a_folder_and_says_so_to_who_asks_for_it_otherwise() {
    let app = app();
    let moved = ask(&app, Request::get("/docs"));
    assert_eq!((moved.status, moved.header(LOCATION)), (StatusCode::MOVED_PERMANENTLY, Some("/docs/")));
    assert_eq!(ask(&app, Request::get("/docs?url=x")).header(LOCATION), Some("/docs/?url=x"));
    let page = ask(&app, Request::get("/docs/"));
    assert_eq!((page.status, page.header(CONTENT_TYPE), page.text()), (StatusCode::OK, Some("text/html; charset=utf-8"), PAGE));
    assert_eq!(page.header(CACHE_CONTROL), Some("no-cache"));
    assert!(page.text().contains("<title>Fragrance API</title>"));
    assert!(page.text().contains(".swagger-ui .topbar { display: none }"));
    // Nothing in it is a script written into the page: the policy every answer carries would not run it
    assert!(PAGE.match_indices("<script").all(|(at, _)| PAGE[at..].starts_with("<script src=\"./")));
    assert!(!PAGE.contains(" onload=") && !PAGE.contains("javascript:"));
}

#[test]
fn the_page_loads_its_files_the_way_it_came_itself() {
    let app = app();
    // The policy of every answer, but for the one directive that would send a browser to
    // https for the files of a page that came over http
    let policy = ask(&app, Request::get("/docs/")).header("content-security-policy").map(str::to_owned);
    assert_eq!(policy.map(|policy| format!("{policy};upgrade-insecure-requests")).as_deref(), Some(CONTENT_SECURITY_POLICY_VALUE));
    assert!(page_policy().contains("script-src 'self';") && page_policy().contains("default-src 'self';"));
    // Everything else says what every answer says
    for other in ["/docs", "/docs/swagger-ui-init.js", "/docs/swagger-ui.css", "/openapi.json", "/docs/nothing"] {
        assert_eq!(ask(&app, Request::get(other)).header("content-security-policy"), Some(CONTENT_SECURITY_POLICY_VALUE), "{other}");
    }
    assert_eq!(ask(&app, Request::get("/docs/").with_header("if-none-match", "*")).status, 304);
}

#[test]
fn every_file_the_page_names_is_served() {
    let app = app();
    let named = named_by_the_page();
    assert_eq!(
        named,
        ["swagger-ui.css", "favicon-32x32.png", "favicon-16x16.png", "swagger-ui-bundle.js", "swagger-ui-standalone-preset.js", "swagger-ui-init.js"]
    );
    for name in named {
        let file = ask(&app, Request::get(&format!("/docs/{name}")));
        assert_eq!(file.status, 200, "{name}");
        assert!(file.body.len() > 500, "{name}");
        let kind = match name.rsplit('.').next() {
            Some("css") => "text/css; charset=utf-8",
            Some("js") => "application/javascript; charset=utf-8",
            _ => "image/png",
        };
        assert_eq!(file.header(CONTENT_TYPE), Some(kind), "{name}");
        // A browser that holds the file is told so, and sent nothing
        let tag = file.header(ETAG).unwrap();
        assert!(tag.starts_with('"') && tag.ends_with('"') && tag.len() == 18, "{tag}");
        let held = ask(&app, Request::get(&format!("/docs/{name}")).with_header("if-none-match", tag));
        assert_eq!((held.status.as_u16(), held.body.len(), held.header(ETAG)), (304, 0, Some(tag)), "{name}");
        let head = ask(&app, Request::new(Method::HEAD, &format!("/docs/{name}")));
        assert_eq!((head.status.as_u16(), head.body.len(), head.header("content-length")), (200, 0, Some(file.body.len().to_string().as_str())), "{name}");
        let cache = if name == "swagger-ui-init.js" { "no-cache" } else { "public, max-age=86400" };
        assert_eq!(file.header(CACHE_CONTROL), Some(cache), "{name}");
    }
    assert_eq!(ask(&app, Request::get("/docs/swagger-ui-init.js")).text(), script());
    // The scripts say where their licences are, and there they are
    for script in ["swagger-ui-bundle.js", "swagger-ui-standalone-preset.js"] {
        let body = ask(&app, Request::get(&format!("/docs/{script}")));
        assert!(body.text().contains(&format!("{script}.LICENSE.txt")));
        let licence = ask(&app, Request::get(&format!("/docs/{script}.LICENSE.txt")));
        assert_eq!((licence.status.as_u16(), licence.header(CONTENT_TYPE)), (200, Some("text/plain; charset=utf-8")));
    }
    // What the page does not need is not there
    for missing in ["/docs/swagger-ui-bundle.js.map", "/docs/package.json", "/docs/index.html", "/docs/LICENSE", "/docs/other"] {
        assert_eq!(ask(&app, Request::get(missing)).status, 404, "{missing}");
    }
}

#[test]
fn the_files_of_swagger_ui_are_kept_with_their_licence() {
    assert!(include_str!("../../assets/swagger-ui/LICENSE").contains("Apache License"));
    assert!(include_str!("../../assets/swagger-ui/NOTICE").contains("SmartBear"));
    // Two files have the same tag only when they are the same
    let tags: std::collections::BTreeSet<_> = FILES.iter().map(|(_, _, body)| tag_of(body)).collect();
    assert_eq!(tags.len(), FILES.len());
}

#[test]
fn the_document_is_served_as_it_is() {
    let app = app();
    let document = ask(&app, Request::get("/openapi.json"));
    assert_eq!(document.status, 200);
    assert_eq!(document.header(CONTENT_TYPE), Some("application/json; charset=utf-8"));
    assert_eq!(document.header(CACHE_CONTROL), Some("no-cache"));
    // Written as `JSON.stringify` writes it (openapi_test.rs sets it beside the TypeScript's)
    assert_eq!(document.body, openapi::document());
    assert_eq!(document.text(), crate::js::json(&openapi::openapi_spec()));
    // The TypeScript's own document comes out of the same writing as the TypeScript wrote it
    let theirs: Value = serde_json::from_str(&their_document()).unwrap();
    assert_eq!(crate::js::json(&theirs), their_document());
    let tag = document.header(ETAG).unwrap().to_owned();
    assert_eq!(ask(&app, Request::get("/openapi.json").with_header("if-none-match", &tag)).status, 304);
    assert_eq!(ask(&app, Request::get("/openapi.json").with_header("if-none-match", "\"another\"")).status, 200);
}

#[test]
fn json_is_written_out_as_javascript_writes_it_with_two_spaces() {
    let written = |value: Value| {
        let mut out = String::new();
        pretty(&value, 0, &mut out);
        out
    };
    assert_eq!(
        written(serde_json::json!({ "a": [1, 2.5, "x\"y"], "b": {}, "c": [], "d": { "e": null, "f": true } })),
        "{\n  \"a\": [\n    1,\n    2.5,\n    \"x\\\"y\"\n  ],\n  \"b\": {},\n  \"c\": [],\n  \"d\": {\n    \"e\": null,\n    \"f\": true\n  }\n}"
    );
    assert_eq!(written(serde_json::json!(8.0)), "8");
    assert_eq!(written(serde_json::json!([])), "[]");
}
