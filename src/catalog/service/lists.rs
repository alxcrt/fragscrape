//! Lists (a house's perfumes, the rankings): stored permanently, refreshed in the
//! background when old.
//!
//! Owner A. `service.ts` 1088–1117: `LIST_FRESH_SECONDS`, `listRefreshing`, `cachedList`,
//! `brand`, `rankings`.
//!
//! Private to this file: `cached_list(key, load, urgency)`, a plain `fn` returning the
//! future for a list that has to be read now. A stored list is answered from what is
//! stored; when it is old and not being refreshed already ([`LIST_REFRESHING`], looked at
//! and set when the function is called), a refresh is started that nobody waits for
//! (`rt::spawn`), its failure logged unless the source is busy.

use std::cell::RefCell;
use std::collections::HashSet;
use std::future;

use futures::FutureExt;
use futures::future::LocalBoxFuture;

use super::pages::put_in_catalog;
use crate::catalog::catalog::{self, CatalogRow};
use crate::catalog::normalize::normalize_text;
use crate::catalog::source::{self, ListingItem};
use crate::catalog::upstream::Urgency;
use crate::errors::Result;
use crate::{logger, rt};

/// How long a stored list counts as fresh.
const LIST_FRESH_SECONDS: f64 = 12.0 * 60.0 * 60.0;

thread_local! {
    /// The keys of the lists being refreshed in the background just now
    static LIST_REFRESHING: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
}

/// A listing that has been asked for: its request has its place in the source's line.
type Listing = LocalBoxFuture<'static, Result<Vec<ListingItem>>>;

/// A list's refresh in the background ends, however it ends (the TypeScript's `finally`):
/// it may be refreshed again.
struct RefreshEnds(String);

impl Drop for RefreshEnds {
    fn drop(&mut self) {
        // (Not at the thread's end, when the lists are gone already)
        let _ = LIST_REFRESHING.try_with(|refreshing| refreshing.borrow_mut().remove(&self.0));
    }
}

/// Lists (brands, rankings): stored permanently, refreshed in the background when old.
///
/// `load` asks the source for the listing, for the urgency it is given: its request takes
/// its place in the source's line when `load` is called, which is when this is called. It
/// is called once at the most: for a list that is not stored (for `urgency`), or for a
/// stored one that is old and not being refreshed already (in the background). What it
/// fails with before it has asked is the refresh's failure.
///
/// A plain `fn`: a stored list is answered when this is called, with a refresh started if
/// it is due; only a list that has to be read now is waited for.
fn cached_list(key: String, load: impl FnOnce(Urgency) -> Result<Listing>, urgency: Urgency) -> LocalBoxFuture<'static, Result<Vec<CatalogRow>>> {
    let hit = match catalog::get_list(&key) {
        Ok(hit) => hit.filter(|hit| !hit.ids.is_empty()),
        Err(err) => return future::ready(Err(err)).boxed_local(),
    };
    let Some(hit) = hit else {
        let listing = load(urgency);
        return async move {
            let rows = catalog::upsert_items(&listing?.await?)?;
            if !rows.is_empty() {
                catalog::set_list(&key, &rows.iter().map(|row| row.id).collect::<Vec<i64>>())?;
            }
            Ok(rows)
        }
        .boxed_local();
    };
    if hit.age_seconds > LIST_FRESH_SECONDS && LIST_REFRESHING.with_borrow_mut(|refreshing| refreshing.insert(key.clone())) {
        let ends = RefreshEnds(key);
        let listing = load(Urgency::Background);
        rt::spawn(async move {
            let ends = ends;
            let refreshed: Result<()> = async {
                // Nobody is given the entries: only their ids are needed
                let ids = put_in_catalog(&listing?.await?)?;
                if !ids.is_empty() {
                    catalog::set_list(&ends.0, &ids)?;
                }
                Ok(())
            }
            .await;
            if let Err(err) = refreshed
                && !err.is_source_busy()
            {
                logger::warn(format!("List refresh {} failed: {}", ends.0, err.message()));
            }
        });
    }
    future::ready(catalog::get_by_ids(&hit.ids)).boxed_local()
}

/// A house's perfumes, one page of its listing at the first source. It is asked for under
/// the house's page address when the catalog knows it (`catalog::house_at_first(name, true)`):
/// that cannot always be told from the name.
///
/// A plain `fn`, as in the TypeScript (it is `cachedList` under the key
/// `brand:{normalized name}:{page}`): whether the list is stored and whether it is being
/// refreshed is settled when this is called.
pub fn brand(name: &str, page: i64) -> LocalBoxFuture<'static, Result<Vec<CatalogRow>>> {
    let load = |urgency| {
        // The house's page address, when the catalog knows it: it cannot always be told from the name
        let house = catalog::house_at_first(name, true)?;
        Ok(source::brand_source(name, page, urgency, house.as_ref().map(|house| house.slug.as_str())))
    };
    cached_list(format!("brand:{}:{page}", normalize_text(name)), load, Urgency::Waiting)
}

/// One page of a ranking of the first source. The TypeScript's default for `urgency` is
/// `Urgency::Waiting` (the route); `seed` asks in the background.
///
/// A plain `fn`, as in the TypeScript (it is `cachedList` under the key
/// `rank:{category}:{page}:{production}:{edition}`): whether the list is stored and whether
/// it is being refreshed is settled when this is called.
pub fn rankings(category: &str, page: i64, production: &str, edition: &str, urgency: Urgency) -> LocalBoxFuture<'static, Result<Vec<CatalogRow>>> {
    let load = |how| Ok(source::ranking_source(category, page, production, edition, how));
    cached_list(format!("rank:{category}:{page}:{production}:{edition}"), load, urgency)
}

#[cfg(test)]
#[path = "lists_test.rs"]
mod tests;
