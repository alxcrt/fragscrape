//! The Jest tests of tests/catalog/service.test.ts about a perfume's photo ("photos that do
//! not download", "which photo is cut out"), and what no Jest test pins: the line of
//! downloads, the places given back however a download ends, how long a download is kept.
//!
//! The pictures are the ones the Jest tests draw with sharp, written by the same calls
//! (tools/golden/service_images.cjs, tests/golden/service_images/files/).
//!
//! What every test of the image half starts from is here too ([`set_up`], [`hosts`],
//! [`Gate`], ...): the tests of `render`, `images`, `upkeep` and `image_state` use it.

use rusqlite::params;

use super::*;
use crate::catalog::glass_seal::seal_glass;
use crate::catalog::names::Entry;
use crate::catalog::second::Step;
use crate::catalog::service::items::{Item, to_item};
use crate::catalog::service::{ImageSize, ImageStatus, drain_images, image, image_stored, image_worker_stand_in};
use crate::catalog::source::ListingItem;
use crate::clock;
use crate::config::{self, Config};
use crate::database::{self, Db};
use crate::errors::Error;
use crate::logger;

// ---------- what the tests are made of ----------

/// Every address a test's photo hosts were asked for, in the order they were asked.
pub(in crate::catalog::service) type Requested = Rc<RefCell<Vec<String>>>;

/// What every test of the images starts from: an empty catalog in memory, the default
/// settings (the model is BRIA), what is logged kept, and no model: the worker gives no
/// mask, but the glass repair of a stored mask runs as it does there
/// (`jest.mock('../../src/catalog/imageWorkerClient')`).
pub(in crate::catalog::service) fn set_up() -> Rc<Db> {
    config::set(Config::defaults());
    let db = database::initialize_in_memory();
    catalog::init_catalog().expect("the catalog's tables");
    logger::capture();
    image_worker_stand_in(|_, _, _| None, |mask, width, height, rgba| Some(seal_glass(mask, width, height, rgba).into_owned()));
    db
}

/// The mask of a model that works, for the tests that need one: the product is a block in
/// the middle of the photo.
pub(in crate::catalog::service) fn block(width: usize, height: usize) -> Vec<u8> {
    let mut mask = vec![0; width * height];
    for y in height / 8..height * 7 / 8 {
        mask[y * width + width / 4..y * width + width * 3 / 4].fill(255);
    }
    mask
}

/// A picture the Jest tests draw (tools/golden/service_images.cjs).
pub(in crate::catalog::service) fn golden(name: &str) -> Vec<u8> {
    let path = format!("{}/tests/golden/service_images/files/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|err| panic!("{path}: {err}"))
}

/// A photo host's answer at `url`: the picture, or a refusal (`{ ok: false }`).
pub(in crate::catalog::service) fn respond(body: Option<&[u8]>, url: &str) -> Result<net::Response> {
    Ok(match body {
        Some(body) => net::Response::new(200, body).with_header("content-type", "image/jpeg").at(url),
        None => net::Response::new(404, Vec::new()).at(url),
    })
}

/// In the network's place (`global.fetch = ...`): `answer` is asked with each address, and
/// every address asked for is written down.
pub(in crate::catalog::service) fn hosts(answer: impl Fn(&str) -> Result<net::Response> + 'static) -> Requested {
    let requested = Requested::default();
    let seen = requested.clone();
    net::stand_in(move |request| {
        seen.borrow_mut().push(request.url.clone());
        future::ready(answer(&request.url))
    });
    requested
}

/// Serve `first` for the first source's photo and `second` for the second's; `None` is a refusal.
pub(in crate::catalog::service) fn serve(first: Option<Vec<u8>>, second: Option<Vec<u8>>) -> Requested {
    hosts(move |url| respond(if url.contains("fimgs.net") { second.as_deref() } else { first.as_deref() }, url))
}

/// How many of the addresses asked for have `part` in them.
pub(in crate::catalog::service) fn asked(requested: &Requested, part: &str) -> usize {
    requested.borrow().iter().filter(|url| url.contains(part)).count()
}

/// Photo hosts that answer when the test says so.
pub(in crate::catalog::service) struct Gate {
    pub(in crate::catalog::service) requested: Requested,
    waiting: Rc<RefCell<HashMap<String, VecDeque<rt::Resolve<Result<net::Response>>>>>>,
}

impl Gate {
    pub(in crate::catalog::service) fn shut() -> Self {
        let gate = Self { requested: Requested::default(), waiting: Rc::default() };
        let (seen, waiting) = (gate.requested.clone(), gate.waiting.clone());
        net::stand_in(move |request| {
            let (resolve, answer) = rt::deferred();
            waiting.borrow_mut().entry(request.url.clone()).or_default().push_back(resolve);
            seen.borrow_mut().push(request.url);
            answer
        });
        gate
    }

    /// Answer the oldest request for `url` that waits: with the picture, or a refusal.
    pub(in crate::catalog::service) fn answer(&self, url: &str, body: Option<&[u8]>) {
        let resolve = self.waiting.borrow_mut().get_mut(url).and_then(VecDeque::pop_front).unwrap_or_else(|| panic!("{url} was not asked for"));
        resolve.resolve(respond(body, url));
    }
}

/// A perfume as the first source lists it, with a photo of its own.
pub(in crate::catalog::service) fn perfume(path: &str, key: &str, image: &str, name: &str, brand: &str) -> i64 {
    catalog::upsert_item(&ListingItem {
        path: Some(path.to_owned()),
        media_key: Some(key.to_owned()),
        image: Some(image.to_owned()),
        name: name.to_owned(),
        brand: brand.to_owned(),
        year: Some(2020),
        rating: Some(8.0),
        votes: Some(10),
        ..ListingItem::default()
    })
    .expect("a perfume")
}

/// The perfume `key` of the house Choice, with a photo at the first source and a page at
/// the second (`linkedPerfume`): which photo to use is not decided.
pub(in crate::catalog::service) fn linked_perfume(db: &Db, key: &str, sid: i64) -> i64 {
    let id = perfume(&format!("Choice/{key}"), key, &format!("perfumes/{}/{key}_{key}-choice_1200.jpg", &key[..2]), key, "Choice");
    db.run("INSERT INTO second_link (id, sid, path) VALUES (?, ?, ?)", params![id, sid, format!("/perfume/Choice/{key}-{sid}.html")]).unwrap();
    id
}

pub(in crate::catalog::service) fn row(id: i64) -> CatalogRow {
    catalog::get_by_id(id).unwrap().expect("the perfume")
}

/// The perfume's record as the service answers it (`toItem(catalog.getById(id)!, 'https://h')`).
pub(in crate::catalog::service) fn item(id: i64) -> Item {
    to_item(&row(id), "https://h").unwrap()
}

/// The perfume's page at the second source.
pub(in crate::catalog::service) fn link(id: i64) -> Link {
    second::linked(id).unwrap().into_link().expect("a link")
}

/// A cut-out's record as the Jest tests insert it, with no picture worth the name.
pub(in crate::catalog::service) fn stub_cut_out(db: &Db, id: i64, model: &str, source: &str) {
    db.run("INSERT INTO image_cache_v4 (id, width, type, data) VALUES (?, 240, 'image/webp', x'00')", [id]).unwrap();
    db.run("INSERT INTO image_meta (id, bounds, model, source) VALUES (?, NULL, ?, ?)", params![id, model, source]).unwrap();
}

/// The first source's address of a perfume's photo, as it is asked for.
pub(in crate::catalog::service) fn first_url(image: &str) -> String {
    image_url(image, 1200)
}

fn kept(id: i64) -> bool {
    ORIGINALS.with_borrow(|originals| originals.contains_key(&id))
}

fn in_line() -> usize {
    DOWNLOAD_QUEUE.with_borrow(VecDeque::len)
}

// ---------- the Jest tests ----------

mod photos_that_do_not_download {
    use super::*;

    #[test]
    fn end_the_queue_run_instead_of_spinning_the_job_gives_up_and_is_not_queued_again() {
        rt::run(async {
            let db = set_up();
            let requested = hosts(|_| Err(Error::new("network down")));
            let id = perfume("Gone/photo", "dddddd", "perfumes/dd/dddddd_no-photo-gone_1200.jpg", "No Photo", "Gone");
            db.run("UPDATE catalog SET rating = 9, votes = 5000000 WHERE id = ?", [id]).unwrap();
            // With nothing requested, the idle pass picks the most popular perfumes without a cut-out: this one first
            drain_images().await.unwrap();
            assert_eq!(db.get("SELECT attempts FROM image_jobs WHERE id = ?", [id], |row| row.get::<_, i64>(0)).unwrap(), Some(3));
            assert_eq!(asked(&requested, "dddddd"), 1);
            // A later run has nothing to do for it, and the idle pass rests after the failures
            let before = requested.borrow().len();
            drain_images().await.unwrap();
            assert_eq!(requested.borrow().len(), before);
            // Viewing it does not ask the photo host again either: "gone" is remembered for a while
            assert_eq!(image(id, ImageSize::Small).await.unwrap(), None);
            assert_eq!(image(id, ImageSize::Large).await.unwrap(), None);
            assert_eq!(requested.borrow().len(), before);
        });
    }

    #[test]
    fn fall_back_to_the_other_photo_and_reopen_the_choice_so_the_cut_out_is_not_rendered_over_and_over() {
        rt::run(async {
            let db = set_up();
            let jpeg = golden("white-64.jpg");
            let requested = hosts(move |url| respond((!url.contains("/o.77.jpg")).then_some(jpeg.as_slice()), url));
            let id = perfume("Le_Labo/fallback", "eeeeee", "perfumes/ee/eeeeee_fallback-le-labo_1200.jpg", "Fallback", "Le Labo");
            db.run("INSERT INTO second_link (id, sid, path, photo) VALUES (?, 77, ?, 1)", params![id, "/perfume/Le-Labo/Fallback-77.html"]).unwrap();
            let img = image(id, ImageSize::Small).await.unwrap().expect("an image");
            assert!(!img.is_final);
            assert_eq!(img.content_type, "image/webp");
            // The second photo was asked for once, did not download, and the first photo was used
            assert_eq!(asked(&requested, "/o.77.jpg"), 1);
            let linked = link(id);
            assert_eq!((linked.sid, linked.photo), (77, None));
            // A cut-out made from the first photo is then current, not "outdated"
            stub_cut_out(&db, id, "bria+glass3", "first");
            assert!(image_stored(id, ImageSize::Small).unwrap());
        });
    }

    #[test]
    fn count_as_work_for_the_limiter_when_the_asked_size_is_not_stored_even_if_another_size_is() {
        rt::run(async {
            let db = set_up();
            let id = perfume("Le_Labo/sizes", "abab12", "perfumes/ab/abab12_sizes-le-labo_1200.jpg", "Sizes", "Le Labo");
            assert!(!image_stored(id, ImageSize::Small).unwrap());
            stub_cut_out(&db, id, "bria+glass3", "first");
            assert!(image_stored(id, ImageSize::Small).unwrap());
            // Rendered before the largest size existed: asking for it downloads the photo again
            assert!(!image_stored(id, ImageSize::Xl).unwrap());
        });
    }

    #[test]
    fn are_not_even_asked_for_when_the_stored_address_is_another_perfumes_photo() {
        rt::run(async {
            let db = set_up();
            let jpeg = golden("white-64.jpg");
            let requested = hosts(move |url| respond(Some(&jpeg), url));
            let id = catalog::upsert_item(&ListingItem {
                path: Some("Creed/wrong-address".to_owned()),
                name: "Wrong Address".to_owned(),
                brand: "Creed".to_owned(),
                year: Some(2010),
                rating: Some(8.0),
                votes: Some(10),
                ..ListingItem::default()
            })
            .unwrap();
            // stored before photos were checked against the perfume
            db.run(
                "UPDATE catalog SET media_key = '0d9e6c', image = 'perfumes/0d/0d9e6c-ippi-patchouli-essence-de-parfum-carrement-belle_1200.jpg' WHERE id = ?",
                [id],
            )
            .unwrap();
            assert_eq!(image(id, ImageSize::Small).await.unwrap(), None);
            assert!(requested.borrow().is_empty());
        });
    }

    #[test]
    fn are_refused_when_the_photo_host_redirects_to_another_host() {
        rt::run(async {
            let _db = set_up();
            let jpeg = golden("white-64.jpg");
            let requested = hosts(move |_| respond(Some(&jpeg), "https://elsewhere.example/x.jpg"));
            let id = perfume("Le_Labo/redirected", "ffffff", "perfumes/ff/ffffff_redirected-le-labo_1200.jpg", "Redirected", "Le Labo");
            assert_eq!(image(id, ImageSize::Small).await.unwrap(), None);
            // (Not in the Jest test: it was asked for, and that answer refused)
            assert_eq!(asked(&requested, "ffffff"), 1);
        });
    }

    #[test]
    fn are_the_second_sources_for_a_perfume_the_first_source_has_no_photo_of() {
        rt::run(async {
            let _db = set_up();
            let jpeg = golden("white-64.jpg");
            let requested = hosts(move |url| respond(Some(&jpeg), url));
            let id = catalog::insert_from_search("Only Second Photo", "Maison Photo", Some(2020), None).unwrap();
            // Nothing to show until the perfume's page at the second source is known
            assert_eq!(item(id).image_status, ImageStatus::None);
            assert_eq!(image(id, ImageSize::Small).await.unwrap(), None);
            second::set_link(id, 987_654, "/perfume/Maison-Photo/Only-Second-Photo-987654.html").unwrap();
            let listed = item(id);
            assert_eq!(listed.image_status, ImageStatus::Pending);
            assert!(listed.image.as_deref().is_some_and(|image| image.contains(&format!("/images/{id}.webp"))), "{:?}", listed.image);
            let img = image(id, ImageSize::Small).await.unwrap().expect("an image");
            assert_eq!((img.content_type.as_str(), img.is_final), ("image/webp", false));
            assert_eq!(*requested.borrow(), ["https://fimgs.net/mdimg/perfume/o.987654.jpg"]);
        });
    }
}

mod which_photo_is_cut_out {
    use super::*;

    #[test]
    fn keeps_the_first_photo_when_the_second_larger_one_shows_the_bottle_in_front_of_its_box() {
        rt::run(async {
            let db = set_up();
            serve(Some(golden("lone-500.jpg")), Some(golden("boxed-2400.jpg")));
            let id = linked_perfume(&db, "c0ffe1", 9101);
            image(id, ImageSize::Small).await.unwrap();
            assert_eq!(link(id).photo, Some(false));
        });
    }

    #[test]
    fn takes_the_second_photo_when_it_is_a_sharper_one_of_the_bottle_alone() {
        rt::run(async {
            let db = set_up();
            serve(Some(golden("lone-500.jpg")), Some(golden("lone-2400.jpg")));
            let id = linked_perfume(&db, "c0ffe2", 9102);
            image(id, ImageSize::Small).await.unwrap();
            assert_eq!(link(id).photo, Some(true));
        });
    }

    #[test]
    fn never_cuts_out_the_second_sources_image_coming_soon_graphic() {
        rt::run(async {
            let db = set_up();
            serve(Some(golden("lone-500.jpg")), Some(golden("coming-soon.png")));
            let id = linked_perfume(&db, "c0ffe3", 9103);
            assert!(!image(id, ImageSize::Small).await.unwrap().expect("an image").is_final);
            // The second source has no photo of it: the first one is the choice
            let linked = link(id);
            assert_eq!((linked.photo, linked.no_photo), (Some(false), true));
            // A perfume with only that graphic has no image, and says so (no link that fails)
            let only = catalog::insert_from_search("Coming Soon", "Choice", Some(2026), None).unwrap();
            second::set_link(only, 9104, "/perfume/Choice/Coming-Soon-9104.html").unwrap();
            assert_eq!(item(only).image_status, ImageStatus::Pending);
            assert_eq!(image(only, ImageSize::Small).await.unwrap(), None);
            assert_eq!(item(only).image_status, ImageStatus::None);
            assert_eq!(item(only).image, None);
        });
    }

    #[test]
    fn goes_back_to_the_first_photo_when_the_chosen_second_one_has_become_the_coming_soon_graphic() {
        rt::run(async {
            let db = set_up();
            serve(Some(golden("lone-500.jpg")), Some(golden("coming-soon.png")));
            let id = linked_perfume(&db, "c0ffe5", 9107);
            db.run("UPDATE second_link SET photo = 1 WHERE id = ?", [id]).unwrap();
            assert!(!image(id, ImageSize::Small).await.unwrap().expect("an image").is_final);
            let linked = link(id);
            assert_eq!((linked.photo, linked.no_photo), (Some(false), true));
        });
    }

    #[test]
    fn looks_again_a_week_after_the_coming_soon_graphic_and_shows_the_photo_that_is_there_by_then() {
        rt::run(async {
            let db = set_up();
            serve(None, Some(golden("lone-800.jpg")));
            let later = catalog::insert_from_search("Photo Later", "Choice", Some(2026), None).unwrap();
            second::set_link(later, 9106, "/perfume/Choice/Photo-Later-9106.html").unwrap();
            db.run("UPDATE second_link SET photo_none_at = datetime('now', '-8 days') WHERE id = ?", [later]).unwrap();
            assert_eq!(item(later).image_status, ImageStatus::Pending);
            assert!(!image(later, ImageSize::Small).await.unwrap().expect("an image").is_final);
            assert!(!link(later).no_photo);
        });
    }

    #[test]
    fn chooses_for_a_perfume_found_through_the_search_once_its_first_photo_comes_also_when_it_comes_during_the_download() {
        rt::run(async {
            let db = set_up();
            let photo = golden("lone-500.jpg");
            let gate = Gate::shut();
            let id = catalog::insert_from_search("Leite Cafe", "Choice", Some(2025), None).unwrap();
            second::set_link(id, 9108, "/perfume/Choice/Leite-Cafe-9108.html").unwrap();
            // Its image is asked for: only the second source has a photo of it, and that is downloading
            let shown = image(id, ImageSize::Small);
            let mut passes = 0;
            while !gate.requested.borrow().iter().any(|url| url == "https://fimgs.net/mdimg/perfume/o.9108.jpg") && passes < 100 {
                passes += 1;
                rt::immediate().await;
            }
            assert!(passes < 100);
            // Meanwhile it is opened and its page at the first source is found: the first photo comes
            let found = catalog::upsert_item(&ListingItem {
                path: Some("Choice/leite-cafe".to_owned()),
                media_key: Some("c0ffe6".to_owned()),
                image: Some("perfumes/c0/c0ffe6_leite-cafe-choice_1200.jpg".to_owned()),
                name: "Leite Cafe".to_owned(),
                brand: "Choice".to_owned(),
                year: Some(2025),
                rating: Some(8.0),
                votes: Some(999_999_999),
                ..ListingItem::default()
            })
            .unwrap();
            assert_eq!(found, id);
            gate.answer("https://fimgs.net/mdimg/perfume/o.9108.jpg", Some(&photo));
            assert!(!shown.await.unwrap().expect("an image").is_final);
            // Shown from the second photo for now, with the choice open and not noted as tried: the next
            // background step makes it, not one a day later (5 December 2026: seven perfumes waited a day)
            let choice = db
                .get("SELECT photo, photo_tried_at FROM second_link WHERE id = ?", [id], |row| {
                    Ok((row.get::<_, Option<i64>>(0)?, row.get::<_, Option<String>>(1)?))
                })
                .unwrap();
            assert_eq!(choice, Some((None, None)));
            db.run("INSERT INTO image_meta (id, bounds, model, source) VALUES (?, NULL, 'bria+glass3', 'second')", [id]).unwrap();
            let asked: Rc<RefCell<Vec<i64>>> = Rc::default();
            let noted = asked.clone();
            let step = second::enrich_step(move |row| {
                noted.borrow_mut().push(row.id);
                future::ready(Ok(()))
            })
            .await;
            assert_eq!(step, Step::Chose);
            assert_eq!(*asked.borrow(), [id]);
        });
    }

    #[test]
    fn keeps_a_choice_made_by_hand_also_while_its_photo_does_not_download() {
        rt::run(async {
            let db = set_up();
            let requested = serve(Some(golden("lone-2400.jpg")), None);
            let id = linked_perfume(&db, "c0ffe4", 9105);
            second::choose_photo_by_hand(id, Some(true)).unwrap();
            // The second photo is gone for now: the first is shown meanwhile, and the choice stays
            assert!(!image(id, ImageSize::Small).await.unwrap().expect("an image").is_final);
            assert!(asked(&requested, "o.9105.jpg") > 0);
            assert_eq!(link(id).photo, Some(true));
        });
    }
}

// ---------- beyond the Jest tests ----------

const PHOTO: &[u8] = include_bytes!("../../../tests/golden/service_images/files/lone-500.jpg");

/// At most three photos are downloaded at a time; the rest wait their turn.
mod the_line_of_downloads {
    use super::*;

    fn url(n: usize) -> String {
        format!("https://photos.example/{n}.jpg")
    }

    /// Downloads started as tasks of their own, as the promises of the TypeScript were.
    fn start(numbers: std::ops::RangeInclusive<usize>) -> Vec<rt::Promise<Option<Bytes>>> {
        numbers.map(|n| rt::Promise::new(download(&url(n)))).collect()
    }

    #[test]
    fn lets_three_in_at_a_time_and_the_rest_in_the_order_they_asked() {
        rt::run(async {
            let _db = set_up();
            let gate = Gate::shut();
            let downloads = start(1..=6);
            // The places are taken, and the line joined, when the downloads are asked for
            assert_eq!((DOWNLOADING.get(), in_line()), (3, 3));
            rt::settle().await;
            assert_eq!(*gate.requested.borrow(), [url(1), url(2), url(3)]);
            // Each one that ends, however it ends, lets the next in
            gate.answer(&url(2), Some(PHOTO));
            rt::settle().await;
            assert_eq!(gate.requested.borrow()[3..], [url(4)]);
            assert_eq!((DOWNLOADING.get(), in_line()), (3, 2));
            gate.answer(&url(1), None);
            rt::settle().await;
            assert_eq!(gate.requested.borrow()[4..], [url(5)]);
            gate.answer(&url(4), Some(PHOTO));
            rt::settle().await;
            assert_eq!(gate.requested.borrow()[5..], [url(6)]);
            assert_eq!((DOWNLOADING.get(), in_line()), (3, 0));
            for n in [3, 5, 6] {
                gate.answer(&url(n), Some(PHOTO));
            }
            let bodies: Vec<Option<Bytes>> = future::join_all(downloads).await;
            assert_eq!(
                bodies,
                [
                    None,
                    Some(Bytes::from_static(PHOTO)),
                    Some(Bytes::from_static(PHOTO)),
                    Some(Bytes::from_static(PHOTO)),
                    Some(Bytes::from_static(PHOTO)),
                    Some(Bytes::from_static(PHOTO))
                ]
            );
            assert_eq!((DOWNLOADING.get(), in_line()), (0, 0));
        });
    }

    #[test]
    fn reserves_the_freed_slot_for_the_waiter_before_it_runs() {
        rt::run(async {
            let _db = set_up();
            let gate = Gate::shut();
            let (mut a, mut b, mut c, mut d) = (download(&url(1)), download(&url(2)), download(&url(3)), download(&url(4)));
            for under_way in [&mut a, &mut b, &mut c, &mut d] {
                assert!(futures::poll!(under_way).is_pending());
            }
            gate.answer(&url(1), Some(PHOTO));
            assert_eq!(a.await, Some(Bytes::from_static(PHOTO)));
            assert_eq!((DOWNLOADING.get(), in_line()), (3, 0));
            let mut e = download(&url(5));
            assert!(futures::poll!(&mut e).is_pending());
            assert!(futures::poll!(&mut d).is_pending());
            assert_eq!((DOWNLOADING.get(), in_line()), (3, 1));
            assert_eq!(*gate.requested.borrow(), [url(1), url(2), url(3), url(4)]);
            gate.answer(&url(2), Some(PHOTO));
            assert!(b.await.is_some());
            assert!(futures::poll!(&mut e).is_pending());
            assert_eq!(*gate.requested.borrow(), [url(1), url(2), url(3), url(4), url(5)]);
            drop((c, d, e));
            assert_eq!((DOWNLOADING.get(), in_line()), (0, 0));
        });
    }

    #[test]
    fn gives_the_place_back_however_a_download_ends() {
        rt::run(async {
            let _db = set_up();
            // The request fails, is refused, or answers something that is no picture
            let requested = hosts(|url| match url.rsplit('/').next() {
                Some("1.jpg") => Err(Error::new("network down")),
                Some("2.jpg") => respond(None, url),
                _ => Ok(net::Response::new(200, "<html>").with_header("content-type", "text/html").at(url)),
            });
            for n in 1..=3 {
                assert_eq!(download(&url(n)).await, None);
                assert_eq!(DOWNLOADING.get(), 0);
            }
            assert_eq!(requested.borrow().len(), 3);
            // No address at all: nothing is asked, and the place is given back
            assert_eq!(download("no address").await, None);
            assert_eq!((DOWNLOADING.get(), requested.borrow().len()), (0, 3));

            // Dropped: not begun, and half-way
            let gate = Gate::shut();
            let not_begun = download(&url(4));
            assert_eq!(DOWNLOADING.get(), 1);
            drop(not_begun);
            assert_eq!(DOWNLOADING.get(), 0);
            let mut half_way = download(&url(5));
            assert!(futures::poll!(&mut half_way).is_pending());
            assert_eq!((DOWNLOADING.get(), gate.requested.borrow().len()), (1, 1));
            drop(half_way);
            assert_eq!(DOWNLOADING.get(), 0);
        });
    }

    /// JavaScript cannot take a promise back; a Rust future can be dropped while it waits.
    #[test]
    fn a_waiting_download_that_is_dropped_leaves_the_line_and_one_dropped_with_its_turn_passes_it_on() {
        rt::run(async {
            let _db = set_up();
            let gate = Gate::shut();
            let (mut a, mut b, mut c) = (download(&url(1)), download(&url(2)), download(&url(3)));
            for under_way in [&mut a, &mut b, &mut c] {
                assert!(futures::poll!(under_way).is_pending());
            }
            let (d, e, mut f, mut g) = (download(&url(4)), download(&url(5)), download(&url(6)), download(&url(7)));
            assert_eq!(in_line(), 4);
            // One in the middle of the line leaves it: nobody is let in for that
            drop(e);
            assert_eq!((DOWNLOADING.get(), in_line()), (3, 3));
            // The first in line is given its turn and dropped before it took its place: the turn goes on
            gate.answer(&url(1), Some(PHOTO));
            assert_eq!(a.await, Some(Bytes::from_static(PHOTO)));
            assert_eq!((DOWNLOADING.get(), in_line()), (3, 2));
            drop(d);
            assert_eq!((DOWNLOADING.get(), in_line()), (3, 1));
            assert!(futures::poll!(&mut f).is_pending());
            assert!(futures::poll!(&mut g).is_pending());
            assert_eq!((DOWNLOADING.get(), in_line()), (3, 1));
            assert_eq!(*gate.requested.borrow(), [url(1), url(2), url(3), url(6)]);
            // Everything dropped: nothing under way, nobody waiting
            drop((b, c, f, g));
            assert_eq!((DOWNLOADING.get(), in_line()), (0, 0));
        });
    }

    #[test]
    fn gives_up_a_download_after_twenty_seconds_and_lets_the_next_in() {
        rt::run_paused(async {
            let _db = set_up();
            let gate = Gate::shut();
            let started = clock::now_ms();
            let downloads = start(1..=4);
            // Nothing answers: the clock jumps to the first timer, which is the three downloads' own
            assert_eq!(downloads[0].clone().await, None);
            assert_eq!(clock::now_ms() - started, 20_000);
            rt::settle().await;
            assert_eq!(*gate.requested.borrow(), [url(1), url(2), url(3), url(4)]);
            assert_eq!((DOWNLOADING.get(), in_line()), (1, 0));
            // The fourth has twenty seconds of its own from when it was let in
            assert_eq!(downloads[3].clone().await, None);
            assert_eq!(clock::now_ms() - started, 40_000);
            assert_eq!(DOWNLOADING.get(), 0);
            // (What the request is told: the same limit, and not to read a photo too large to its end)
            let seen: Rc<RefCell<Vec<(u64, usize)>>> = Rc::default();
            let noted = seen.clone();
            net::stand_in(move |request| {
                noted.borrow_mut().push((request.timeout_ms, request.max_bytes));
                future::ready(respond(Some(PHOTO), &request.url))
            });
            assert_eq!(download(&url(5)).await, Some(Bytes::from_static(PHOTO)));
            assert_eq!(*seen.borrow(), [(20_000, 25 * 1024 * 1024)]);
        });
    }

    #[test]
    fn takes_only_a_picture_of_a_size_that_is_kept_from_the_host_it_was_asked_from() {
        rt::run(async {
            let _db = set_up();
            let ok = |url: &str| net::Response::new(200, PHOTO).with_header("content-type", "image/png").at(url);
            let cases: Vec<(&str, Box<dyn Fn(&str) -> net::Response>, bool)> = vec![
                ("any image type", Box::new(ok), true),
                ("the same host over a redirect", Box::new(move |_| ok("https://photos.example/elsewhere/9.jpg?width=1")), true),
                ("another host", Box::new(move |_| ok("https://photos.example.evil.example/1.jpg")), false),
                ("another port", Box::new(move |_| ok("https://photos.example:8443/1.jpg")), false),
                ("an answer without an address", Box::new(move |_| ok("")), false),
                ("no content type", Box::new(|url| net::Response::new(200, "picture").at(url)), false),
                ("a page", Box::new(|url| net::Response::new(200, "picture").with_header("content-type", "text/html; charset=utf-8").at(url)), false),
                (
                    "a type that only ends in image/",
                    Box::new(|url| net::Response::new(200, "picture").with_header("content-type", "x-image/png").at(url)),
                    false,
                ),
                ("no bytes", Box::new(|url| net::Response::new(200, "").with_header("content-type", "image/png").at(url)), false),
                ("a refusal with a picture", Box::new(|url| net::Response::new(403, "picture").with_header("content-type", "image/png").at(url)), false),
                ("a length just kept", Box::new(move |url| ok(url).with_header("content-length", "26214400")), true),
                ("a length too large", Box::new(move |url| ok(url).with_header("content-length", "26214401")), false),
                // `Number(header) > MAX` in the TypeScript: what is no number is not larger
                ("a length that is no number", Box::new(move |url| ok(url).with_header("content-length", "many")), true),
            ];
            for (what, answer, taken) in cases {
                hosts(move |url| Ok(answer(url)));
                assert_eq!(download(&url(1)).await, taken.then(|| Bytes::from_static(PHOTO)), "{what}");
                assert_eq!(DOWNLOADING.get(), 0, "{what}");
            }
            // More bytes than are kept, with no length announced
            hosts(|url| Ok(net::Response::new(200, vec![0; MAX_PHOTO_BYTES + 1]).with_header("content-type", "image/jpeg").at(url)));
            assert_eq!(download(&url(1)).await, None);
            hosts(|url| {
                let mut photo = PHOTO.to_vec();
                photo.resize(MAX_PHOTO_BYTES, 0);
                Ok(net::Response::new(200, photo).with_header("content-type", "image/jpeg").at(url))
            });
            assert_eq!(download(&url(1)).await.map(|body| body.len()), Some(MAX_PHOTO_BYTES));
        });
    }
}

/// `original`: one download per perfume, shared and kept for a while.
mod a_downloaded_photo {
    use super::*;

    const IMAGE: &str = "perfumes/aa/aaaaaa_kept-keeper_1200.jpg";

    fn keeper() -> i64 {
        perfume("Keeper/kept", "aaaaaa", IMAGE, "Kept", "Keeper")
    }

    #[test]
    fn is_one_download_for_everyone_who_asks_and_takes_its_place_when_it_is_asked_for() {
        rt::run(async {
            let _db = set_up();
            let gate = Gate::shut();
            let id = keeper();
            let first = original(id);
            // Before anything has been waited for: the perfume was read and the download has its place
            assert_eq!(DOWNLOADING.get(), 1);
            let second = original(id);
            assert!(first.same(&second));
            assert_eq!(DOWNLOADING.get(), 1);
            rt::settle().await;
            assert_eq!(*gate.requested.borrow(), [first_url(IMAGE)]);
            // The perfume as it was when it was asked for: what happens to it since changes nothing
            catalog::raw_db().run("UPDATE catalog SET image = NULL WHERE id = ?", [id]).unwrap();
            gate.answer(&first_url(IMAGE), Some(PHOTO));
            let (a, b) = future::join(first, second).await;
            let photo = a.unwrap().expect("a photo");
            assert_eq!(photo, Original { body: Bytes::from_static(PHOTO), source: PhotoSource::First });
            // The very bytes, not a copy of them
            assert_eq!(b.unwrap().expect("a photo").body.as_ptr(), photo.body.as_ptr());
            assert_eq!(original(id).await.unwrap().expect("a photo").body.as_ptr(), photo.body.as_ptr());
            assert_eq!(gate.requested.borrow().len(), 1);
            // A perfume the catalog does not have: no photo, and nothing asked
            assert_eq!(original(999_999).await.unwrap(), None);
            assert_eq!(gate.requested.borrow().len(), 1);
        });
    }

    #[test]
    fn is_kept_two_minutes_after_it_came() {
        rt::run_paused(async {
            let _db = set_up();
            let gate = Gate::shut();
            let id = keeper();
            let photo = original(id);
            // The download takes a while: the two minutes count from its end
            rt::advance(15_000).await;
            gate.answer(&first_url(IMAGE), Some(PHOTO));
            assert!(photo.clone().await.unwrap().is_some());
            rt::advance(KEPT_MS - 1).await;
            assert!(kept(id) && original(id).same(&photo));
            rt::advance(1).await;
            assert!(!kept(id));
            // Asked for again, it is downloaded again
            let again = original(id);
            assert!(!again.same(&photo));
            rt::settle().await;
            assert_eq!(gate.requested.borrow().len(), 2);
        });
    }

    #[test]
    fn that_did_not_come_is_not_asked_for_again_for_ten_minutes() {
        rt::run_paused(async {
            let _db = set_up();
            let requested = hosts(|url| respond(None, url));
            let id = keeper();
            assert_eq!(original(id).await.unwrap(), None);
            rt::advance(599_999).await;
            assert_eq!(original(id).await.unwrap(), None);
            assert_eq!(requested.borrow().len(), 1);
            rt::advance(1).await;
            assert!(!kept(id));
            assert_eq!(original(id).await.unwrap(), None);
            assert_eq!(requested.borrow().len(), 2);
        });
    }

    #[test]
    fn whose_timer_ends_does_not_take_away_a_newer_download_of_the_perfume() {
        rt::run_paused(async {
            let _db = set_up();
            let requested = hosts(|url| respond(Some(PHOTO), url));
            let id = keeper();
            let old = original(id);
            assert!(old.clone().await.unwrap().is_some());
            rt::advance(60_000).await;
            // The photo is chosen again (the enrichment): a new download takes the old one's entry
            choose_photo(row(id)).await.unwrap();
            let new = original(id);
            assert!(!new.same(&old));
            assert_eq!(requested.borrow().len(), 2);
            // The old one's two minutes are over: the new one stays, for two minutes of its own
            rt::advance(60_000).await;
            assert!(original(id).same(&new));
            rt::advance(59_999).await;
            assert!(original(id).same(&new));
            rt::advance(1).await;
            assert!(!kept(id));
        });
    }

    #[test]
    fn that_failed_is_forgotten_at_once_and_everyone_who_waited_is_told() {
        rt::run(async {
            let _db = set_up();
            let requested = hosts(|url| respond(Some(PHOTO), url));
            let id = keeper();
            // The store cannot be read: neither the perfume nor its link
            database::fail_when(|sql| sql.contains("FROM second_link").then(database::busy));
            let (first, second) = (original(id), original(id));
            assert!(first.same(&second) && kept(id));
            let (a, b) = future::join(first, second).await;
            assert!(a.is_err_and(|err| err.is_database_busy()) && b.is_err());
            assert!(!kept(id));
            assert_eq!((DOWNLOADING.get(), requested.borrow().len()), (0, 0));
            database::fail_when(|sql| sql.contains("FROM catalog").then(database::busy));
            assert!(original(id).await.is_err());
            assert!(!kept(id));
            // The store answers again: the next to ask downloads
            database::fail_never();
            assert!(original(id).await.unwrap().is_some());
            assert_eq!(requested.borrow().len(), 1);
        });
    }
}

/// `pick_photo`, beyond the Jest tests.
mod the_choice_between_two_photos {
    use super::*;

    const SECOND: &str = "https://fimgs.net/mdimg/perfume/o.9201.jpg";

    fn image_of(key: &str) -> String {
        format!("perfumes/{}/{key}_{key}-choice_1200.jpg", &key[..2])
    }

    fn choice(db: &Db, id: i64) -> (Option<i64>, bool) {
        db.get("SELECT photo, photo_tried_at IS NOT NULL FROM second_link WHERE id = ?", [id], |row| Ok((row.get(0)?, row.get(1)?))).unwrap().expect("a link")
    }

    #[test]
    fn gives_both_downloads_their_places_at_once_and_is_made_from_what_came() {
        rt::run(async {
            let db = set_up();
            let gate = Gate::shut();
            let id = linked_perfume(&db, "c0ffa1", 9201);
            let photo = original(id);
            // Both photos are asked for before either has come
            assert_eq!(DOWNLOADING.get(), 2);
            rt::settle().await;
            assert_eq!(*gate.requested.borrow(), [first_url(&image_of("c0ffa1")), SECOND.to_owned()]);
            let (lone, sharper) = (golden("lone-500.jpg"), golden("lone-2400.jpg"));
            gate.answer(SECOND, Some(&sharper));
            rt::settle().await;
            assert_eq!(choice(&db, id), (None, false));
            gate.answer(&first_url(&image_of("c0ffa1")), Some(&lone));
            let chosen = photo.await.unwrap().expect("a photo");
            assert_eq!((chosen.source, chosen.body.len()), (PhotoSource::Second, sharper.len()));
            assert_eq!(choice(&db, id), (Some(1), true));
            assert_eq!(DOWNLOADING.get(), 0);
        });
    }

    #[test]
    fn stays_open_and_is_noted_as_tried_when_one_photo_does_not_come() {
        rt::run(async {
            let db = set_up();
            // The first does not come: the second is used for now
            let requested = serve(None, Some(golden("lone-800.jpg")));
            let id = linked_perfume(&db, "c0ffa2", 9202);
            assert_eq!(original(id).await.unwrap().expect("a photo").source, PhotoSource::Second);
            assert_eq!(choice(&db, id), (None, true));
            assert_eq!(requested.borrow().len(), 2);
            // Neither comes: no photo, and the choice is open
            serve(None, None);
            let neither = linked_perfume(&db, "c0ffa3", 9203);
            assert_eq!(original(neither).await.unwrap(), None);
            assert_eq!(choice(&db, neither), (None, true));
            // The first comes and the second's is the graphic: the first is the choice. With no
            // first photo either, nothing is chosen
            serve(None, Some(golden("coming-soon.png")));
            let graphic = linked_perfume(&db, "c0ffa4", 9204);
            assert_eq!(original(graphic).await.unwrap(), None);
            assert_eq!(choice(&db, graphic), (None, false));
            assert!(link(graphic).no_photo);
        });
    }

    #[test]
    fn does_not_let_a_photo_that_cannot_be_measured_win() {
        rt::run(async {
            let db = set_up();
            // The second source answers something that is no picture under a picture's type
            serve(Some(golden("lone-500.jpg")), Some(b"not a picture at all".to_vec()));
            let id = linked_perfume(&db, "c0ffa5", 9205);
            assert_eq!(original(id).await.unwrap().expect("a photo").source, PhotoSource::First);
            assert_eq!(choice(&db, id), (None, true));
            assert!(!link(id).no_photo);
            // A second source photo can be used while the first is unreadable.
            serve(Some(b"not a picture at all".to_vec()), Some(golden("lone-2400.jpg")));
            let other = linked_perfume(&db, "c0ffa6", 9206);
            assert_eq!(original(other).await.unwrap().expect("a photo").source, PhotoSource::Second);
            assert_eq!(choice(&db, other), (None, true));
        });
    }

    #[test]
    fn links_a_perfume_whose_brand_listing_is_stored_before_it_chooses() {
        rt::run(async {
            let db = set_up();
            let requested = serve(Some(golden("lone-500.jpg")), Some(golden("lone-2400.jpg")));
            let entry =
                Entry { sid: 9207, path: "/perfume/Choice/Linked-Now-9207.html".to_owned(), name: "Linked Now".to_owned(), year: Some(2020), gender: None };
            db.run("INSERT INTO second_brand (key, entries) VALUES ('choice', ?)", [js::json(&[entry])]).unwrap();
            let id = perfume("Choice/linked-now", "c0ffa7", "perfumes/c0/c0ffa7_linked-now-choice_1200.jpg", "Linked Now", "Choice");
            assert_eq!(second::linked(id).unwrap(), Linked::Unknown);
            assert_eq!(original(id).await.unwrap().expect("a photo").source, PhotoSource::Second);
            let linked = link(id);
            assert_eq!((linked.sid, linked.photo), (9207, Some(true)));
            assert_eq!(
                *requested.borrow(),
                [first_url("perfumes/c0/c0ffa7_linked-now-choice_1200.jpg"), "https://fimgs.net/mdimg/perfume/o.9207.jpg".to_owned()]
            );
            // A perfume the listing does not have: no counterpart, and the first photo
            let alone = perfume("Choice/alone", "c0ffa8", "perfumes/c0/c0ffa8_alone-choice_1200.jpg", "Alone", "Choice");
            assert_eq!(original(alone).await.unwrap().expect("a photo").source, PhotoSource::First);
            assert_eq!(second::linked(alone).unwrap(), Linked::Nowhere);
            // A brand whose listing is not stored is not asked for here: that would take a page request
            let unknown = perfume("Elsewhere/unknown", "c0ffa9", "perfumes/c0/c0ffa9_unknown-elsewhere_1200.jpg", "Unknown", "Elsewhere");
            assert_eq!(original(unknown).await.unwrap().expect("a photo").source, PhotoSource::First);
            assert_eq!(second::linked(unknown).unwrap(), Linked::Unknown);
            assert_eq!(requested.borrow().len(), 4);
        });
    }

    #[test]
    fn shows_the_first_photo_when_the_link_cannot_be_made_now() {
        rt::run(async {
            let db = set_up();
            let requested = serve(Some(golden("lone-500.jpg")), Some(golden("lone-2400.jpg")));
            let entry = Entry { sid: 9208, path: "/perfume/Choice/Not-Now-9208.html".to_owned(), name: "Not Now".to_owned(), year: Some(2020), gender: None };
            db.run("INSERT INTO second_brand (key, entries) VALUES ('choice', ?)", [js::json(&[entry])]).unwrap();
            let id = perfume("Choice/not-now", "c0ffb1", "perfumes/c0/c0ffb1_not-now-choice_1200.jpg", "Not Now", "Choice");
            // The link is found but cannot be written
            database::fail_when(|sql| sql.contains("INTO second_link").then(database::busy));
            assert_eq!(original(id).await.unwrap().expect("a photo").source, PhotoSource::First);
            database::fail_never();
            assert_eq!(second::linked(id).unwrap(), Linked::Unknown);
            assert_eq!(requested.borrow().len(), 1);
        });
    }

    /// The TypeScript waits for both photos with `Promise.all`: a failure of the second
    /// one's bookkeeping fails the choice at once. Here the first photo's download is given
    /// up with it (in JavaScript it ran on with nobody waiting), and its place given back.
    #[test]
    fn fails_when_the_store_does_and_gives_the_places_back() {
        rt::run(async {
            let db = set_up();
            let gate = Gate::shut();
            let id = linked_perfume(&db, "c0ffb2", 9209);
            db.run("UPDATE second_link SET photo_none_at = datetime('now') WHERE id = ?", [id]).unwrap();
            let photo = original(id);
            rt::settle().await;
            assert_eq!(DOWNLOADING.get(), 2);
            // The second photo comes, and that it is a photo cannot be written down; the first is still on its way
            database::fail_when(|sql| sql.contains("SET photo_none_at").then(database::busy));
            gate.answer("https://fimgs.net/mdimg/perfume/o.9209.jpg", Some(&golden("lone-800.jpg")));
            assert!(photo.await.is_err_and(|err| err.is_database_busy()));
            assert_eq!(DOWNLOADING.get(), 0);
            assert!(!kept(id));
            database::fail_never();

            // The choice is made and cannot be stored: no photo is answered, and the next to ask chooses again
            let requested = serve(Some(golden("lone-500.jpg")), Some(golden("lone-2400.jpg")));
            database::fail_when(|sql| sql.contains("UPDATE second_link SET photo = ").then(database::busy));
            assert!(original(id).await.is_err());
            assert_eq!((DOWNLOADING.get(), kept(id)), (0, false));
            database::fail_never();
            assert_eq!(original(id).await.unwrap().expect("a photo").source, PhotoSource::Second);
            assert_eq!(requested.borrow().len(), 4);
            assert_eq!(choice(&db, id), (Some(1), true));
        });
    }
}

/// `choose_photo`: the enrichment's choice for a perfume that has a cut-out already.
mod a_photo_chosen_for_a_perfume_with_a_cut_out {
    use super::*;

    fn priority(db: &Db, id: i64) -> Option<i64> {
        db.get("SELECT priority FROM image_jobs WHERE id = ?", [id], |row| row.get(0)).unwrap()
    }

    #[test]
    fn queues_a_new_cut_out_when_the_other_photo_wins_and_none_when_the_choice_stays() {
        rt::run(async {
            let db = set_up();
            let requested = serve(Some(golden("lone-500.jpg")), Some(golden("lone-2400.jpg")));
            let id = linked_perfume(&db, "c0ffc1", 9301);
            stub_cut_out(&db, id, "bria+glass3", "first");
            choose_photo(row(id)).await.unwrap();
            assert_eq!(link(id).photo, Some(true));
            // Behind everything that is viewed or about to be shown
            assert_eq!(priority(&db, id), Some(Priority::Upgrade as i64));
            assert_eq!(requested.borrow().len(), 2);

            serve(Some(golden("lone-500.jpg")), Some(golden("boxed-2400.jpg")));
            let stays = linked_perfume(&db, "c0ffc2", 9302);
            stub_cut_out(&db, stays, "bria+glass3", "first");
            choose_photo(row(stays)).await.unwrap();
            assert_eq!(link(stays).photo, Some(false));
            assert_eq!(priority(&db, stays), None);
        });
    }

    #[test]
    fn downloads_anew_whatever_was_kept_and_fails_when_the_download_does() {
        rt::run(async {
            let db = set_up();
            let requested = serve(Some(golden("lone-500.jpg")), None);
            let id = linked_perfume(&db, "c0ffc3", 9303);
            stub_cut_out(&db, id, "bria+glass3", "first");
            // The second photo did not come: the first is kept as the photo for now
            let before = original(id);
            assert_eq!(before.clone().await.unwrap().expect("a photo").source, PhotoSource::First);
            assert_eq!(requested.borrow().len(), 2);
            // It comes now, and the choice is made from a download of its own
            let requested = serve(Some(golden("lone-500.jpg")), Some(golden("lone-2400.jpg")));
            let choosing = choose_photo(row(id));
            // (Begun when it is asked for: the kept download is forgotten, the new one has its places)
            assert!(!original(id).same(&before));
            assert_eq!(DOWNLOADING.get(), 2);
            choosing.await.unwrap();
            assert_eq!(requested.borrow().len(), 2);
            assert_eq!(link(id).photo, Some(true));
            assert_eq!(priority(&db, id), Some(0));

            database::fail_when(|sql| sql.contains("FROM second_link").then(database::busy));
            assert!(choose_photo(row(id)).await.is_err());
            database::fail_never();
        });
    }
}
