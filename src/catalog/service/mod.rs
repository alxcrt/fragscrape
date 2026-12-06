//! The catalog service: everything the routes ask for (`src/catalog/service.ts`).
//!
//! Search and details, images, and price readings share the same catalog and runtime.
//! Callers use the types and entry points re-exported here.

mod batch;
mod details;
mod image_state;
mod images;
mod items;
mod lists;
mod offers;
mod pages;
mod photos;
mod price_answers;
mod render;
mod search;
mod start;
mod upkeep;
mod web_search;

// ----- A: search and details -----
pub use batch::{Batch, BatchItem, batch, details_idle, forget_read_ahead};
pub use details::{
    Detail, Rank, SimilarItem, detail, no_second_detail_stand_in, no_similar_stand_in, no_stored_perfume_stand_in, second_detail_stand_in, similar_stand_in,
    stored_perfume_stand_in,
};
pub use items::{CleanName, Item, clean_name, to_item};
pub use lists::{brand, rankings};
pub use pages::forget_fake_pages;
pub use search::{Ranked, Suggestions, autocomplete, r#match, suggest};
pub use start::seed;

// ----- B: images -----
pub use crate::catalog::cutout::{ImageSize, opaque_bounds};
pub use image_state::{IMAGE_VERSION, ImageStatus};
pub use images::{ImageResult, image, image_stored, image_variant, image_variant_ready};
pub use render::{drain_images, image_worker_stand_in, no_image_worker_stand_in, prefetch_images};
pub use upkeep::{RECHECK_GAP_MS, RECHECK_PAUSE_MS, backfill_image_aspect, recheck_glass};

// ----- C: prices -----
pub use offers::{MarketState, price_markets, take_over_old_offers};
pub use price_answers::{
    Asked, PriceAnswer, PriceOptions, Shelf, ShelfItem, ShelfPrices, asked, capture_asked, forget_queued_offers, offers_idle, offers_queued, prices, prices_of,
    shelf,
};
pub use web_search::price_search;
