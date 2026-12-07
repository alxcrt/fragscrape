//! The photo a cut-out is made from: downloading it, choosing between the two sources'
//! photos, and keeping the download for everyone who needs it.
//!
//! Owner B. `service.ts` 1124–1225 (`PhotoSource`, `Original`, `originals`,
//! `MAX_PHOTO_BYTES`, `MAX_DOWNLOADS`, `downloading`, `downloadQueue`, `download`,
//! `pickPhoto`, `original`) and 1677–1686 (`choosePhoto`).
//!
//! The global `fetch` of the TypeScript is `net::send`: a test answers photo downloads with
//! `net::stand_in`.
//!
//! What the TypeScript does before its first `await` is done here when a function is
//! called, not when its future is first polled: [`download`] takes its place or its turn in
//! the line, [`original`] reads the perfume and its link and starts the downloads the link
//! calls for (`pick_photo`), [`choose_photo`] forgets the kept download and starts a new
//! one. So the photo that is chosen is the one of the perfume as it was when it was asked
//! for, and downloads stand in the line in the order they were asked for.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::rc::Rc;

use bytes::Bytes;
use futures::FutureExt;
use futures::future::{self, LocalBoxFuture};
use url::Url;

use super::image_state::outdated;
use super::render::{IDLE_PAUSE_MS, Priority, enqueue_image};
use crate::catalog::catalog::{self, CatalogRow};
use crate::catalog::cutout::IMAGE_SIZES;
use crate::catalog::image_process::{is_placeholder, photo_stats, second_photo_is_better};
use crate::catalog::normalize::{Belongs, photo_belongs};
use crate::catalog::second::{self, Link, Linked};
use crate::catalog::source::image_url;
use crate::catalog::upstream::Urgency;
use crate::errors::Result;
use crate::{js, net, rt};

/// Which source's photo a cut-out is made from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum PhotoSource {
    First,
    Second,
}

impl PhotoSource {
    /// As stored with a cut-out (`catalog::set_image_meta`'s `source`): "first" or "second".
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::First => "first",
            Self::Second => "second",
        }
    }
}

/// A perfume's photo as it was downloaded, and whose it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Original {
    pub(super) body: Bytes,
    pub(super) source: PhotoSource,
}

/// A photo larger than this is not kept.
const MAX_PHOTO_BYTES: usize = 25 * 1024 * 1024;
/// At most this many photos are downloaded at a time.
const MAX_DOWNLOADS: usize = 3;
/// A download that takes longer than this is given up (ms).
const DOWNLOAD_TIMEOUT_MS: u64 = 20_000;
/// A photo that downloaded is kept this long after its download ended (ms): the quick path
/// and the cut-out that follows it share it.
const KEPT_MS: u64 = 120_000;

/// The download of a perfume's photo, shared by everyone who needs it.
pub(super) type Photo = rt::Promise<Result<Option<Original>>>;

thread_local! {
    /// The photos downloaded or being downloaded, by catalog id. A download that found a
    /// photo is forgotten two minutes after it ended, one that found none after
    /// `IDLE_PAUSE_MS`, one that failed at once.
    static ORIGINALS: RefCell<HashMap<i64, Photo>> = RefCell::new(HashMap::new());
    /// How many photos are being downloaded just now
    static DOWNLOADING: Cell<usize> = const { Cell::new(0) };
    /// The downloads that wait for one of the three places, first come first, each with
    /// the number it drew when it joined the line
    static DOWNLOAD_QUEUE: RefCell<VecDeque<(u64, rt::Resolve<Place>)>> = const { RefCell::new(VecDeque::new()) };
    /// The number the next download to join the line draws
    static NEXT_IN_LINE: Cell<u64> = const { Cell::new(0) };
}

/// A reserved download slot, from the time it is assigned until the download ends.
struct Place;

impl Place {
    fn take() -> Self {
        DOWNLOADING.set(DOWNLOADING.get() + 1);
        Self
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let next = DOWNLOAD_QUEUE.try_with(|queue| queue.borrow_mut().pop_front()).ok().flatten();
        if let Some((_, turn)) = next {
            // Reserve the slot for the waiter before it is polled.
            turn.resolve(Self);
        } else {
            let _ = DOWNLOADING.try_with(|downloading| downloading.set(downloading.get() - 1));
        }
    }
}

/// A queued download removes itself on cancellation. Once assigned, the slot is owned
/// by the receiver and will be passed on even if the future is dropped before polling.
struct InLine(u64);

impl InLine {
    fn join() -> (Self, impl Future<Output = Place> + 'static) {
        let (resolve, turn) = rt::deferred();
        let number = NEXT_IN_LINE.get();
        NEXT_IN_LINE.set(number.wrapping_add(1));
        DOWNLOAD_QUEUE.with_borrow_mut(|queue| queue.push_back((number, resolve)));
        (Self(number), turn)
    }
}

impl Drop for InLine {
    fn drop(&mut self) {
        let _ = DOWNLOAD_QUEUE.try_with(|queue| queue.borrow_mut().retain(|(number, _)| *number != self.0));
    }
}

/// Download a photo, a few at a time however many images are asked for at once, and only
/// from the host it was asked from (a redirect elsewhere is refused). `None` for anything
/// but a picture of a size that is kept: a refusal, another content type, no bytes or too
/// many, a time-out (20 s), any failure.
///
/// A plain `fn`: whether one of the three places is free is looked at when this is called,
/// and the download takes the place, or its turn in the line, then. The place is given
/// back, and the next in line let in, when the download ends however it ends (a drop
/// guard: also when the future is dropped).
pub(super) fn download(url: &str) -> LocalBoxFuture<'static, Option<Bytes>> {
    let url = url.to_owned();
    if DOWNLOADING.get() < MAX_DOWNLOADS {
        return fetch(Place::take(), url).boxed_local();
    }
    let (line, turn) = InLine::join();
    async move {
        let place = turn.await;
        drop(line);
        fetch(place, url).await
    }
    .boxed_local()
}

/// The download itself, in the place it holds.
async fn fetch(place: Place, url: String) -> Option<Bytes> {
    let _place = place;
    let asked = Url::parse(&url).ok()?;
    // The answer's size is watched while it arrives: a photo too large is not read to its end
    let request = net::Request::get(url).public_only().timeout_ms(DOWNLOAD_TIMEOUT_MS).max_bytes(MAX_PHOTO_BYTES);
    let res = rt::timeout(DOWNLOAD_TIMEOUT_MS, net::send(request)).await?.ok()?;
    if !res.ok() {
        return None;
    }
    let answered = Url::parse(&res.url).ok()?;
    if (answered.host_str(), answered.port()) != (asked.host_str(), asked.port()) {
        return None;
    }
    if !res.header("content-type").unwrap_or_default().starts_with("image/") {
        return None;
    }
    if res.header("content-length").is_some_and(|length| js::to_number(length) > MAX_PHOTO_BYTES as f64) {
        return None;
    }
    let body = Bytes::from(res.body);
    if body.len() > MAX_PHOTO_BYTES {
        return None;
    }
    crate::pixels::metadata(&body).is_ok().then_some(body)
}

/// The first source's photo of a perfume, when it has one that downloads. The download
/// takes its place when this is called.
fn first_photo(row: &CatalogRow) -> LocalBoxFuture<'static, Option<Original>> {
    let Some(image) = row.image.as_deref().filter(|image| !image.is_empty()) else { return future::ready(None).boxed_local() };
    // Never another perfume's bottle: an address stored before photos were checked may be one
    if photo_belongs(Some(image), row.path.as_deref(), &row.name, &row.brand) == Belongs::No {
        return future::ready(None).boxed_local();
    }
    let body = download(&image_url(image, 1200));
    async move { Some(Original { body: body.await?, source: PhotoSource::First }) }.boxed_local()
}

/// What asking for the second source's photo gave.
enum SecondPhoto {
    Photo(Bytes),
    /// The source's "coming soon" graphic, which is no photo (and is remembered as such,
    /// see `second::set_no_photo`)
    ComingSoon,
    /// It did not download (tried again later)
    NotNow,
}

/// The second source's photo of the perfume `id`, whose page there is `sid`. The download
/// takes its place when this is called.
fn second_photo(id: i64, sid: i64) -> impl Future<Output = Result<SecondPhoto>> + 'static {
    let body = download(&second::photo_url(sid));
    async move {
        let Some(body) = body.await else { return Ok(SecondPhoto::NotNow) };
        let photo = body.clone();
        // A picture that cannot be read is not the graphic
        let none = rt::blocking(move || is_placeholder(&photo).unwrap_or(false)).await;
        second::set_no_photo(id, none)?;
        Ok(if none { SecondPhoto::ComingSoon } else { SecondPhoto::Photo(body) })
    }
}

/// The better of the two sources' photos for a perfume. The choice is made once per link
/// (both photos are measured) and stored; without a link, the first source's photo is used,
/// and a perfume the first source has no photo of is shown with the second's.
/// A photo that does not download never decides anything: the other one is used for now
/// and the choice stays open (tried again a day later), so a cut-out is never re-rendered
/// over and over because of a file that is gone.
///
/// A plain `fn`: the link is read, and what it calls for begun (the link looked up, or the
/// downloads given their places), when this is called. It runs on inside the promise
/// [`original`] shares.
fn pick_photo(row: CatalogRow) -> LocalBoxFuture<'static, Result<Option<Original>>> {
    let begin = move || -> Result<LocalBoxFuture<'static, Result<Option<Original>>>> {
        let linked = second::linked(row.id)?;
        // Link now when the brand listing is already stored (no request to the source needed)
        if linked == Linked::Unknown && !second::link_needs_request(&row)? {
            let linking = second::link(&row, Urgency::Background);
            return Ok(async move {
                // A link that could not be made is none for now
                let link = linking.await.ok().flatten();
                with_link(row, link).await
            }
            .boxed_local());
        }
        Ok(with_link(row, linked.into_link()))
    };
    begin().unwrap_or_else(|err| future::ready(Err(err)).boxed_local())
}

/// [`pick_photo`], once it is known whether the perfume has a page at the second source.
/// The downloads take their places when this is called.
fn with_link(row: CatalogRow, link: Option<Link>) -> LocalBoxFuture<'static, Result<Option<Original>>> {
    let second = |body| Original { body, source: PhotoSource::Second };
    let Some(link) = link else { return first_photo(&row).map(Ok).boxed_local() };
    match link.photo {
        Some(false) => first_photo(&row).map(Ok).boxed_local(),
        Some(true) => {
            let chosen = second_photo(row.id, link.sid);
            async move {
                let reopened = match chosen.await? {
                    SecondPhoto::Photo(body) => return Ok(Some(second(body))),
                    SecondPhoto::ComingSoon => Some(false),
                    SecondPhoto::NotNow => None,
                };
                second::set_photo_choice(row.id, reopened)?;
                Ok(first_photo(&row).await)
            }
            .boxed_local()
        }
        None => {
            // Both take their places before either goes on
            let (a, b) = (first_photo(&row), second_photo(row.id, link.sid));
            async move {
                let (a, b) = future::try_join(a.map(Ok), b).await?;
                let (a, b) = match (a, b) {
                    (a, SecondPhoto::ComingSoon) => {
                        // No second photo: the first is the one, when there is one
                        if a.is_some() {
                            second::set_photo_choice(row.id, Some(false))?;
                        }
                        return Ok(a);
                    }
                    (Some(a), SecondPhoto::Photo(b)) => (a, b),
                    (a, b) => {
                        // A photo did not download: tried again a day later. A perfume found through the search has
                        // no first photo yet, which is no try: the choice is made once that photo comes
                        if row.image.as_deref().is_some_and(|image| !image.is_empty()) {
                            second::set_photo_choice(row.id, None)?;
                        }
                        return Ok(a.or(match b {
                            SecondPhoto::Photo(body) => Some(second(body)),
                            SecondPhoto::ComingSoon | SecondPhoto::NotNow => None,
                        }));
                    }
                };
                // A photo that cannot be measured does not win
                let (photo_a, photo_b) = (a.body.clone(), b.clone());
                let (stats_a, stats_b) =
                    future::join(rt::blocking(move || photo_stats(&photo_a).ok().flatten()), rt::blocking(move || photo_stats(&photo_b).ok().flatten())).await;
                let use_second = match (stats_a, stats_b) {
                    (Some(first), Some(second)) => second_photo_is_better(&first, &second, f64::from(IMAGE_SIZES.xl)),
                    _ => false,
                };
                second::set_photo_choice(row.id, Some(use_second))?;
                Ok(Some(if use_second { second(b) } else { a }))
            }
            .boxed_local()
        }
    }
}

/// Take `photo` out of the kept downloads, unless another download of the perfume has
/// taken its place meanwhile.
fn forget(id: i64, photo: &Photo) {
    let forgotten = ORIGINALS.with_borrow_mut(|originals| if originals.get(&id).is_some_and(|kept| kept.same(photo)) { originals.remove(&id) } else { None });
    drop(forgotten);
}

/// Download the source photo once (shared by the quick and AI paths): the better of the
/// two sources' photos for the perfume (`pickPhoto`), `None` when it has none or none
/// downloaded, or the catalog does not have the id. A failure is kept too, for a while: a
/// photo that is gone must not be asked for again on every view.
///
/// A plain `fn` that answers with a promise: the download under way is joined, or a new
/// one is entered in [`ORIGINALS`], when this is called; everyone who needs the photo
/// shares it, and it ends (and notes the photo choice) with nobody waiting.
pub(super) fn original(id: i64) -> Photo {
    if let Some(task) = ORIGINALS.with_borrow(|originals| originals.get(&id).cloned()) {
        return task;
    }
    let picking = match catalog::get_by_id(id) {
        Ok(Some(row)) => pick_photo(row),
        Ok(None) => future::ready(Ok(None)).boxed_local(),
        Err(err) => future::ready(Err(err)).boxed_local(),
    };
    // The promise forgets itself: when it ends it must know which entry is its own
    let itself: Rc<OnceCell<Photo>> = Rc::new(OnceCell::new());
    let me = itself.clone();
    let fresh = rt::Promise::new(async move {
        let result = picking.await;
        // (Set before this task first ran: a promise starts when its maker next waits)
        if let Some(fresh) = me.get().cloned() {
            match &result {
                // Before anyone who waited goes on: the next to ask downloads anew
                Err(_) => forget(id, &fresh),
                Ok(found) => drop(rt::set_timeout(if found.is_some() { KEPT_MS } else { IDLE_PAUSE_MS.unsigned_abs() }, move || forget(id, &fresh))),
            }
        }
        result
    });
    let _ = itself.set(fresh.clone());
    ORIGINALS.with_borrow_mut(|originals| originals.insert(id, fresh.clone()));
    fresh
}

/// For a linked perfume that already has a cut-out: choose between the two photos and
/// queue a new cut-out when the second photo wins. (Without a cut-out yet, the choice
/// is made when the image is first needed.) Owner A's enrichment hands this to
/// `second::enrich_step`.
///
/// A plain `fn`: the download kept for the perfume is forgotten and a new one started
/// ([`original`]) when this is called; the future waits for it and then queues the
/// cut-out.
#[allow(dead_code)] // called by owner A's enrichment alone (start.rs)
pub(super) fn choose_photo(row: CatalogRow) -> LocalBoxFuture<'static, Result<()>> {
    let forgotten = ORIGINALS.with_borrow_mut(|originals| originals.remove(&row.id));
    drop(forgotten);
    let photo = original(row.id);
    async move {
        photo.await?;
        if outdated(row.id)? {
            enqueue_image(row.id, Priority::Upgrade)?;
        }
        Ok(())
    }
    .boxed_local()
}

#[cfg(test)]
#[path = "photos_test.rs"]
pub(super) mod tests;
