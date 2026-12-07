//! A perfume's page at the first source: finding its address, telling a page that is
//! another perfume's, resting after such pages, and reading and storing the page.
//!
//! Owner A. `service.ts` 358–496: `NotAtFirstSource` (now `ErrorKind::NotAtFirstSource`,
//! `Error::not_at_first_source(id)`), `findsAlone`, `resolvePath`, the fake-page pause
//! (`FAKE_PAGE_PAUSE_MS`, `FAKE_PAGE_PAUSE_MAX_MS`, `fakePages`, `pagesOffUntil`,
//! `forgetFakePages`), `ownPage`, `fetchDetail`.
//!
//! The pause is this file's state. Owner C reads it through [`pages_off_until`] (a market's
//! rest, an offers page) and never writes it.

use std::cell::Cell;
use std::future;
use std::rc::Rc;

use futures::FutureExt;
use futures::future::LocalBoxFuture;

use crate::catalog::catalog::{self, CatalogRow, House, Similar};
use crate::catalog::normalize::{Belongs, identity_tokens, normalize_text, photo_belongs, search_phrase};
use crate::catalog::source::{self, ListingItem};
use crate::catalog::upstream::{Asker, Reading};
use crate::errors::{Error, Result};
use crate::scrapers::parfumo_scraper;
use crate::types::{Gender, Perfume};
use crate::{clock, database, js, logger};

/// Since 28 November 2026 the first source answers an address it has marked with another
/// perfume's page under the requested perfume's name: that perfume's photo, notes,
/// perfumer and description, and no ratings. Such a page is told by its main photo, whose
/// file name is the other perfume's (`normalize::photo_belongs`).
///
/// The mark is on a single address. On the server, requests leave from a pool of
/// addresses, one picked per connection and the pool replaced every few hours, so a
/// second request usually leaves from another address: a foreign page is asked for once
/// more. Two in a row mean more than one address is marked; then perfume pages are left
/// alone for a while (two minutes, doubling up to an hour) and the second source answers.
const FAKE_PAGE_PAUSE_MS: i64 = 2 * 60 * 1000;
const FAKE_PAGE_PAUSE_MAX_MS: i64 = 60 * 60 * 1000;

thread_local! {
    /// How many perfumes in a row were answered twice with another perfume's page
    static FAKE_PAGES: Cell<u32> = const { Cell::new(0) };
    /// Until when (ms since the epoch) perfume pages are left alone; 0 when they are not
    static PAGES_OFF_UNTIL: Cell<i64> = const { Cell::new(0) };
}

/// For tests: forget that a fake page was seen.
pub fn forget_fake_pages() {
    FAKE_PAGES.set(0);
    PAGES_OFF_UNTIL.set(0);
}

/// Until when (ms since the epoch, `clock::now_ms`) this server's own perfume pages are
/// left alone after fake ones; 0 or a time gone by when they are not. An offers page is a
/// perfume page: owner C asks this for the home market's rest (`restingFor`) and before an
/// offers page is read (`readOffers`); `batch` asks it before it reads ahead.
pub(super) fn pages_off_until() -> i64 {
    PAGES_OFF_UNTIL.get()
}

/// The first-source page of an entry that has none yet: one from a "similar" strip (known
/// by its photo), or one found through the second source's search (known by name).
///
/// Asked for when the perfume is opened, with at most three requests: its name with its
/// house, as the first source writes that house if the catalog knows ("Maison Tahité", not
/// "Maison Tahité – Officine Creative Profumi": the search matches whole phrases); its
/// name alone (when that finds its perfume: several words, or one long one); then the
/// house's own listing, where a name spelled a letter differently is recognised
/// ("Vanextasy" there is "Vanexstasy" here). Each listing goes into the catalog, and the
/// entry it describes takes the page (`catalog::upsert_item`). An entry the first source
/// does not have is remembered (`catalog::mark_missing_at_first`), so it is not searched
/// for on every view: the answer is then `Error::not_at_first_source(row.id)`.
///
/// A plain `fn`: an entry that has its path, or is known to be missing, is answered when
/// this is called, and otherwise the first search takes its place in the source's line
/// when this is called (as `source::search_source` does), not when the future is first
/// polled. [`fetch_detail`] calls it in its own first part.
pub(super) fn resolve_path(row: &CatalogRow, asker: Asker) -> LocalBoxFuture<'static, Result<String>> {
    if let Some(path) = row.path.as_deref().filter(|path| !path.is_empty()) {
        return future::ready(Ok(path.to_owned())).boxed_local();
    }
    let started = (|| {
        if catalog::missing_at_first(row.id)? {
            return Err(Error::not_at_first_source(row.id));
        }
        let house = catalog::house_at_first(&row.brand, false)?;
        let name = Some(search_phrase(&row.name)).filter(|phrase| !phrase.is_empty()).unwrap_or_else(|| normalize_text(&row.name));
        let looking = Rc::new(Looking { row: row.clone(), asker });
        let with_house = format!("{name} {}", house.as_ref().map_or(row.brand.as_str(), |house| house.name.as_str()));
        Ok((Rc::clone(&looking).search(with_house)?, looking, house, name))
    })();
    match started {
        Ok((first, looking, house, name)) => looking.rest(first, house, name).boxed_local(),
        Err(err) => future::ready(Err(err)).boxed_local(),
    }
}

/// A name that finds its perfume when searched for alone: several words, or one long one.
fn finds_alone(name: &str) -> bool {
    identity_tokens(name).len() >= 2 || js::len(name) >= 6
}

/// An entry whose page at the first source is being looked for, and for whom
struct Looking {
    row: CatalogRow,
    asker: Asker,
}

impl Looking {
    /// Whether a listed perfume is this entry: by its photo, or by exactly its name, house
    /// and variant.
    fn same_entry(&self, item: &ListingItem) -> bool {
        let row = &self.row;
        let by_photo = row.media_key.as_deref().is_some_and(|key| !key.is_empty() && item.media_key.as_deref() == Some(key));
        by_photo
            || (normalize_text(&item.name) == normalize_text(&row.name)
                && normalize_text(&item.brand) == normalize_text(&row.brand)
                && normalize_text(item.variant.as_deref().unwrap_or("")) == normalize_text(row.variant.as_deref().unwrap_or("")))
    }

    /// The page, once a listing has brought it: on the entry itself, or (an entry known by
    /// its photo, when the photo has changed since) on a listed twin of exactly the same
    /// name. An empty address is none.
    fn found(&self, items: &[ListingItem]) -> Result<Option<String>> {
        let stored = catalog::get_by_id(self.row.id)?.and_then(|row| row.path);
        let path = match stored {
            Some(path) => Some(path),
            None if self.row.media_key.as_deref().is_some_and(|key| !key.is_empty()) => {
                items.iter().find(|item| self.same_entry(item)).and_then(|item| item.path.clone())
            }
            None => None,
        };
        Ok(path.filter(|path| !path.is_empty()))
    }

    /// One search for a phrase. Its first part is done when this is called: a phrase asked
    /// not long ago is answered from the catalog (what it lists is there already), any
    /// other takes its place in the source's line.
    fn search(self: Rc<Self>, phrase: String) -> Result<LocalBoxFuture<'static, Result<Option<String>>>> {
        if catalog::recently_queried(&phrase)? {
            return Ok(future::ready(self.found(&[])).boxed_local());
        }
        let asked = source::search_source(&normalize_text(&phrase), self.asker.clone());
        Ok(async move {
            let items = asked.await?;
            put_in_catalog(&items)?;
            catalog::mark_queried(&phrase, items.len() as i64)?;
            self.found(&items)
        }
        .boxed_local())
    }

    /// What follows the first search: the name alone, then the house's own listing.
    async fn rest(self: Rc<Self>, first: LocalBoxFuture<'static, Result<Option<String>>>, house: Option<House>, name: String) -> Result<String> {
        let mut path = first.await?;
        if path.is_none() && finds_alone(&name) {
            path = Rc::clone(&self).search(name)?.await?;
        }
        if path.is_none()
            && let Some(house) = &house
        {
            let items = source::brand_source(&house.name, 1, self.asker.clone(), Some(&house.slug)).await?;
            put_in_catalog(&items)?;
            path = self.found(&items)?;
        }
        match path {
            Some(path) => Ok(path),
            None => {
                catalog::mark_missing_at_first(self.row.id)?;
                Err(Error::not_at_first_source(self.row.id))
            }
        }
    }
}

/// Put a listing in the catalog, all of it or none (`catalog::upsert_items`, without the
/// entries being read back afterwards): the ids of its entries, in the listing's order.
/// For whoever needs the listing stored and not its entries: a search, a perfume page's
/// strip of similar perfumes.
pub(super) fn put_in_catalog(items: &[ListingItem]) -> Result<Vec<i64>> {
    catalog::raw_db().transaction(|| items.iter().map(catalog::upsert_item).collect())
}

/// Whether the page is the perfume's own, as far as it can tell: `photo` is the page's
/// main photo (`Perfume::image_url`, or an offers page's), `rating` its scent rating.
/// A page without a photo is taken as the perfume's own. A photo that only partly fits
/// (another perfume of the same house can share a word) counts when the page has a
/// rating: then the missing ratings tell.
pub(super) fn own_page(photo: Option<&str>, rating: Option<f64>, path: &str, row: &CatalogRow) -> bool {
    let Some(photo) = source::image_path_from_src(photo).filter(|photo| !photo.is_empty()) else { return true };
    match photo_belongs(Some(photo), Some(path), &row.name, &row.brand) {
        Belongs::Yes => true,
        // Another perfume of the same house can share a word: then the missing ratings tell
        Belongs::Partly => rating.is_some(),
        Belongs::No => false,
    }
}

/// Fetch and store a detail page: perfume data, similar list, refreshed catalog row.
/// `reading` is the reading it is made for ([`super::details::read_detail`]): its urgency
/// can rise while it waits, and a place held for it is used by its next request only; the
/// requests after that go to the end of the line.
///
/// While perfume pages rest after fake ones the answer is `Error::source_busy()` and
/// nothing is asked. A page that is another perfume's is asked for once more; when it
/// still is, nothing of it is kept, the pause starts or doubles, and the answer is
/// `Error::source_busy()`. No page at all is `Error::not_found("Perfume {id}")`.
///
/// A plain `fn`: whether the pages rest is looked at when this is called, and
/// [`resolve_path`] is called then too. Only `read_detail` calls it, inside the promise it
/// shares.
pub(super) fn fetch_detail(entry: &CatalogRow, reading: Rc<Reading>) -> LocalBoxFuture<'static, Result<Perfume>> {
    if clock::now_ms() < PAGES_OFF_UNTIL.get() {
        return future::ready(Err(Error::source_busy())).boxed_local();
    }
    let path = resolve_path(entry, Asker::Reading(Rc::clone(&reading)));
    let entry = entry.clone();
    async move {
        let path = path.await?;
        // Finding its page may have given the entry the first source's name and house for it
        let row = catalog::get_by_id(entry.id)?.unwrap_or(entry);
        let url = source::perfume_url(&path);
        // Every perfume page has this heading (ratings are missing on perfumes nobody rated yet)
        let mut html = source::fetch_html(&url, Some(PAGE_HEADING), Rc::clone(&reading), None).await?;
        if html.is_empty() {
            return Err(Error::not_found(format!("Perfume {}", row.id)));
        }
        let mut doc = crate::html::Document::parse(&html);
        let mut perfume = parfumo_scraper::parse_details_doc(&doc, &url)?;
        if !own_page(perfume.image_url.as_deref(), perfume.rating, &path, &row) {
            let foreign = file_name(perfume.image_url.as_deref()).to_owned();
            // Once more: the next request most likely leaves from an address that is not marked
            html = source::fetch_html(&url, Some(PAGE_HEADING), reading, None).await?;
            if !html.is_empty() {
                doc = crate::html::Document::parse(&html);
                perfume = parfumo_scraper::parse_details_doc(&doc, &url)?;
            }
            if html.is_empty() || !own_page(perfume.image_url.as_deref(), perfume.rating, &path, &row) {
                // Nothing of it is kept: what is stored for this perfume stays as it is
                let pause = rest_after_a_fake_page();
                logger::warn(format!(
                    "Perfume {} ({path}): the source answered twice with another perfume's page ({foreign}); nothing kept, perfume pages are left alone for {} min",
                    row.id,
                    pause / 60_000
                ));
                return Err(Error::source_busy());
            }
            logger::info(format!("Perfume {} ({path}): another perfume's page ({foreign}) at first, its own page at the second request", row.id));
        }
        FAKE_PAGES.set(0);
        store_page(&row, &path, &html, &doc, perfume)
    }
    .boxed_local()
}

/// Text every perfume page contains: its heading.
const PAGE_HEADING: &str = "p_name_h1";

/// The file name of a photo's address, without its query (`src.split('/').pop().split('?')[0]`).
fn file_name(src: Option<&str>) -> &str {
    let Some(src) = src else { return "undefined" };
    src.rsplit('/').next().and_then(|name| name.split('?').next()).unwrap_or_default()
}

/// One more perfume was answered twice with another perfume's page: perfume pages are left
/// alone from now, two minutes the first time and twice as long each time after it, an
/// hour at the most. The pause in milliseconds.
fn rest_after_a_fake_page() -> i64 {
    let in_a_row = FAKE_PAGES.get().saturating_add(1);
    FAKE_PAGES.set(in_a_row);
    let pause = FAKE_PAGE_PAUSE_MS.saturating_mul(2_i64.saturating_pow(in_a_row - 1)).min(FAKE_PAGE_PAUSE_MAX_MS);
    PAGES_OFF_UNTIL.set(clock::now_ms() + pause);
    pause
}

/// Whether the page lists its notes without a pyramid: none is marked as of a level
/// (`data-nt="t"`, `"m"`, `"h"`, `"b"`), and some are marked as notes (`data-nt="n"`). The
/// levels of such notes are estimated from how prominent each note is.
fn notes_without_levels(html: &str) -> bool {
    const MARK: &str = "data-nt=\"";
    let (mut of_a_level, mut plain) = (false, false);
    for (at, _) in html.match_indices(MARK) {
        if let [kind, b'"', ..] = html.as_bytes()[at + MARK.len()..] {
            of_a_level |= matches!(kind, b't' | b'm' | b'h' | b'b');
            plain |= kind == b'n';
        }
    }
    !of_a_level && plain
}

/// Store what a perfume's own page says: its barcode, whether its note levels are
/// estimated, the perfume, the perfumes it calls similar, and the refreshed catalog entry.
fn store_page(row: &CatalogRow, path: &str, html: &str, doc: &crate::html::Document, mut perfume: Perfume) -> Result<Perfume> {
    let barcode = source::parse_barcode(html);
    let estimated = notes_without_levels(html);
    let extras = source::parse_detail_extras_doc(doc);
    if perfume.perfumer.as_deref().is_none_or(str::is_empty) {
        perfume.perfumer = extras.perfumer;
    }
    if perfume.description.as_deref().is_none_or(str::is_empty) {
        perfume.description = extras.description;
    }
    let similar = source::parse_similar_doc(doc);
    let photo = perfume.image_url.as_deref();
    let refreshed = ListingItem {
        path: Some(path.to_owned()),
        // An entry known by its photo alone keeps that photo's key: the page's may be another
        media_key: if row.path.as_deref().is_some_and(|path| !path.is_empty()) { source::media_key_from_src(photo) } else { row.media_key.clone() },
        image: source::image_path_from_src(photo).map(str::to_owned),
        name: row.name.clone(),
        brand: row.brand.clone(),
        variant: row.variant.clone(),
        year: perfume.year.or(row.year),
        gender: perfume.gender.or_else(|| row.gender.as_deref().and_then(Gender::named)),
        rating: perfume.rating.or(row.rating),
        votes: perfume.total_ratings.or(row.votes),
        similarity: None,
    };
    catalog::raw_db().transaction(|| {
        if let Some(barcode) = barcode {
            catalog::set_barcode(row.id, barcode)?;
        }
        catalog::set_notes_estimated(row.id, estimated)?;
        database::save_perfume(&perfume)?;
        // The cards of the strip, each put in the catalog: only their entries' ids are needed
        let similar: Vec<Similar> = put_in_catalog(&similar)?.into_iter().zip(&similar).map(|(id, card)| Similar { id, similarity: card.similarity }).collect();
        catalog::set_similar(row.id, &similar)?;
        catalog::upsert_item(&refreshed)?;
        Ok(())
    })?;
    Ok(perfume)
}

#[cfg(test)]
#[path = "pages_test.rs"]
mod tests;
