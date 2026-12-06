//! OpenAPI 3 description of the API, served at /openapi.json and rendered
//! with Swagger UI at /docs.

use std::cell::OnceCell;

use bytes::Bytes;
use serde_json::{Map, Value, json};

use super::guide::{API_VERSION, INTEGRATION_GUIDE};
use crate::js;

/// One object of several: the fields of each in turn, a later value taking the place of
/// an earlier one of the same name (`{ ...a, ...b }`).
fn merged<const N: usize>(parts: [Value; N]) -> Value {
    let mut all = Map::new();
    for part in parts {
        if let Value::Object(fields) = part {
            all.extend(fields);
        }
    }
    Value::Object(all)
}

/// A successful answer: its `data`, in the envelope
fn ok(schema: Value) -> Value {
    ok_with(schema, json!({}))
}

/// A successful answer whose envelope carries `more` beside its data. One that can say
/// `retryAfter` says the same in its `Retry-After` header (API 3.0).
fn ok_with(schema: Value, more: Value) -> Value {
    let waits = !more["retryAfter"].is_null();
    let mut answer = json!({
        "description": "Success",
        "content": {
            "application/json": {
                "schema": {
                    "type": "object",
                    "properties": merged([
                        json!({ "success": { "type": "boolean", "example": true }, "data": schema }),
                        more,
                        json!({ "timestamp": { "type": "string", "format": "date-time" } }),
                    ]),
                },
            },
        },
    });
    if waits {
        answer["headers"] = retry_after();
    }
    answer
}

/// The header that says when to ask again (API 3.0)
fn retry_after() -> Value {
    json!({ "Retry-After": { "$ref": "#/components/headers/RetryAfter" } })
}

/// Beside `data`: the ids asked for that the catalog does not hold (API 3.0)
fn missing() -> Value {
    json!({
        "missing": { "type": "array", "items": { "type": "integer" }, "example": [424242], "description": "Since 3.0: the ids asked for that the catalog does not hold, in the order asked. Absent when every id was found" },
    })
}

/// Beside `data` on a prices answer: the rules its estimates were worked out by (API 3.0)
fn pricing_revision() -> Value {
    json!({
        "pricingRevision": { "type": "integer", "example": crate::catalog::prices::REVISION, "description": "Since 3.0: the number of the rules the estimates were worked out by. It goes up when the same shop prices would give other estimates: ask again for the estimates you keep under a smaller number" },
    })
}

/// The refusals every route of the API can answer with
fn errors() -> Value {
    json!({
        "400": { "$ref": "#/components/responses/BadRequest" },
        "401": { "$ref": "#/components/responses/Unauthorized" },
        "404": { "$ref": "#/components/responses/NotFound" },
        "429": { "$ref": "#/components/responses/TooManyRequests" },
    })
}

fn item() -> Value {
    json!({ "$ref": "#/components/schemas/Perfume" })
}

/// A perfume's notes, from the top of the pyramid to its base
fn notes() -> Value {
    json!({
        "type": "object",
        "properties": {
            "top": { "type": "array", "items": { "type": "string" }, "example": ["Saffron", "Bitter almond"] },
            "heart": { "type": "array", "items": { "type": "string" }, "example": ["Jasmine"] },
            "base": { "type": "array", "items": { "type": "string" }, "example": ["Ambergris", "Cedarwood", "Musk"] },
            "other": { "type": "array", "items": { "type": "string" }, "description": "Notes known without a level; present only when no pyramid is known" },
        },
    })
}

/// A record of a batch answer (`GET /api/perfumes?ids=`)
fn batch_item() -> Value {
    json!({
        "allOf": [item(), {
            "type": "object",
            "properties": {
                "notes": merged([notes(), json!({ "description": "With `include=notes`: the notes the perfume's own answer (`GET /api/perfumes/{id}`) gives. Absent without `notesPending` when the sources list none" })]),
                "notesPending": { "type": "boolean", "description": "With `include=notes`, present (true) only while the perfume's details are still to be read: \"no notes yet\", not \"no notes\"" },
            },
        }],
    })
}

/// Beside `data` on a prices answer that is not final yet
fn not_yet() -> Value {
    json!({
        "incomplete": { "type": "boolean", "description": "Present (true) only when the answer is not final: prices are still to be read, so a missing estimate is not \"no price\", and an estimate that is there may be the other market's for now" },
        "retryAfter": { "type": "integer", "description": "With `incomplete`: seconds after which the same request is worth sending again: 30 to 60 while prices are being read, as long as a market rests (minutes to hours), six hours (21600) after a failed reading of a perfume's page", "example": 30 },
    })
}

fn matched() -> Value {
    json!({ "allOf": [item(), { "type": "object", "properties": { "confidence": { "type": "number", "minimum": 0, "maximum": 1, "example": 0.93 } } }] })
}

fn match_result() -> Value {
    json!({
        "type": "object",
        "properties": {
            "match": merged([matched(), json!({ "nullable": true, "description": "Best match, or null when nothing is close enough" })]),
            "alternatives": { "type": "array", "items": matched() },
            "ml": { "type": "number", "nullable": true, "example": 100, "description": "The bottle size the text names, in millilitres (\"100ml\", \"3.4 FL.OZ.\" and \"10 cl\" are all 100), for the `ml` of the prices call. Null when the text names no size, or different ones." },
        },
    })
}

fn autocomplete() -> Value {
    json!({
        "get": {
            "tags": ["Search"],
            "summary": "Suggestions while typing",
            "description": "Prefix and typo tolerant, popular perfumes first, also for perfumes nobody has searched for before. Call it on each keystroke (debounce ~150 ms). When `incomplete` is true, part of the search could not be made just now: an empty list is then not \"no such perfume\"; send the same request again after `retryAfter` seconds.",
            "parameters": [
                { "name": "q", "in": "query", "required": true, "description": "Text typed so far", "schema": { "type": "string", "maxLength": 100, "example": "baccarat ro" } },
                { "name": "limit", "in": "query", "schema": { "type": "integer", "minimum": 1, "maximum": 50, "default": 8 } },
                { "name": "brand", "in": "query", "description": "Only perfumes from this brand", "schema": { "type": "string", "example": "Creed" } },
            ],
            "responses": merged([
                json!({
                    "200": ok_with(json!({ "type": "array", "items": item() }), json!({
                        "incomplete": { "type": "boolean", "description": "Present (true) only when part of the search could not be made just now; the list may lack perfumes that exist" },
                        "retryAfter": { "type": "integer", "description": "With `incomplete`: seconds after which the same request is worth sending again", "example": 30 },
                    })),
                }),
                errors(),
            ]),
        },
    })
}

fn match_text() -> Value {
    json!({
        "get": {
            "tags": ["Search"],
            "summary": "Match free text to a perfume",
            "description": "For noisy text such as a label read from a photo: sizes, packaging words, extra words and small typos are tolerated, and so is a missing or misread house. Returns the best match with a confidence score and alternatives, and the bottle size the text names (`ml`). A house alone gives no match, only alternatives.",
            "parameters": [
                { "name": "text", "in": "query", "required": true, "schema": { "type": "string", "maxLength": 500, "example": "CREED AVENTUS eau de parfum 100ml vaporisateur" } },
                { "name": "limit", "in": "query", "schema": { "type": "integer", "minimum": 1, "maximum": 10, "default": 5 } },
            ],
            "responses": merged([json!({ "200": ok(match_result()) }), errors()]),
        },
        "post": {
            "tags": ["Search"],
            "summary": "Match one text, or up to 20 at once",
            "description": "Send `text` for one result, or `texts` (up to 20, e.g. every bottle read from one shelf photo) for an array of results in the same order, each with its `text`.",
            "requestBody": {
                "required": true,
                "content": {
                    "application/json": {
                        "schema": {
                            "oneOf": [
                                {
                                    "type": "object", "required": ["text"],
                                    "properties": {
                                        "text": { "type": "string", "maxLength": 2000, "example": "MAISON FRANCIS KURKDJIAN PARIS BACCARAT ROUGE 540 EXTRAIT DE PARFUM 70 ml" },
                                        "limit": { "type": "integer", "minimum": 1, "maximum": 10, "default": 5 },
                                    },
                                },
                                {
                                    "type": "object", "required": ["texts"],
                                    "properties": {
                                        "texts": { "type": "array", "maxItems": 20, "items": { "type": "string", "maxLength": 2000 }, "example": ["CREED AVENTUS 100ml", "Dior Sauvage EDT"] },
                                        "limit": { "type": "integer", "minimum": 1, "maximum": 10, "default": 5 },
                                    },
                                },
                            ],
                        },
                    },
                },
            },
            "responses": merged([json!({ "200": ok(json!({ "oneOf": [match_result(), { "type": "array", "items": { "allOf": [{ "type": "object", "properties": { "text": { "type": "string" } } }, match_result()] } }] })) }), errors()]),
        },
    })
}

fn perfumes() -> Value {
    json!({
        "get": {
            "tags": ["Perfumes"],
            "summary": "Several perfumes at once",
            "description": "Basic records with image state for up to 50 ids, in the order given; unknown ids are left out. Cheap way to check pending images. With `include=notes`, each perfume also has its notes, the same as its own answer gives, read from what is stored: the answer never waits for a source. A perfume whose details are still to be read has `notesPending: true` and no notes; a few of those are read in the background with each call, and `incomplete` with `retryAfter` says to send the same request again. Since 3.0 the ids left out are named in `missing` beside `data`.",
            "parameters": [
                { "name": "ids", "in": "query", "required": true, "schema": { "type": "string", "example": "1,2,3" }, "description": "Comma-separated ids (up to 50)" },
                { "name": "include", "in": "query", "schema": { "type": "string", "enum": ["notes"] }, "description": "What to add to each record: `notes`" },
            ],
            "responses": merged([
                json!({
                    "200": ok_with(json!({ "type": "array", "items": batch_item() }), json!({
                        "incomplete": { "type": "boolean", "description": "With `include=notes`, present (true) only when some perfume's notes are still to be read (`notesPending`)" },
                        "retryAfter": { "type": "integer", "description": "With `incomplete`: seconds after which the same request is worth sending again", "example": 60 },
                        "missing": missing()["missing"],
                    })),
                }),
                errors(),
            ]),
        },
    })
}

fn perfume() -> Value {
    json!({
        "get": {
            "tags": ["Perfumes"],
            "summary": "Perfume details",
            "parameters": [{ "name": "id", "in": "path", "required": true, "schema": { "type": "integer", "minimum": 1, "example": 1 } }],
            "responses": merged([json!({ "200": ok(json!({ "$ref": "#/components/schemas/PerfumeDetail" })) }), errors()]),
        },
    })
}

fn perfume_prices() -> Value {
    json!({
        "get": {
            "tags": ["Prices"],
            "summary": "What a perfume costs",
            "description": "What online shops ask for the perfume, per bottle size, and one `estimate` for the size named with `ml` (when left out: the usual bottle, the commonly sold size nearest 100 ml). A size no shop sells is worked out from the sizes they do sell (`basis: scaled`). The prices are those of one market's shops, EU or US: the one that fits the currency asked for (or `market`), and the other when the first has no price for the bottle; `market` in the answer says which. While the first market is still to be read, or its page failed, the answer is `incomplete` and may carry the other market's price for now: do not keep that one. Stored prices answer at once and are read again when a week old; a perfume asked about for the first time is read while you wait. When `incomplete` is true the prices could not be read just now: \"no price yet\", not \"no price\"; send the same request again after `retryAfter` seconds. Since 3.0 `data` then says `pending: true` as well, and `pricingRevision` beside `data` names the rules the estimate was worked out by.",
            "parameters": [
                { "name": "id", "in": "path", "required": true, "schema": { "type": "integer", "minimum": 1, "example": 12 } },
                { "name": "ml", "in": "query", "description": "The bottle size the estimate is for, in millilitres. Default: the usual bottle (of the sizes most shops sell, the one nearest 100 ml)", "schema": { "type": "number", "minimum": 0.5, "maximum": 2000, "example": 100 } },
                { "name": "currency", "in": "query", "description": "Three-letter currency code for every amount (EUR, RON, GBP, ...). It also chooses the market: USD, CAD, MXN and BRL the US shops, any other the EU shops. Left out: the currency of the market named with `market`; with neither, USD from the US shops first", "schema": { "type": "string", "example": "EUR" } },
                { "name": "market", "in": "query", "description": "Whose shops to ask first, whatever the currency: `eu` (German and other EU online shops, euro prices with VAT) or `us` (US online shops, dollar prices before sales tax)", "schema": { "type": "string", "enum": ["eu", "us"] } },
            ],
            "responses": merged([json!({ "200": ok_with(json!({ "$ref": "#/components/schemas/Prices" }), merged([not_yet(), pricing_revision()])) }), errors(), json!({ "503": { "$ref": "#/components/responses/Unavailable" } })]),
        },
    })
}

fn prices() -> Value {
    json!({
        "post": {
            "tags": ["Prices"],
            "summary": "Prices for a whole shelf",
            "description": "Up to 50 perfumes in one call, in the order given; unknown ids are left out. Answered at once from what is stored. A perfume asked about for the first time has `pending: true` and no estimate yet: its prices are read in the background, and `incomplete` with `retryAfter` says to send the same request again. Since 3.0 the ids left out are named in `missing` beside `data`, and `pricingRevision` names the rules the estimates were worked out by.",
            "requestBody": {
                "required": true,
                "content": {
                    "application/json": {
                        "schema": {
                            "type": "object", "required": ["items"],
                            "properties": {
                                "items": {
                                    "type": "array", "minItems": 1, "maxItems": 50,
                                    "items": {
                                        "type": "object", "required": ["id"],
                                        "properties": {
                                            "id": { "type": "integer", "minimum": 1, "example": 12 },
                                            "ml": { "type": "number", "minimum": 0.5, "maximum": 2000, "example": 100, "description": "The bottle size the estimate is for. Default: the usual bottle" },
                                        },
                                    },
                                },
                                "currency": { "type": "string", "example": "EUR", "description": "Three-letter currency code for every amount; it also chooses the market, as in the single call. Left out: the currency of the market named; with neither, USD" },
                                "market": { "type": "string", "enum": ["eu", "us"], "description": "Whose shops to ask first, for the whole shelf" },
                            },
                        },
                    },
                },
            },
            "responses": merged([
                json!({
                    "200": ok_with(json!({
                        "type": "array",
                        "items": { "allOf": [{ "$ref": "#/components/schemas/Prices" }, { "type": "object", "properties": { "pending": { "type": "boolean", "description": "Present (true) only while this perfume's prices are still to be read" } } }] },
                    }), merged([not_yet(), missing(), pricing_revision()])),
                }),
                errors(),
                json!({ "503": { "$ref": "#/components/responses/Unavailable" } }),
            ]),
        },
    })
}

fn brand() -> Value {
    json!({
        "get": {
            "tags": ["Perfumes"],
            "summary": "Perfumes by brand, most popular first",
            "parameters": [
                { "name": "name", "in": "path", "required": true, "schema": { "type": "string", "example": "Tom Ford" } },
                { "name": "page", "in": "query", "schema": { "type": "integer", "minimum": 1, "default": 1 } },
            ],
            "responses": merged([json!({ "200": ok(json!({ "type": "array", "items": item() })) }), errors()]),
        },
    })
}

fn rankings() -> Value {
    json!({
        "get": {
            "tags": ["Perfumes"],
            "summary": "Top-rated perfumes",
            "parameters": [
                { "name": "category", "in": "query", "required": true, "schema": { "type": "string", "enum": ["mens", "womens", "unisex"] } },
                { "name": "page", "in": "query", "schema": { "type": "integer", "minimum": 1, "maximum": 100, "default": 1 } },
                { "name": "limit", "in": "query", "schema": { "type": "integer", "minimum": 1, "maximum": 100, "default": 20 } },
                { "name": "production", "in": "query", "schema": { "type": "string", "enum": ["in-production", "discontinued", "all"], "default": "all" } },
                { "name": "edition", "in": "query", "schema": { "type": "string", "enum": ["regular", "limited", "collectors", "all"], "default": "all" } },
            ],
            "responses": merged([
                json!({
                    "200": ok(json!({ "type": "array", "items": { "allOf": [{ "type": "object", "properties": { "rank": { "type": "integer", "example": 1 } } }, item()] } })),
                }),
                errors(),
            ]),
        },
    })
}

fn stats() -> Value {
    json!({
        "get": {
            "tags": ["Stats"],
            "summary": "How many perfumes there are",
            "description": "The number of perfumes and brands listed, how many come out per year and per day, the perfumes of every release year, and the shares of wearers, notes and countries. Answered at once from counts read once a day; every figure is a lower bound. `catalog` is what this service holds itself.",
            "responses": { "200": ok(json!({ "$ref": "#/components/schemas/Stats" })), "401": errors()["401"], "429": errors()["429"] },
        },
    })
}

fn image() -> Value {
    let description = [
        "No API key needed. Start from the URLs the API returns and keep their `v` and `t` parameters.",
        "",
        "`imageTrimmed` is the bottle alone with no empty space; `image` keeps the product photo's square framing. Any returned URL also takes `w`, `fit`, `pad` and `bg`, and the extension chooses the format, so one perfume image serves a list, a retina card, an email (`.jpg` on a colour) or a share picture.",
        "",
        "Formats: replace `.webp` (transparent, supported everywhere) by `.avif` (smallest), `.png` (lossless) or `.jpg` (no transparency: on `bg`, white by default).",
        "",
        "Background removal runs in a queue: until it is done the URL ends in `&pending=1` and serves the plain product photo, revalidated on every load so the cut-out appears at the same URL as soon as it is ready. Final images are cached for a day and revalidated cheaply.",
    ].join("\n");
    json!({
        "get": {
            "tags": ["Images"],
            "summary": "Perfume image, in the size, crop and format you need",
            "description": description,
            "security": [],
            "parameters": [
                { "name": "id", "in": "path", "required": true, "schema": { "type": "integer", "minimum": 1 } },
                { "name": "size", "in": "query", "schema": { "type": "string", "enum": ["small", "large", "xl"], "default": "small" }, "description": "small = 240 px, large = 720 px, xl = up to 1440 px (never upscaled)" },
                { "name": "w", "in": "query", "schema": { "type": "integer", "minimum": 1 }, "description": "Width in pixels instead of `size`, rounded up to 96, 160, 240, 320, 480, 640, 720, 960, 1200 or 1440. The image fits a square of that width and is never enlarged. Use it for `srcset`." },
                { "name": "fit", "in": "query", "schema": { "type": "string", "enum": ["square", "trim"], "default": "square" }, "description": "trim = cropped to the bottle, no empty space; square = the product photo's framing" },
                { "name": "pad", "in": "query", "schema": { "type": "number", "minimum": 0, "maximum": 25 }, "description": "With fit=trim: a margin around the bottle, in percent of its longer side" },
                { "name": "bg", "in": "query", "schema": { "type": "string", "pattern": "^([0-9a-fA-F]{3}|[0-9a-fA-F]{6})$" }, "example": "f5f2ec", "description": "Background colour as hex digits instead of transparency" },
            ],
            "responses": {
                "200": { "description": "Image", "content": { "image/webp": { "schema": { "type": "string", "format": "binary" } }, "image/avif": { "schema": { "type": "string", "format": "binary" } }, "image/png": { "schema": { "type": "string", "format": "binary" } }, "image/jpeg": { "schema": { "type": "string", "format": "binary" } } } },
                "400": { "description": "A parameter is not valid" },
                "404": { "description": "No image" },
                "429": { "description": "Too many different images requested at once", "headers": retry_after() },
            },
        },
    })
}

fn health() -> Value {
    json!({
        "get": {
            "tags": ["System"],
            "summary": "Health check",
            "security": [],
            "responses": { "200": { "description": "Healthy" }, "503": { "description": "Unhealthy", "headers": retry_after() } },
        },
    })
}

fn error_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "success": { "type": "boolean", "example": false },
            "code": { "type": "string", "enum": ["invalid_request", "unauthorized", "forbidden", "not_found", "rate_limited", "upstream_error", "unavailable", "internal_error"], "example": "not_found" },
            "error": { "type": "string", "description": "Human-readable message" },
            "timestamp": { "type": "string", "format": "date-time" },
        },
    })
}

fn perfume_schema() -> Value {
    json!({
        "type": "object",
        "required": ["id", "name", "brand"],
        "properties": {
            "id": { "type": "integer", "example": 42 },
            "name": { "type": "string", "example": "Baccarat Rouge 540" },
            "brand": { "type": "string", "example": "Maison Francis Kurkdjian" },
            "variant": { "type": "string", "example": "Extrait de Parfum", "description": "Concentration or edition when several share a name" },
            "year": { "type": "integer", "example": 2017 },
            "gender": { "type": "string", "enum": ["male", "female", "unisex"] },
            "image": { "type": "string", "example": "https://fragrance.alexcretu.com/images/42.webp?v=7&t=1795830000", "description": "240 px image URL; use as returned" },
            "imageTrimmed": { "type": "string", "example": "https://fragrance.alexcretu.com/images/42.webp?fit=trim&v=7&t=1795830000", "description": "The bottle alone, no empty space around it, to fit 240 px. The simplest image to show: `object-fit: contain` in any box" },
            "imageAspect": { "type": "number", "example": 0.415, "description": "Width / height of the trimmed image (ready only), to reserve its space in a layout" },
            "imageStatus": { "type": "string", "enum": ["ready", "pending", "none"], "description": "ready = background removed (final); pending = plain photo until processed; none = no image" },
            "imageVersion": { "type": "integer", "example": 6, "description": "Changes when every image is re-rendered; re-mirror stored copies with an older version" },
            "imageBounds": {
                "type": "object", "description": "Opaque area of the cut-out as fractions of the square image (ready only); same framing as the pending photo",
                "properties": { "x": { "type": "number", "example": 0.21 }, "y": { "type": "number", "example": 0.04 }, "w": { "type": "number", "example": 0.58 }, "h": { "type": "number", "example": 0.93 } },
            },
            "imageUpdatedAt": { "type": "string", "format": "date-time", "description": "When the final image was rendered (ready only)" },
            "rating": { "type": "number", "description": "Average rating, 0-10, over the votes of both data sources", "example": 8.2 },
            "votes": { "type": "integer", "description": "Number of ratings (both data sources together)", "example": 3408 },
            "label": { "type": "string", "example": "Maison Francis Kurkdjian Baccarat Rouge 540 Extrait de Parfum (2017)", "description": "Since 3.0, on every record: the perfume named in one line, for people. The house, the name, then the variant and the year in brackets where it has them" },
            "picture": {
                "type": "object", "required": ["status", "final", "version"],
                "description": "Since 3.0, on every record: everything about the perfume's picture in one place, to show it and to keep a copy of it. It says again what `imageStatus`, `imageTrimmed`, `imageAspect`, `imageUpdatedAt` and the `t` of the image URL say between them",
                "properties": {
                    "status": { "type": "string", "enum": ["ready", "pending", "none"], "description": "The same as `imageStatus`" },
                    "final": { "type": "boolean", "description": "True for the finished cut-out: the last word until it is rendered again. False for the plain photo shown meanwhile, and without a picture" },
                    "version": { "type": "integer", "example": 1795830000, "description": "Which picture this is. For a finished cut-out the time it was rendered, in seconds since 1970 (the `t` of its URL): rendered again, it has a larger one. Otherwise the service's image version, a small number. A final picture whose version you hold is the one you have" },
                    "url": { "type": "string", "example": "https://fragrance.alexcretu.com/images/42.webp?fit=trim&v=7&t=1795830000", "description": "The bottle alone (the same as `imageTrimmed`). Absent without a picture" },
                    "aspect": { "type": "number", "example": 0.415, "description": "Width / height of the trimmed picture (final only)" },
                    "updatedAt": { "type": "string", "format": "date-time", "description": "When the cut-out was rendered (final only)" },
                },
            },
        },
    })
}

fn prices_schema() -> Value {
    json!({
        "type": "object",
        "required": ["id", "currency", "estimate", "sizes", "offers"],
        "properties": {
            "id": { "type": "integer", "example": 12 },
            "currency": { "type": "string", "nullable": true, "example": "EUR", "description": "The currency of every amount; null only when no price is known and none was asked for" },
            "market": { "type": "string", "enum": ["eu", "us"], "description": "Whose shops the prices are from: EU online shops (euros, VAT included) or US online shops (dollars, before sales tax). Absent when no usable price is known" },
            "asOf": { "type": "string", "format": "date-time", "description": "When these prices were on the shops' pages" },
            "verified": { "type": "boolean", "enum": [false], "description": "Present as false only when the estimate uses agreeing search snippet offers from unread shop pages. Those offers expire after seven days. Absent for estimates from fetched shop records or when no estimate is available" },
            "via": { "type": "string", "enum": ["list", "search"], "description": "How the prices were found: `list`, on a list of shops that carry the perfume; `search`, by a web search for a perfume no list carries. The verified flag identifies estimates from snippets about unread pages. Absent when no price is known" },
            "listed": { "type": "boolean", "description": "False when the shops have stopped listing the perfume since: the prices are then the last ones seen, on `asOf`. Absent when no usable price is known" },
            "converted": { "type": "boolean", "enum": [true], "description": "Present as true when amounts were converted with the saved exchange rates" },
            "rateDay": { "type": "string", "format": "date", "example": "2026-12-01", "description": "The day of the exchange rate; present only when amounts were converted" },
            "estimate": {
                "type": "object", "nullable": true, "required": ["ml", "price", "basis"],
                "description": "The one number to show: what the size asked for costs. Null when no shop offers the perfume",
                "properties": {
                    "ml": { "type": "number", "example": 100 },
                    "price": { "type": "number", "example": 116.38 },
                    "basis": { "type": "string", "enum": ["shops", "scaled"], "description": "shops = shops sell this size (price is the middle of theirs); scaled = worked out from the sizes they sell" },
                    "low": { "type": "number", "example": 103.88, "description": "The cheapest shop (basis shops only)" },
                    "high": { "type": "number", "example": 122.41, "description": "The dearest shop (basis shops only)" },
                    "shops": { "type": "integer", "example": 6, "description": "How many shops sell this size (basis shops only)" },
                },
            },
            "sizes": {
                "type": "array", "description": "Every size shops sell, smallest first (without a size priced the wrong side of one that more shops list: most likely another product)",
                "items": {
                    "type": "object", "required": ["ml", "price", "low", "high", "shops"],
                    "properties": {
                        "ml": { "type": "number", "example": 100 },
                        "price": { "type": "number", "example": 116.38, "description": "The middle of the shops' prices" },
                        "low": { "type": "number", "example": 103.88 },
                        "high": { "type": "number", "example": 122.41 },
                        "shops": { "type": "integer", "example": 6 },
                    },
                },
            },
            "offers": {
                "type": "array", "description": "Each shop's price per size (its lowest), smallest size first, cheapest first. Testers, refills, gift sets and other editions filed under the perfume are left out",
                "items": {
                    "type": "object", "required": ["shop", "ml", "price"],
                    "properties": { "shop": { "type": "string", "example": "douglas.de" }, "ml": { "type": "number", "example": 100 }, "price": { "type": "number", "example": 116.38 } },
                },
            },
            "pending": { "type": "boolean", "enum": [true], "description": "Present (true) only while this perfume's prices are still to be read. In a shelf's answer, as before; since 3.0 in the perfume's own answer too, whenever that answer is `incomplete`" },
        },
    })
}

/// The answer of `GET /api/changes` (API 3.0)
fn changes_schema() -> Value {
    use crate::catalog::changes::KINDS;
    json!({
        "type": "object",
        "required": ["changes", "cursor", "more"],
        "properties": {
            "changes": {
                "type": "array", "description": "The perfumes that changed after `since`, the one that changed longest ago first, each once",
                "items": {
                    "type": "object", "required": ["id", "kinds", "seq"],
                    "properties": {
                        "id": { "type": "integer", "example": 42 },
                        "kinds": {
                            "type": "array", "items": { "type": "string", "enum": KINDS }, "example": ["picture"],
                            "description": "What to fetch again. record = name, house, variant, year or gender; picture = a cut-out was made, rendered again or replaced; details = notes, accords, description, perfumer or similar perfumes. Ratings, votes and prices are not listed. Ignore a kind you do not know",
                        },
                        "seq": { "type": "integer", "example": 1291, "description": "The number of the perfume's latest change among those listed; it rises with every change" },
                    },
                },
            },
            "cursor": { "type": "integer", "example": 1291, "description": "Where this answer ends: the `since` of the next request" },
            "more": { "type": "boolean", "description": "True when there are changes after `cursor` already: ask again at once" },
            "reset": { "type": "boolean", "enum": [true], "description": "Present (true) only when `since` is not a cursor this catalog gave out (the catalog was replaced or put back from a copy): fetch everything you hold again, then go on from `cursor`" },
        },
    })
}

fn changes() -> Value {
    use crate::catalog::changes::{DEFAULT_LIMIT, MAX_LIMIT};
    json!({
        "get": {
            "tags": ["Changes"],
            "summary": "What changed since you last asked",
            "description": "Since 3.0. For a client that keeps perfumes' records, pictures or details: which of them to fetch again. Keep the `cursor` of each answer and send it as `since` the next time; while `more` is true, ask again at once. Without `since` the answer lists nothing and its `cursor` is the present: begin there once you have loaded what you need. `since=0` lists every change there is. A perfume new to the catalog is no change.",
            "parameters": [
                { "name": "since", "in": "query", "schema": { "type": "integer", "minimum": 0, "example": 1291 }, "description": "The `cursor` of the answer before. Left out: from the present" },
                { "name": "limit", "in": "query", "schema": { "type": "integer", "minimum": 1, "maximum": MAX_LIMIT, "default": DEFAULT_LIMIT }, "description": "How many changes one answer lists" },
            ],
            "responses": { "200": ok(json!({ "$ref": "#/components/schemas/Changes" })), "400": errors()["400"], "401": errors()["401"], "429": errors()["429"] },
        },
    })
}

fn stats_schema() -> Value {
    json!({
        "type": "object",
        "required": ["world", "catalog"],
        "properties": {
            "world": {
                "type": "object", "nullable": true, "description": "Null only before the first reading on a new installation",
                "required": ["asOf", "perfumes", "brands", "growth", "years", "gender", "notes", "perfumers", "countries"],
                "properties": {
                    "asOf": { "type": "string", "format": "date", "example": "2026-11-29", "description": "The day the number of perfumes was read" },
                    "perfumes": { "type": "integer", "example": 240056, "description": "Perfumes listed; every concentration and flanker counts once" },
                    "brands": { "type": "integer", "nullable": true, "example": 15071 },
                    "growth": {
                        "type": "object", "nullable": true, "description": "The last complete year",
                        "properties": {
                            "year": { "type": "integer", "example": 2025 },
                            "perfumes": { "type": "integer", "example": 13409, "description": "Perfumes released in that year" },
                            "perDay": { "type": "number", "example": 36.7 },
                        },
                    },
                    "years": {
                        "type": "array", "description": "Perfumes per release year, newest first",
                        "items": { "type": "object", "properties": { "year": { "type": "integer", "example": 2026 }, "perfumes": { "type": "integer", "example": 10337 } } },
                    },
                    "gender": {
                        "type": "object", "nullable": true, "description": "Who perfumes are made for, as shares between 0 and 1",
                        "properties": { "female": { "type": "number", "example": 0.3252 }, "male": { "type": "number", "example": 0.1491 }, "unisex": { "type": "number", "example": 0.5257 } },
                    },
                    "notes": {
                        "type": "array", "description": "The 100 most frequent notes, most frequent first",
                        "items": { "type": "object", "properties": { "name": { "type": "string", "example": "Musk" }, "share": { "type": "number", "example": 0.3317, "description": "Share of perfumes that list the note" } } },
                    },
                    "perfumers": {
                        "type": "array", "description": "The 100 perfumers with the most perfumes",
                        "items": { "type": "object", "properties": { "name": { "type": "string", "example": "Alberto Morillas" }, "perfumes": { "type": "integer", "example": 562 } } },
                    },
                    "countries": {
                        "type": "array", "description": "Where the brands are from, largest share first",
                        "items": { "type": "object", "properties": { "name": { "type": "string", "example": "France" }, "share": { "type": "number", "example": 0.1743, "description": "Share of perfumes from brands of that country" } } },
                    },
                },
            },
            "catalog": {
                "type": "object", "description": "What this service holds itself; grows with every search",
                "properties": {
                    "perfumes": { "type": "integer", "example": 4861 },
                    "brands": { "type": "integer", "example": 1240 },
                    "images": { "type": "integer", "example": 4815, "description": "Perfumes with a finished image" },
                },
            },
        },
    })
}

fn perfume_detail_schema() -> Value {
    json!({
        "allOf": [
            { "$ref": "#/components/schemas/Perfume" },
            {
                "type": "object",
                "properties": {
                    "imageLarge": { "type": "string", "example": "https://fragrance.alexcretu.com/images/42.webp?size=large&v=7&t=1795830000", "description": "720 px" },
                    "imageXl": { "type": "string", "example": "https://fragrance.alexcretu.com/images/42.webp?size=xl&v=7&t=1795830000", "description": "Up to 1440 px (never upscaled beyond the source)" },
                    "imageTrimmedLarge": { "type": "string", "example": "https://fragrance.alexcretu.com/images/42.webp?fit=trim&size=large&v=7&t=1795830000", "description": "The bottle alone, to fit 720 px" },
                    "imageTrimmedXl": { "type": "string", "example": "https://fragrance.alexcretu.com/images/42.webp?fit=trim&size=xl&v=7&t=1795830000", "description": "The bottle alone, up to 1440 px (never upscaled beyond the source)" },
                    "description": { "type": "string" },
                    "perfumer": { "type": "string", "example": "Francis Kurkdjian" },
                    "notes": notes(),
                    "accords": { "type": "array", "items": { "type": "string" }, "example": ["Sweet", "Woody", "Spicy"] },
                    "longevity": { "type": "number", "description": "0-10" },
                    "sillage": { "type": "number", "description": "0-10" },
                    "bottle": { "type": "number", "description": "Bottle design rating, 0-10" },
                    "value": { "type": "number", "description": "Value for money, 0-10" },
                    "rank": { "type": "object", "properties": { "position": { "type": "integer" }, "category": { "type": "string" } } },
                    "status": { "type": "string", "enum": ["in-production", "discontinued"] },
                    "similar": {
                        "type": "array",
                        "items": { "allOf": [{ "$ref": "#/components/schemas/Perfume" }, { "type": "object", "properties": { "similarity": { "type": "number", "minimum": 0, "maximum": 1 } } }] },
                    },
                },
            },
        ],
    })
}

fn paths() -> Value {
    json!({
        "/api/autocomplete": autocomplete(),
        "/api/match": match_text(),
        "/api/perfumes": perfumes(),
        "/api/perfumes/{id}": perfume(),
        "/api/perfumes/{id}/prices": perfume_prices(),
        "/api/prices": prices(),
        "/api/brands/{name}": brand(),
        "/api/rankings": rankings(),
        "/api/stats": stats(),
        "/api/changes": changes(),
        "/images/{id}.webp": image(),
        "/health": health(),
    })
}

/// The description of the API. A status is the name of a field here, and JavaScript lists such
/// fields in rising order whatever order they were written in: keep them rising.
pub fn openapi_spec() -> Value {
    let description = [
        "Find perfumes fast: autocomplete while typing, match messy text (for example a label read from a photo),",
        "and get details with notes, accords, ratings and similar perfumes.",
        "",
        "**Auth:** every `/api` request needs an API key, sent as `X-API-Key: <key>` or `Authorization: Bearer <key>`.",
        "Use **Authorize** to try requests here. Images under `/images` need no key, so they work in `<img>` tags.",
        "",
        "**IDs:** every perfume has a numeric `id`; use it with `/api/perfumes/{id}` and `/images/{id}.webp`.",
        "",
        "Responses use `{ success, data, timestamp }`; errors return `{ success: false, error, timestamp }`.",
    ]
    .join("\n")
        + "\n"
        + INTEGRATION_GUIDE;
    json!({
        "openapi": "3.0.3",
        "info": {
            "title": "Fragrance API",
            "version": API_VERSION,
            "description": description,
        },
        "security": [{ "ApiKey": [] }, { "Bearer": [] }],
        "tags": [
            { "name": "Search", "description": "Autocomplete and matching" },
            { "name": "Perfumes", "description": "Details, brands and rankings" },
            { "name": "Prices", "description": "What online shops ask for a perfume" },
            { "name": "Stats", "description": "How many perfumes there are" },
            { "name": "Changes", "description": "What to fetch again of what you keep" },
            { "name": "Images", "description": "Optimised WebP images" },
            { "name": "System", "description": "Service health" },
        ],
        "paths": paths(),
        "components": {
            "securitySchemes": {
                "ApiKey": { "type": "apiKey", "in": "header", "name": "X-API-Key" },
                "Bearer": { "type": "http", "scheme": "bearer" },
            },
            "responses": {
                "BadRequest": { "description": "Invalid parameters", "content": { "application/json": { "schema": { "$ref": "#/components/schemas/Error" } } } },
                "Unauthorized": { "description": "Missing or invalid API key", "content": { "application/json": { "schema": { "$ref": "#/components/schemas/Error" } } } },
                "NotFound": { "description": "Not found", "content": { "application/json": { "schema": { "$ref": "#/components/schemas/Error" } } } },
                "TooManyRequests": { "description": "Rate limit exceeded", "headers": retry_after() },
                "Unavailable": { "description": "Cannot be answered right now; try again later", "content": { "application/json": { "schema": { "$ref": "#/components/schemas/Error" } } }, "headers": retry_after() },
            },
            "headers": {
                "RetryAfter": { "description": "Since 3.0, on every 429 and 503 and on every answer with `retryAfter` beside `data` (the same number): the whole seconds to wait before sending the request again", "schema": { "type": "integer", "minimum": 1, "example": 60 } },
            },
            "schemas": {
                "Error": error_schema(),
                "Perfume": perfume_schema(),
                "Prices": prices_schema(),
                "Stats": stats_schema(),
                "PerfumeDetail": perfume_detail_schema(),
                "Changes": changes_schema(),
            },
        },
    })
}

thread_local! {
    static DOCUMENT: OnceCell<Bytes> = const { OnceCell::new() };
}

/// The description as it is served: `JSON.stringify(openapiSpec)`, written once.
pub fn document() -> Bytes {
    DOCUMENT.with(|document| document.get_or_init(|| Bytes::from(js::json_bytes(&openapi_spec()))).clone())
}

#[cfg(test)]
#[path = "openapi_test.rs"]
mod tests;
