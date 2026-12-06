//! The documentation as pages: Swagger UI with the API's document in it (`/docs/`), and the
//! document by itself (`/openapi.json`). Public; requests made from the page still need an
//! API key.
//!
//! The page and its script are the ones swagger-ui-express made with the options of
//! index.ts (the site's title, no top bar, the key kept between visits, "Try it out"
//! open). The files they load are Swagger UI's own (assets/swagger-ui, from
//! swagger-ui-dist 5.36.0, with its licence), and are part of the binary.
//!
//! The page runs under the policy every answer carries ([`crate::http::security`]): its
//! scripts and styles are files of this service, and nothing in it is written inline but
//! styles, which the policy allows. One directive of that policy is left out for the page:
//! `upgrade-insecure-requests` makes a browser ask for the page's files over https also
//! when the page itself came over plain http from a named host (a development machine, a
//! private network), where nothing answers https, and the page stays empty. Over https the
//! directive changes nothing, the files being named beside the page.

use std::cell::OnceCell;

use bytes::Bytes;
use http::HeaderValue;
use http::header::{CONTENT_SECURITY_POLICY, ETAG};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::openapi;
use crate::errors::Result;
use crate::http::security::CONTENT_SECURITY_POLICY_VALUE;
use crate::http::{App, Request, Response};
use crate::js;

/// The page, as swagger-ui-express writes it
const PAGE: &str = r##"
<!-- HTML for static distribution bundle build -->
<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="UTF-8">
  
  <title>Fragrance API</title>
  <link rel="stylesheet" type="text/css" href="./swagger-ui.css" >
  <link rel="icon" type="image/png" href="./favicon-32x32.png" sizes="32x32" /><link rel="icon" type="image/png" href="./favicon-16x16.png" sizes="16x16" />
  <style>
    html
    {
      box-sizing: border-box;
      overflow: -moz-scrollbars-vertical;
      overflow-y: scroll;
    }
    *,
    *:before,
    *:after
    {
      box-sizing: inherit;
    }

    body {
      margin:0;
      background: #fafafa;
    }
  </style>
</head>

<body>

<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" style="position:absolute;width:0;height:0">
  <defs>
    <symbol viewBox="0 0 20 20" id="unlocked">
      <path d="M15.8 8H14V5.6C14 2.703 12.665 1 10 1 7.334 1 6 2.703 6 5.6V6h2v-.801C8 3.754 8.797 3 10 3c1.203 0 2 .754 2 2.199V8H4c-.553 0-1 .646-1 1.199V17c0 .549.428 1.139.951 1.307l1.197.387C5.672 18.861 6.55 19 7.1 19h5.8c.549 0 1.428-.139 1.951-.307l1.196-.387c.524-.167.953-.757.953-1.306V9.199C17 8.646 16.352 8 15.8 8z"></path>
    </symbol>

    <symbol viewBox="0 0 20 20" id="locked">
      <path d="M15.8 8H14V5.6C14 2.703 12.665 1 10 1 7.334 1 6 2.703 6 5.6V8H4c-.553 0-1 .646-1 1.199V17c0 .549.428 1.139.951 1.307l1.197.387C5.672 18.861 6.55 19 7.1 19h5.8c.549 0 1.428-.139 1.951-.307l1.196-.387c.524-.167.953-.757.953-1.306V9.199C17 8.646 16.352 8 15.8 8zM12 8H8V5.199C8 3.754 8.797 3 10 3c1.203 0 2 .754 2 2.199V8z"/>
    </symbol>

    <symbol viewBox="0 0 20 20" id="close">
      <path d="M14.348 14.849c-.469.469-1.229.469-1.697 0L10 11.819l-2.651 3.029c-.469.469-1.229.469-1.697 0-.469-.469-.469-1.229 0-1.697l2.758-3.15-2.759-3.152c-.469-.469-.469-1.228 0-1.697.469-.469 1.228-.469 1.697 0L10 8.183l2.651-3.031c.469-.469 1.228-.469 1.697 0 .469.469.469 1.229 0 1.697l-2.758 3.152 2.758 3.15c.469.469.469 1.229 0 1.698z"/>
    </symbol>

    <symbol viewBox="0 0 20 20" id="large-arrow">
      <path d="M13.25 10L6.109 2.58c-.268-.27-.268-.707 0-.979.268-.27.701-.27.969 0l7.83 7.908c.268.271.268.709 0 .979l-7.83 7.908c-.268.271-.701.27-.969 0-.268-.269-.268-.707 0-.979L13.25 10z"/>
    </symbol>

    <symbol viewBox="0 0 20 20" id="large-arrow-down">
      <path d="M17.418 6.109c.272-.268.709-.268.979 0s.271.701 0 .969l-7.908 7.83c-.27.268-.707.268-.979 0l-7.908-7.83c-.27-.268-.27-.701 0-.969.271-.268.709-.268.979 0L10 13.25l7.418-7.141z"/>
    </symbol>


    <symbol viewBox="0 0 24 24" id="jump-to">
      <path d="M19 7v4H5.83l3.58-3.59L8 6l-6 6 6 6 1.41-1.41L5.83 13H21V7z"/>
    </symbol>

    <symbol viewBox="0 0 24 24" id="expand">
      <path d="M10 18h4v-2h-4v2zM3 6v2h18V6H3zm3 7h12v-2H6v2z"/>
    </symbol>

  </defs>
</svg>

<div id="swagger-ui"></div>

<script src="./swagger-ui-bundle.js"> </script>
<script src="./swagger-ui-standalone-preset.js"> </script>
<script src="./swagger-ui-init.js"> </script>



<style>
  .swagger-ui .topbar .download-url-wrapper { display: none } .swagger-ui .topbar { display: none }
</style>
</body>

</html>
"##;

/// The page's script up to the options it is given ...
const SCRIPT_BEFORE: &str = r##"
window.onload = function() {
  // Build a system
  var url = window.location.search.match(/url=([^&]+)/);
  if (url && url.length > 1) {
    url = decodeURIComponent(url[1]);
  } else {
    url = window.location.origin;
  }
  "##;

/// ... and from there on
const SCRIPT_AFTER: &str = r##"
  url = options.swaggerUrl || url
  var urls = options.swaggerUrls
  var customOptions = options.customOptions
  var spec1 = options.swaggerDoc
  var swaggerOptions = {
    spec: spec1,
    url: url,
    urls: urls,
    dom_id: '#swagger-ui',
    deepLinking: true,
    presets: [
      SwaggerUIBundle.presets.apis,
      SwaggerUIStandalonePreset
    ],
    plugins: [
      SwaggerUIBundle.plugins.DownloadUrl
    ],
    layout: "StandaloneLayout"
  }
  for (var attrname in customOptions) {
    swaggerOptions[attrname] = customOptions[attrname];
  }
  var ui = SwaggerUIBundle(swaggerOptions)

  if (customOptions.oauth) {
    ui.initOAuth(customOptions.oauth)
  }

  if (customOptions.preauthorizeApiKey) {
    const key = customOptions.preauthorizeApiKey.authDefinitionKey;
    const value = customOptions.preauthorizeApiKey.apiKeyValue;
    if (!!key && !!value) {
      const pid = setInterval(() => {
        const authorized = ui.preauthorizeApiKey(key, value);
        if(!!authorized) clearInterval(pid);
      }, 500)

    }
  }

  if (customOptions.authAction) {
    ui.authActions.authorize(customOptions.authAction)
  }

  window.ui = ui
}
"##;

/// How long a browser may keep a file of Swagger UI without asking again. The files change
/// only with a new version of the service, and their tags tell when they have
const FILES_CACHE: &str = "public, max-age=86400";
/// What is made from the API's document is asked for each time, and answered 304 while it
/// is the same
const MADE_CACHE: &str = "no-cache";

/// The files of Swagger UI the page loads (and the licences its scripts point to), by the
/// names it loads them under
const FILES: [(&str, &str, &[u8]); 7] = [
    ("swagger-ui.css", "text/css; charset=utf-8", include_bytes!("../../assets/swagger-ui/swagger-ui.css")),
    ("swagger-ui-bundle.js", "application/javascript; charset=utf-8", include_bytes!("../../assets/swagger-ui/swagger-ui-bundle.js")),
    ("swagger-ui-standalone-preset.js", "application/javascript; charset=utf-8", include_bytes!("../../assets/swagger-ui/swagger-ui-standalone-preset.js")),
    ("favicon-32x32.png", "image/png", include_bytes!("../../assets/swagger-ui/favicon-32x32.png")),
    ("favicon-16x16.png", "image/png", include_bytes!("../../assets/swagger-ui/favicon-16x16.png")),
    ("swagger-ui-bundle.js.LICENSE.txt", "text/plain; charset=utf-8", include_bytes!("../../assets/swagger-ui/swagger-ui-bundle.js.LICENSE.txt")),
    (
        "swagger-ui-standalone-preset.js.LICENSE.txt",
        "text/plain; charset=utf-8",
        include_bytes!("../../assets/swagger-ui/swagger-ui-standalone-preset.js.LICENSE.txt"),
    ),
];

/// `JSON.stringify(value, null, 2)`, from `depth` levels in.
fn pretty(value: &Value, depth: usize, out: &mut String) {
    let line = |out: &mut String, first: bool, depth: usize| {
        out.push_str(if first { "\n" } else { ",\n" });
        out.extend(std::iter::repeat_n("  ", depth));
    };
    match value {
        Value::Array(items) if !items.is_empty() => {
            out.push('[');
            for (at, item) in items.iter().enumerate() {
                line(out, at == 0, depth + 1);
                pretty(item, depth + 1, out);
            }
            line(out, true, depth);
            out.push(']');
        }
        Value::Object(fields) if !fields.is_empty() => {
            out.push('{');
            for (at, (name, field)) in fields.iter().enumerate() {
                line(out, at == 0, depth + 1);
                out.push_str(&js::json(name));
                out.push_str(": ");
                pretty(field, depth + 1, out);
            }
            line(out, true, depth);
            out.push('}');
        }
        plain => out.push_str(&js::json(plain)),
    }
}

/// The page's script (`/docs/swagger-ui-init.js`): Swagger UI started with the API's
/// document and the options of index.ts.
fn script() -> String {
    script_of(openapi::openapi_spec())
}

/// The page's script for `document`.
fn script_of(document: Value) -> String {
    let options = json!({
        "swaggerDoc": document,
        "customOptions": { "persistAuthorization": true, "tryItOutEnabled": true },
    });
    let mut script = String::with_capacity(128 * 1024);
    script.push_str(SCRIPT_BEFORE);
    script.push_str("var options = ");
    pretty(&options, 0, &mut script);
    script.push(';');
    script.push_str(SCRIPT_AFTER);
    script
}

/// The tag of a body: the same for the same bytes, whichever build serves them.
fn tag_of(body: &[u8]) -> HeaderValue {
    let digest = Sha256::digest(body);
    let hex: String = digest.iter().take(8).map(|byte| format!("{byte:02x}")).collect();
    HeaderValue::from_str(&format!("\"{hex}\"")).unwrap_or(HeaderValue::from_static("\"\""))
}

/// A route that answers with a body made once, of the kind `kind`, kept by browsers as
/// `cache` says, with its tag (so a browser that holds it is answered 304).
fn served(kind: &'static str, cache: &'static str, body: impl Fn() -> Bytes + 'static) -> impl Fn(&Request) -> Result<Response> {
    let made: OnceCell<(Bytes, HeaderValue)> = OnceCell::new();
    let kind = HeaderValue::from_static(kind);
    move |_| {
        let (body, tag) = made.get_or_init(|| {
            let body = body();
            let tag = tag_of(&body);
            (body, tag)
        });
        Ok(Response::bytes(kind.clone(), body.clone()).cache_control(cache).with(ETAG, tag.clone()))
    }
}

/// The policy the page is served with: the one of every answer, without the directive
/// that keeps the page from loading its files over plain http (see the module's notes).
fn page_policy() -> &'static str {
    CONTENT_SECURITY_POLICY_VALUE.strip_suffix(";upgrade-insecure-requests").unwrap_or(CONTENT_SECURITY_POLICY_VALUE)
}

/// Add the documentation to `app`: `/openapi.json`, the page at `/docs/` and what it loads.
///
/// # Panics
/// When `app` has one of these routes already.
pub fn routes(app: &mut App) {
    app.get_now("/openapi.json", served("application/json; charset=utf-8", MADE_CACHE, openapi::document));
    let page = served("text/html; charset=utf-8", MADE_CACHE, || Bytes::from_static(PAGE.as_bytes()));
    let policy = HeaderValue::from_static(page_policy());
    app.get_now("/docs", move |request| {
        // The page names its files as lying beside it ("./swagger-ui.css"), so it has to
        // be asked for as a folder
        if !request.path().ends_with('/') {
            let folder = match request.original_url().split_once('?') {
                Some((path, query)) => format!("{path}/?{query}"),
                None => format!("{}/", request.path()),
            };
            return Ok(Response::moved(&folder));
        }
        Ok(page(request)?.with(CONTENT_SECURITY_POLICY, policy.clone()))
    });
    app.get_now("/docs/swagger-ui-init.js", served("application/javascript; charset=utf-8", MADE_CACHE, || Bytes::from(script())));
    for (name, kind, body) in FILES {
        app.get_now(&format!("/docs/{name}"), served(kind, FILES_CACHE, move || Bytes::from_static(body)));
    }
}

#[cfg(test)]
#[path = "swagger_test.rs"]
mod tests;
