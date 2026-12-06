//! The Jest tests of tests/catalog/service.test.ts about answering an image ("opaqueBounds",
//! "images made to order"), the halves of tests/catalog/pinned.test.ts that ask the service
//! (`src/catalog/pinned_test.rs` stops where the service begins), and what no Jest test
//! pins: the plain photo and the largest size made once however many ask, what is read and
//! queued for each answer, and what a failure leaves behind.

use std::cell::Cell;
use std::rc::Rc;

use regex::Regex;

use super::*;
use crate::catalog::catalog::ImageBounds;
use crate::catalog::image_variant::Format;
use crate::catalog::pinned::{pin_cutout, unpin_cutout};
use crate::catalog::service::photos::tests::{
    Gate, asked, block, first_url, golden, hosts, item, link, linked_perfume, perfume, respond, serve, set_up, stub_cut_out,
};
use crate::catalog::service::{ImageStatus, backfill_image_aspect, drain_images, image_worker_stand_in};
use crate::database::{self, Db};
use crate::errors::Error;

// ---------- what the tests are made of ----------

const IMAGE: &str = "perfumes/bb/bb22c0_shown-creed_1200.jpg";

/// A perfume with a photo at the first source and no page at the second.
fn shown() -> i64 {
    perfume("Creed/shown", "bb22c0", IMAGE, "Shown", "Creed")
}

/// How many statements with `part` in them were run since, counted without failing any.
fn statements(part: &'static str) -> Rc<Cell<usize>> {
    let count = Rc::new(Cell::new(0));
    let counted = count.clone();
    database::fail_when(move |sql| {
        if sql.contains(part) {
            counted.set(counted.get() + 1);
        }
        None
    });
    count
}

fn side(picture: &[u8]) -> (usize, usize) {
    let size = pixels::metadata(picture).unwrap();
    (size.width, size.height)
}

fn priority(db: &Db, id: i64) -> Option<i64> {
    db.get("SELECT priority FROM image_jobs WHERE id = ?", [id], |row| row.get(0)).unwrap()
}

fn same_bytes(a: &Bytes, b: &Bytes) -> bool {
    a.as_ptr() == b.as_ptr() && a.len() == b.len()
}

/// A model that works (the product is a block in the middle), with a glass repair that
/// leaves its mask alone.
fn model() {
    image_worker_stand_in(|_, width, height| Some(block(width, height)), |mask, _, _, _| Some(mask.to_vec()));
}

/// Let the queue, which nobody waits for, get as far as `reached`.
async fn until(mut reached: impl FnMut() -> bool) {
    let started = std::time::Instant::now();
    while !reached() {
        assert!(started.elapsed().as_secs() < 60, "the queue did not get there");
        rt::immediate().await;
    }
}

fn trimmed(width: u32) -> Variant {
    Variant { width, trim: true, pad: 0.0, bg: None, format: Format::Webp }
}

/// A red block on nothing, 400 px square: the cut-out of the Jest test, stored in every size.
fn red_block(id: i64, bounds: Option<&ImageBounds>) {
    let webp = golden("red-block-400.webp");
    for width in [240, 720, 1440] {
        catalog::set_image(id, width, "image/webp", &webp).unwrap();
    }
    catalog::set_image_meta(id, bounds, Some("bria+glass3"), Some("first"), Some(0.313)).unwrap();
}

// ---------- the Jest tests ----------

mod opaque_bounds_as_the_service_exports_it {
    use crate::catalog::service::opaque_bounds;

    #[test]
    fn returns_the_opaque_box_as_fractions() {
        let (w, h) = (10, 20);
        let mut rgba = vec![0; w * h * 4];
        for y in 5..15 {
            for x in 2..8 {
                rgba[(y * w + x) * 4 + 3] = 255;
            }
        }
        let bounds = opaque_bounds(&rgba, w, h).expect("a box");
        assert_eq!((bounds.x, bounds.y, bounds.w, bounds.h), (0.2, 0.25, 0.6, 0.5));
    }

    #[test]
    fn is_null_for_a_fully_transparent_image() {
        assert_eq!(opaque_bounds(&[0; 16], 2, 2), None);
    }
}

mod images_made_to_order {
    use super::*;

    #[test]
    fn are_cut_from_the_stored_cut_out_by_its_recorded_box_and_listed_with_every_perfume() {
        rt::run(async {
            let _db = set_up();
            let id = perfume("Creed/made-to-order", "bb22c1", "perfumes/bb/bb22c1_made-to-order-creed_1200.jpg", "Made To Order", "Creed");
            red_block(id, Some(&ImageBounds { x: 0.25, y: 0.1, w: 0.25, h: 0.8 }));

            let variant = trimmed(240);
            let first = image_variant(id, &variant).await.unwrap().expect("an image");
            assert_eq!((first.content_type.as_str(), first.is_final), ("image/webp", true));
            assert_eq!(side(&first.body), (75, 240));
            // made once: kept in memory, and two requests at the same moment share the work
            assert!(image_variant_ready(id, &variant).unwrap());
            assert!(same_bytes(&image_variant(id, &variant).await.unwrap().expect("an image").body, &first.body));
            let other = Variant { width: 96, ..variant.clone() };
            assert!(!image_variant_ready(id, &other).unwrap());
            let (a, b) = future::join(image_variant(id, &other), image_variant(id, &other)).await;
            assert!(same_bytes(&a.unwrap().expect("an image").body, &b.unwrap().expect("an image").body));
            assert_eq!(image_variant(999_999, &variant).await.unwrap(), None);

            let listed = item(id);
            assert_eq!((listed.image_status, listed.image_aspect), (ImageStatus::Ready, Some(0.313)));
            let address = Regex::new(r"^https://h/images/\d+\.webp\?fit=trim&v=\d+&t=\d+$").unwrap();
            assert!(listed.image_trimmed.as_deref().is_some_and(|trimmed| address.is_match(trimmed)), "{:?}", listed.image_trimmed);
            assert!(listed.image.as_deref().is_some_and(|image| !image.contains("fit=trim")), "{:?}", listed.image);
        });
    }

    #[test]
    fn record_the_trimmed_proportions_of_cut_outs_rendered_before_they_were() {
        rt::run(async {
            let _db = set_up();
            let id = perfume("Creed/no-aspect", "bb22c2", "perfumes/bb/bb22c2_no-aspect-creed_1200.jpg", "No Aspect", "Creed");
            catalog::set_image(id, 240, "image/webp", &golden("black-300x400.webp")).unwrap();
            catalog::set_image_meta(id, Some(&ImageBounds { x: 0.25, y: 0.0, w: 0.5, h: 1.0 }), Some("bria+glass3"), Some("first"), None).unwrap();
            assert_eq!(catalog::get_image_meta(id).unwrap().expect("its record").aspect, None);
            backfill_image_aspect().await.unwrap();
            // half of 300 wide, all of 400 tall
            assert_eq!(catalog::get_image_meta(id).unwrap().expect("its record").aspect, Some(0.375));
        });
    }
}

/// tests/catalog/pinned.test.ts, from where `src/catalog/pinned_test.rs` leaves its third
/// and fourth test: what the service makes of a cut-out put in by hand.
mod a_cut_out_put_in_by_hand {
    use super::*;

    /// A bottle-shaped block on nothing, as the Jest tests of the pinned cut-outs draw it
    /// (tools/golden/pinned.cjs).
    fn picture(name: &str) -> Vec<u8> {
        let path = format!("{}/tests/golden/pinned/files/{name}", env!("CARGO_MANIFEST_DIR"));
        std::fs::read(&path).unwrap_or_else(|err| panic!("{path}: {err}"))
    }

    fn pinned_perfume(name: &str, key: &str) -> i64 {
        perfume(&format!("Pinned/{name}"), key, &format!("perfumes/pi/{key}_{}-pinned_1200.jpg", name.to_lowercase()), name, "Pinned")
    }

    #[test]
    fn is_left_alone_by_the_pipeline_no_other_recipe_and_no_photo_choice_renders_it_again() {
        rt::run(async {
            let db = set_up();
            let id = pinned_perfume("Kept", "pin001");
            pin_cutout(id, picture("jest-cutout-255.webp"), "file", None).await.unwrap();
            // A cut-out of the pipeline's own with this record would be made again twice over: its
            // "model" is not the current recipe, and the other source's photo has been chosen since
            db.run("INSERT INTO second_link (id, sid, path, photo) VALUES (?, 4242, ?, 1)", params![id, "/perfume/Pinned/Kept-4242.html"]).unwrap();
            assert!(image_stored(id, ImageSize::Small).unwrap());
            let requested = hosts(|_| Err(Error::new("no network in this test")));
            let before = catalog::get_image(id, 1440).unwrap().expect("the largest size").data;
            let answer = image(id, ImageSize::Xl).await.unwrap().expect("an image");
            assert!(answer.is_final);
            assert_eq!(answer.body, before);
            assert!(!catalog::image_job_queued(id).unwrap());
            // Even a job left over from before the pin is dropped without a download
            catalog::enqueue_image_job(id, 2).unwrap();
            drain_images().await.unwrap();
            assert!(!catalog::image_job_queued(id).unwrap());
            assert_eq!(asked(&requested, "4242") + asked(&requested, "kept"), 0);
            assert_eq!(catalog::get_image(id, 1440).unwrap().expect("the largest size").data, before);
        });
    }

    #[test]
    fn goes_back_to_the_pipeline_when_unpinned_served_until_its_turn_comes_then_rendered_again() {
        rt::run(async {
            let _db = set_up();
            let id = pinned_perfume("Unpinned", "pin002");
            assert_eq!(unpin_cutout(id), Ok(false));
            pin_cutout(id, picture("jest-cutout-254.png"), "file", None).await.unwrap();
            assert_eq!(unpin_cutout(id), Ok(true));
            let meta = catalog::get_image_meta(id).unwrap().expect("its record");
            assert_eq!((meta.model.as_deref(), meta.pinned), (Some("stale"), None));
            assert!(catalog::image_job_queued(id).unwrap());
            assert!(catalog::get_image(id, 240).unwrap().is_some());
            // Stored, but no longer an answer the limiter may wave through as final
            assert!(!image_stored(id, ImageSize::Small).unwrap());
            assert_eq!(unpin_cutout(id), Ok(false));
        });
    }

    /// Not in the Jest tests, which have no model: "then rendered again".
    #[test]
    fn is_made_from_the_photo_again_when_the_turn_of_an_unpinned_one_comes() {
        rt::run(async {
            let _db = set_up();
            model();
            let requested = serve(Some(golden("lone-500.jpg")), None);
            let id = pinned_perfume("Again", "pin003");
            pin_cutout(id, picture("jest-cutout-255.webp"), "by hand", None).await.unwrap();
            // Pinned: an image made to order is cut from it, and the queue leaves it alone
            assert!(image_variant(id, &trimmed(96)).await.unwrap().expect("an image").is_final);
            drain_images().await.unwrap();
            assert!(requested.borrow().is_empty());
            let pinned = catalog::get_image(id, 240).unwrap().expect("the small size").data;
            assert_eq!(unpin_cutout(id), Ok(true));
            // Served until its turn comes
            let served = image(id, ImageSize::Small).await.unwrap().expect("an image");
            assert!(served.is_final);
            assert_eq!(served.body, pinned);
            until(|| !catalog::image_job_queued(id).unwrap()).await;
            let meta = catalog::get_image_meta(id).unwrap().expect("its record");
            assert_eq!((meta.model.as_deref(), meta.source.as_deref(), meta.pinned), (Some("bria+glass3"), Some("first"), None));
            assert_ne!(catalog::get_image(id, 240).unwrap().expect("the small size").data, pinned);
            assert!(image_stored(id, ImageSize::Small).unwrap());
            assert_eq!(requested.borrow().len(), 1);
        });
    }
}

// ---------- beyond the Jest tests: an image request ----------

mod an_image_request {
    use super::*;

    #[test]
    fn is_answered_with_the_stored_cut_out_and_its_render_time_and_starts_nothing() {
        rt::run(async {
            let db = set_up();
            let requested = serve(Some(golden("white-64.jpg")), None);
            let id = shown();
            stub_cut_out(&db, id, "bria+glass3", "first");
            db.run("UPDATE image_meta SET rendered_at = '2026-11-28 00:54:00' WHERE id = ?", [id]).unwrap();
            let answer = image(id, ImageSize::Small).await.unwrap().expect("an image");
            assert_eq!(
                answer,
                ImageResult { body: Bytes::from_static(&[0]), content_type: "image/webp".to_owned(), is_final: true, version: Some(1_795_827_240) }
            );
            assert!(image_stored(id, ImageSize::Small).unwrap());
            rt::settle().await;
            assert!(!catalog::image_job_queued(id).unwrap() && requested.borrow().is_empty());
            // A render time that is none is no version
            db.run("UPDATE image_meta SET rendered_at = 'never' WHERE id = ?", [id]).unwrap();
            assert_eq!(image(id, ImageSize::Small).await.unwrap().expect("an image").version, None);
        });
    }

    #[test]
    fn keeps_serving_an_outdated_cut_out_and_moves_its_re_render_up_the_queue() {
        rt::run(async {
            let db = set_up();
            serve(Some(golden("white-64.jpg")), None);
            let id = shown();
            stub_cut_out(&db, id, "bria-int8", "first");
            // Waiting for its re-render behind everything else
            catalog::enqueue_image_job(id, Priority::Upgrade as i64).unwrap();
            assert!(!image_stored(id, ImageSize::Small).unwrap());
            let answer = image(id, ImageSize::Small).await.unwrap().expect("an image");
            assert!(answer.is_final);
            assert_eq!(answer.body, [0u8].as_slice());
            assert_eq!(priority(&db, id), Some(Priority::Viewed as i64));
        });
    }

    #[test]
    fn has_no_answer_for_a_perfume_the_catalog_does_not_have_or_one_without_a_photo() {
        rt::run(async {
            let _db = set_up();
            let requested = serve(Some(golden("white-64.jpg")), Some(golden("white-64.jpg")));
            assert_eq!(image(999_999, ImageSize::Small).await.unwrap(), None);
            let photoless = catalog::insert_from_search("No Photo", "Creed", Some(2020), None).unwrap();
            for size in [ImageSize::Small, ImageSize::Large, ImageSize::Xl] {
                assert_eq!(image(photoless, size).await.unwrap(), None);
                assert!(!image_stored(photoless, size).unwrap());
            }
            rt::settle().await;
            // Nothing was queued or asked for either of them
            assert_eq!(catalog::image_queue_length().unwrap(), 0);
            assert!(requested.borrow().is_empty());
        });
    }

    #[test]
    fn is_answered_with_the_plain_photo_in_the_size_asked_while_the_cut_out_is_queued() {
        rt::run(async {
            let db = set_up();
            let requested = serve(Some(golden("lone-2400.jpg")), None);
            let id = shown();
            let large = image(id, ImageSize::Large);
            // Before anything is waited for: the cut-out is queued as one that is viewed, the
            // queue is started, and the photo is asked for
            assert_eq!(priority(&db, id), Some(2));
            let large = large.await.unwrap().expect("an image");
            assert_eq!((large.content_type.as_str(), large.is_final, large.version), ("image/webp", false, None));
            assert_eq!(side(&large.body), (720, 720));
            // Every size is stored with it: from now on each is answered from the store
            let written = statements("INTO image_plain");
            for (size, pixels) in [(ImageSize::Small, 240), (ImageSize::Large, 720), (ImageSize::Xl, 1440)] {
                assert_eq!(catalog::get_plain_image(id, size.width()).unwrap().map(|plain| side(&plain)), Some((pixels, pixels)));
                // Stored, and its cut-out queued: the limiter need not count the request as work
                assert!(image_stored(id, size).unwrap());
                let again = image(id, size).await.unwrap().expect("an image");
                assert!(!again.is_final);
                assert_eq!(side(&again.body), (pixels, pixels));
            }
            assert_eq!(written.get(), 0);
            database::fail_never();
            assert_eq!(requested.borrow().len(), 1);
            // No model: the job stays queued, with one try behind it
            until(|| db.get("SELECT attempts FROM image_jobs WHERE id = ?", [id], |row| row.get::<_, i64>(0)).unwrap() == Some(1)).await;
            assert!(catalog::image_job_queued(id).unwrap());
            assert!(!catalog::has_final_image(id, 240).unwrap());
        });
    }

    #[test]
    fn makes_the_plain_sizes_once_however_many_ask_at_once() {
        rt::run(async {
            let _db = set_up();
            let gate = Gate::shut();
            let id = shown();
            let written = statements("INTO image_plain");
            let asking = [ImageSize::Small, ImageSize::Large, ImageSize::Xl, ImageSize::Small, ImageSize::Large].map(|size| image(id, size));
            assert_eq!(PLAIN_IN_THE_MAKING.with_borrow(HashMap::len), 1);
            rt::settle().await;
            assert_eq!(gate.requested.borrow().len(), 1);
            gate.answer(&first_url(IMAGE), Some(&golden("lone-500.jpg")));
            let answers: Vec<ImageResult> = future::join_all(asking).await.into_iter().map(|answer| answer.unwrap().expect("an image")).collect();
            // One download, one decode, one encode of each size, one write of each
            assert_eq!(written.get(), 3);
            assert_eq!(gate.requested.borrow().len(), 1);
            assert_eq!(answers.iter().map(|answer| side(&answer.body).0).collect::<Vec<_>>(), [240, 500, 500, 240, 500]);
            assert!(same_bytes(&answers[0].body, &answers[3].body) && same_bytes(&answers[1].body, &answers[4].body));
            assert!(answers.iter().all(|answer| !answer.is_final));
            // The work under way is forgotten when it ends
            assert_eq!(PLAIN_IN_THE_MAKING.with_borrow(HashMap::len), 0);
        });
    }

    #[test]
    fn skips_an_unreadable_photo_and_retries_after_a_store_failure() {
        rt::run(async {
            let _db = set_up();
            let id = shown();
            // Something that is no picture, under a picture's type
            hosts(|url| respond(Some(b"no picture"), url));
            let (a, b) = future::join(image(id, ImageSize::Small), image(id, ImageSize::Large)).await;
            assert_eq!((a.unwrap(), b.unwrap()), (None, None));
            assert_eq!(PLAIN_IN_THE_MAKING.with_borrow(HashMap::len), 0);
            assert_eq!(catalog::get_plain_image(id, 240).unwrap(), None);

            // The store fails at the second size: the first stays, and is answered from then on
            let other = perfume("Creed/other", "bb22c9", "perfumes/bb/bb22c9_other-creed_1200.jpg", "Other", "Creed");
            let requested = serve(Some(golden("lone-500.jpg")), None);
            let written = Rc::new(Cell::new(0));
            let counted = written.clone();
            database::fail_when(move |sql| (sql.contains("INTO image_plain") && counted.replace(counted.get() + 1) == 1).then(database::busy));
            let (a, b) = future::join(image(other, ImageSize::Small), image(other, ImageSize::Large)).await;
            assert!(a.is_err_and(|err| err.is_database_busy()) && b.is_err());
            assert_eq!(PLAIN_IN_THE_MAKING.with_borrow(HashMap::len), 0);
            database::fail_never();
            assert!(catalog::get_plain_image(other, 240).unwrap().is_some() && catalog::get_plain_image(other, 720).unwrap().is_none());
            assert!(image(other, ImageSize::Small).await.unwrap().is_some());
            // The size that is missing makes all three again, from the photo that is kept
            assert_eq!(side(&image(other, ImageSize::Large).await.unwrap().expect("an image").body), (500, 500));
            assert!(catalog::get_plain_image(other, 1440).unwrap().is_some());
            assert_eq!(requested.borrow().len(), 1);
        });
    }

    #[test]
    fn counts_as_stored_only_what_is_answered_without_a_download_or_a_new_job() {
        rt::run(async {
            let db = set_up();
            let id = shown();
            let stored = |size| image_stored(id, size).unwrap();
            assert!(!stored(ImageSize::Small));
            // The plain photo is stored but its cut-out is not queued (any more): a request queues it
            catalog::set_plain_image(id, 240, b"plain").unwrap();
            assert!(!stored(ImageSize::Small));
            catalog::enqueue_image_job(id, 1).unwrap();
            assert!(stored(ImageSize::Small) && !stored(ImageSize::Large));
            // A job that gave up is still a job: nothing queues it again
            db.run("UPDATE image_jobs SET attempts = 3 WHERE id = ?", [id]).unwrap();
            assert!(stored(ImageSize::Small));
            // The cut-out, current and outdated
            stub_cut_out(&db, id, "bria+glass3", "first");
            db.exec("DELETE FROM image_jobs").unwrap();
            assert!(stored(ImageSize::Small) && !stored(ImageSize::Large));
            db.run("UPDATE image_meta SET model = 'isnet' WHERE id = ?", [id]).unwrap();
            assert!(!stored(ImageSize::Small));
            // It is asked without reading a picture
            let read = statements("SELECT data FROM image_plain");
            assert!(!stored(ImageSize::Large));
            assert_eq!(read.get(), 0);
            database::fail_never();
        });
    }
}

/// A cut-out rendered before the largest size existed gets that size built from its photo
/// and the mask of its large size.
mod the_largest_size_of_an_older_cut_out {
    use super::*;

    /// A perfume whose cut-out was made from `photo` by the tests' model, and its largest size as it was made.
    async fn cut_out_without_its_largest_size(db: &Db, photo: &str) -> (i64, Vec<u8>) {
        model();
        serve(Some(golden(photo)), None);
        let id = shown();
        drain_images().await.unwrap();
        let xl = catalog::get_image(id, 1440).unwrap().expect("the largest size").data;
        db.run("DELETE FROM image_cache_v4 WHERE id = ? AND width = 1440", [id]).unwrap();
        (id, xl)
    }

    #[test]
    fn is_built_from_the_photo_and_the_stored_mask_once_and_stored() {
        rt::run(async {
            let db = set_up();
            let (id, made) = cut_out_without_its_largest_size(&db, "lone-2400.jpg").await;
            assert!(!image_stored(id, ImageSize::Xl).unwrap());
            let written = statements("INTO image_cache_v4");
            let (a, b) = future::join(image(id, ImageSize::Xl), image(id, ImageSize::Xl)).await;
            let (a, b) = (a.unwrap().expect("an image"), b.unwrap().expect("an image"));
            assert_eq!(XL_IN_THE_MAKING.with_borrow(HashMap::len), 0);
            assert_eq!(written.get(), 1);
            database::fail_never();
            // The cut-out, with no render time of its own in the answer (as the TypeScript answers it)
            assert_eq!((a.content_type.as_str(), a.is_final, a.version), ("image/webp", true, None));
            assert!(same_bytes(&a.body, &b.body));
            assert_eq!(catalog::get_image(id, 1440).unwrap().expect("the largest size").data, a.body);
            assert!(image_stored(id, ImageSize::Xl).unwrap());
            assert!(!catalog::image_job_queued(id).unwrap());
            // The photo's pixels under the large size's mask, brought to the photo's size: what was made at first, nearly
            let (built, first) = (pixels::decode_rgba(&a.body).unwrap(), pixels::decode_rgba(&made).unwrap());
            assert_eq!((built.width, built.height), (1440, 1440));
            let alpha = |picture: &Image, x: usize, y: usize| picture.data[(y * 1440 + x) * 4 + 3];
            assert_eq!((alpha(&built, 100, 720), alpha(&built, 720, 720), alpha(&built, 720, 100)), (0, 255, 0));
            let differing = built.data.as_chunks::<4>().0.iter().zip(first.data.as_chunks::<4>().0).filter(|(a, b)| a[3].abs_diff(b[3]) > 32).count();
            // (only along the block's edge, where the mask was scaled down and up again)
            assert!(differing < 1440 * 4 * 6, "{differing} pixels differ in their alpha");
            // From then on it is the stored size like any other, with the cut-out's render time
            let again = image(id, ImageSize::Xl).await.unwrap().expect("an image");
            assert!(again.version.is_some() && same_content(&again.body, &a.body));
        });
    }

    fn same_content(a: &Bytes, b: &Bytes) -> bool {
        a == b
    }

    #[test]
    fn is_not_built_from_the_other_sources_photo_the_plain_photo_is_answered_instead() {
        rt::run(async {
            let db = set_up();
            let (id, _) = cut_out_without_its_largest_size(&db, "lone-500.jpg").await;
            // The record says the cut-out shows the second source's photo; what downloads is the first one's
            db.run("UPDATE image_meta SET source = 'second' WHERE id = ?", [id]).unwrap();
            let answer = image(id, ImageSize::Xl).await.unwrap().expect("an image");
            assert!(!answer.is_final);
            assert!(!catalog::has_final_image(id, 1440).unwrap());
            assert_eq!(XL_IN_THE_MAKING.with_borrow(HashMap::len), 0);
            // Not outdated (no choice was made for the second photo), so nothing is queued for it
            assert!(!catalog::image_job_queued(id).unwrap());
        });
    }

    #[test]
    fn is_not_built_without_the_photo_and_fails_when_the_store_does() {
        rt::run(async {
            let db = set_up();
            let (id, _) = cut_out_without_its_largest_size(&db, "lone-500.jpg").await;
            // The photo is chosen again, and does not come
            let requested = serve(None, None);
            choose_again(id).await;
            assert_eq!(image(id, ImageSize::Xl).await.unwrap(), None);
            assert_eq!(requested.borrow().len(), 1);
            assert_eq!(XL_IN_THE_MAKING.with_borrow(HashMap::len), 0);

            // It comes, and the size that was built cannot be stored
            serve(Some(golden("lone-500.jpg")), None);
            choose_again(id).await;
            database::fail_when(|sql| sql.contains("INTO image_cache_v4").then(database::busy));
            assert!(image(id, ImageSize::Xl).await.is_err_and(|err| err.is_database_busy()));
            assert_eq!(XL_IN_THE_MAKING.with_borrow(HashMap::len), 0);
            database::fail_never();
            assert!(image(id, ImageSize::Xl).await.unwrap().expect("an image").is_final);
        });
    }

    /// Forget the photo that is kept and download it anew (what the enrichment does).
    async fn choose_again(id: i64) {
        let row = catalog::get_by_id(id).unwrap().expect("the perfume");
        // (It fails or not with the download; the test goes on either way)
        drop(crate::catalog::service::photos::choose_photo(row).await);
    }
}

// ---------- beyond the Jest tests: images made to order ----------

mod an_image_made_to_order {
    use super::*;

    fn untrimmed(width: u32) -> Variant {
        Variant { trim: false, ..trimmed(width) }
    }

    #[test]
    fn is_made_from_the_largest_cut_out_that_is_stored() {
        rt::run(async {
            let _db = set_up();
            let id = shown();
            let (square, tall) = (golden("red-block-400.webp"), golden("black-300x400.webp"));
            catalog::set_image(id, 240, "image/webp", &square).unwrap();
            catalog::set_image_meta(id, None, Some("bria+glass3"), Some("first"), None).unwrap();
            let width_of = |variant: Variant| async move { side(&image_variant(id, &variant).await.unwrap().expect("an image").body) };
            assert_eq!(width_of(untrimmed(96)).await, (96, 96));
            catalog::set_image(id, 720, "image/webp", &tall).unwrap();
            assert_eq!(width_of(untrimmed(128)).await, (96, 128));
            catalog::set_image(id, 1440, "image/webp", &square).unwrap();
            assert_eq!(width_of(untrimmed(160)).await, (160, 160));
            // What was made stays what it was until the cut-out is rendered again: it is kept
            // by the cut-out's render time, not by what it was made from
            assert_eq!(width_of(untrimmed(128)).await, (96, 128));
        });
    }

    #[test]
    fn is_answered_from_memory_without_reading_the_cut_out_again() {
        rt::run(async {
            let _db = set_up();
            let id = shown();
            red_block(id, Some(&ImageBounds { x: 0.25, y: 0.1, w: 0.25, h: 0.8 }));
            let read = statements("SELECT type, data FROM image_cache_v4");
            let first = image_variant(id, &trimmed(240)).await.unwrap().expect("an image");
            assert_eq!(read.get(), 1);
            let again = image_variant(id, &trimmed(240)).await.unwrap().expect("an image");
            assert_eq!(read.get(), 1);
            assert!(same_bytes(&first.body, &again.body));
            // Nor is it read by one who joins the making of another size
            let (a, b) = future::join(image_variant(id, &trimmed(96)), image_variant(id, &trimmed(96))).await;
            assert_eq!(read.get(), 2);
            assert!(same_bytes(&a.unwrap().expect("an image").body, &b.unwrap().expect("an image").body));
            assert_eq!(VARIANTS_IN_THE_MAKING.with_borrow(HashMap::len), 0);
            database::fail_never();
        });
    }

    #[test]
    fn measures_a_cut_out_whose_box_was_never_recorded_and_keeps_one_without_a_record_under_a_key_of_its_own() {
        rt::run(async {
            let db = set_up();
            let id = shown();
            // No box on record: the cut-out is measured, and trimmed to the same picture
            red_block(id, None);
            assert_eq!(side(&image_variant(id, &trimmed(240)).await.unwrap().expect("an image").body), (75, 240));
            // No record at all (and so no render time): made, kept, and ready
            db.run("DELETE FROM image_meta WHERE id = ?", [id]).unwrap();
            assert!(!image_variant_ready(id, &trimmed(240)).unwrap());
            let made = image_variant(id, &trimmed(240)).await.unwrap().expect("an image");
            assert_eq!((made.is_final, made.version, side(&made.body)), (true, None, (75, 240)));
            assert!(image_variant_ready(id, &trimmed(240)).unwrap());
            // A perfume without a cut-out has nothing ready, whatever is remembered
            assert!(!image_variant_ready(999_999, &trimmed(240)).unwrap());
        });
    }

    #[test]
    fn is_made_from_an_outdated_cut_out_too_while_its_re_render_moves_up() {
        rt::run(async {
            let db = set_up();
            serve(Some(golden("white-64.jpg")), None);
            let id = shown();
            red_block(id, None);
            db.run("UPDATE image_meta SET model = 'bria-int8' WHERE id = ?", [id]).unwrap();
            let made = image_variant(id, &untrimmed(96)).await.unwrap().expect("an image");
            assert!(made.is_final);
            assert_eq!(priority(&db, id), Some(2));
        });
    }

    #[test]
    fn is_made_from_the_plain_photo_while_there_is_no_cut_out_and_not_kept() {
        rt::run(async {
            let db = set_up();
            let requested = serve(Some(golden("lone-2400.jpg")), None);
            let id = shown();
            let (a, b) = future::join(image_variant(id, &trimmed(240)), image_variant(id, &trimmed(240))).await;
            let (a, b) = (a.unwrap().expect("an image"), b.unwrap().expect("an image"));
            assert_eq!((a.content_type.as_str(), a.is_final, a.version), ("image/webp", false, None));
            // Two at the same moment share the work; the photo's box is the bottle's (0.4 wide, 0.8 tall)
            assert!(same_bytes(&a.body, &b.body));
            let (width, height) = side(&a.body);
            assert_eq!(height, 240);
            assert!((118..=122).contains(&width), "{width}");
            // It starts what a plain image request starts, and no more
            assert_eq!(priority(&db, id), Some(2));
            assert_eq!(requested.borrow().len(), 1);
            assert!(catalog::get_plain_image(id, 1440).unwrap().is_some());
            // Not kept: the cut-out replaces it soon
            assert!(!image_variant_ready(id, &trimmed(240)).unwrap());
            let again = image_variant(id, &trimmed(240)).await.unwrap().expect("an image");
            assert!(!same_bytes(&again.body, &a.body));
            assert_eq!(again.body, a.body);
            assert_eq!(VARIANTS_IN_THE_MAKING.with_borrow(HashMap::len), 0);
        });
    }

    #[test]
    fn fails_for_everyone_who_waits_when_it_cannot_be_made_and_is_tried_again_by_the_next_to_ask() {
        rt::run(async {
            let db = set_up();
            let id = shown();
            // What is stored as the cut-out is no picture
            stub_cut_out(&db, id, "bria+glass3", "first");
            let (a, b) = future::join(image_variant(id, &untrimmed(96)), image_variant(id, &untrimmed(96))).await;
            assert!(a.is_err() && b.is_err());
            assert_eq!(VARIANTS_IN_THE_MAKING.with_borrow(HashMap::len), 0);
            assert!(!image_variant_ready(id, &untrimmed(96)).unwrap());
            catalog::set_image(id, 240, "image/webp", &golden("red-block-400.webp")).unwrap();
            assert_eq!(side(&image_variant(id, &untrimmed(96)).await.unwrap().expect("an image").body), (96, 96));
            // The store fails while the cut-out is looked for
            database::fail_when(|sql| sql.contains("FROM image_cache_v4").then(database::busy));
            assert!(image_variant(id, &untrimmed(128)).await.is_err_and(|err| err.is_database_busy()));
            assert!(image_variant_ready(id, &untrimmed(128)).is_err());
            database::fail_never();
            assert_eq!(VARIANTS_IN_THE_MAKING.with_borrow(HashMap::len), 0);
        });
    }

    #[test]
    fn is_made_in_the_format_and_on_the_background_asked_for() {
        rt::run(async {
            let _db = set_up();
            let id = shown();
            red_block(id, Some(&ImageBounds { x: 0.25, y: 0.1, w: 0.25, h: 0.8 }));
            for (format, content_type) in [(Format::Png, "image/png"), (Format::Jpg, "image/jpeg"), (Format::Avif, "image/avif")] {
                let variant = Variant { format, bg: Some("ffffff".to_owned()), pad: 10.0, ..trimmed(96) };
                let made = image_variant(id, &variant).await.unwrap().expect("an image");
                assert_eq!(made.content_type, content_type);
                assert!(image_variant_ready(id, &variant).unwrap());
            }
        });
    }

    /// The perfume is linked and the second photo chosen: the plain image made to order is
    /// from the photo that is the perfume's.
    #[test]
    fn is_made_from_the_photo_that_was_chosen() {
        rt::run(async {
            let db = set_up();
            serve(Some(golden("lone-500.jpg")), Some(golden("lone-2400.jpg")));
            let id = linked_perfume(&db, "c0ffe9", 9501);
            let made = image_variant(id, &untrimmed(1440)).await.unwrap().expect("an image");
            assert_eq!(link(id).photo, Some(true));
            // The second photo is the larger one: 1440 px of it are kept
            assert_eq!(side(&made.body), (1440, 1440));
        });
    }
}

// ---------- the same steps as the TypeScript ----------

/// Scenarios run against the TypeScript (tools/golden/service_images.cjs,
/// tests/golden/service_images/scenarios.json): the same steps are run here, and what each
/// step answers is compared: the answers, the photos asked for and in what order, what the
/// model was asked and in what order, the warnings, and what the database holds.
///
/// The TypeScript keeps what it is doing in its module, and ran every scenario in a process
/// of its own; here every scenario has a thread of its own, which is the same.
mod the_same_steps_as_the_typescript {
    use std::cell::RefCell;

    use serde::Deserialize;
    use serde_json::{Value, json};

    use super::*;
    use crate::catalog::service::prefetch_images;
    use crate::catalog::source::ListingItem;
    use crate::logger::{self, Level};
    use crate::pixels::{decode, psnr, ssim};

    #[derive(Deserialize)]
    struct Scenario {
        name: String,
        /// What the photo hosts answer: the file at each address, a refusal at every other
        photos: HashMap<String, String>,
        steps: Vec<Step>,
        /// What each step answered in the TypeScript
        output: Vec<Value>,
        /// The largest size as the TypeScript built it from a stored mask
        keep: Option<Kept>,
    }

    #[derive(Deserialize)]
    struct Kept {
        /// In xl/
        file: String,
        /// Whether the stored mask was smaller than the photo
        enlarged: bool,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "snake_case")]
    enum Step {
        /// Wait for the answers asked for so far, then for the queue to end
        Settle,
        /// What is stored now, and what was asked of the hosts and the model so far
        State,
        /// `void drainImages()`
        Drain,
        /// A perfume as the first source lists it: answers its id
        Item(Listed),
        /// A perfume found through the search: answers its id
        Searched(Found),
        Sql(String),
        /// A file of files/ as a size of a perfume's cut-out
        Store(Picture),
        /// A file of files/ as a size of a perfume's plain photo
        Plain(Picture),
        Prefetch(Vec<i64>),
        /// An image request, not waited for until the next `Settle`
        View(View),
        /// A request for an image made to order, not waited for until the next `Settle`
        Variant(Order),
        /// Whether an image made to order is answered from memory
        Ready(Order),
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Listed {
        path: Option<String>,
        media_key: Option<String>,
        image: Option<String>,
        name: String,
        brand: String,
        year: Option<i64>,
        rating: Option<f64>,
        votes: Option<i64>,
    }

    #[derive(Deserialize)]
    struct Found {
        name: String,
        brand: String,
        year: Option<i64>,
    }

    #[derive(Deserialize)]
    struct Picture {
        id: i64,
        width: u32,
        file: String,
    }

    #[derive(Deserialize)]
    struct View {
        id: i64,
        size: String,
    }

    #[derive(Deserialize)]
    struct Order {
        id: i64,
        width: u32,
        trim: bool,
        pad: f64,
        bg: Option<String>,
        format: String,
    }

    impl Order {
        fn variant(&self) -> Variant {
            let format = Format::of_extension(&self.format).expect("a format");
            Variant { width: self.width, trim: self.trim, pad: self.pad, bg: self.bg.clone(), format }
        }
    }

    fn scenarios(kind: &str) -> Vec<Scenario> {
        let path = format!("{}/tests/golden/service_images/scenarios.json", env!("CARGO_MANIFEST_DIR"));
        let all: Vec<Scenario> = serde_json::from_str(&std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("{path}: {err}"))).unwrap();
        all.into_iter().filter(|scenario| scenario.name.starts_with(kind)).collect()
    }

    fn size_of(name: &str) -> ImageSize {
        match name {
            "small" => ImageSize::Small,
            "large" => ImageSize::Large,
            "xl" => ImageSize::Xl,
            other => panic!("no such size: {other}"),
        }
    }

    /// A picture's measures as the generator writes them; `null` for what is no picture.
    fn measures(picture: &[u8]) -> Value {
        pixels::metadata(picture).map_or(Value::Null, |size| json!([size.width, size.height]))
    }

    /// What an image request answered: nothing, a failure, or which picture.
    fn answer(answered: Result<Option<ImageResult>>) -> Value {
        match answered {
            Err(_) => json!("failed"),
            Ok(None) => Value::Null,
            Ok(Some(image)) => {
                json!({ "final": image.is_final, "type": image.content_type, "size": measures(&image.body), "versioned": image.version.is_some() })
            }
        }
    }

    type Mattes = Rc<RefCell<Vec<(usize, usize, usize)>>>;

    /// What was logged so far, as the generator's stand-in for the log keeps it: a warning up
    /// to its colon (what comes after is the decoder's own wording), an error as "error".
    fn logged(warned: &RefCell<Vec<String>>) -> Vec<String> {
        // (What is captured is handed over once: it is kept here from state to state)
        warned.borrow_mut().extend(logger::captured().into_iter().filter_map(|(level, message)| match level {
            Level::Error => Some("error".to_owned()),
            Level::Warn => Some(message.split(':').next().unwrap_or_default().to_owned()),
            _ => None,
        }));
        warned.borrow().clone()
    }

    fn state(db: &Db, requested: &Rc<RefCell<Vec<String>>>, mattes: &Mattes, warned: &RefCell<Vec<String>>) -> Value {
        let warned = logged(warned);
        let links = db
            .all(
                "SELECT id, sid, path, photo, photo_by_hand, photo_tried_at IS NOT NULL, photo_none_at IS NOT NULL FROM second_link ORDER BY id",
                [],
                |row| {
                    Ok(json!({
                        "id": row.get::<_, i64>(0)?, "sid": row.get::<_, Option<i64>>(1)?, "path": row.get::<_, Option<String>>(2)?, "photo": row.get::<_, Option<i64>>(3)?,
                        "byHand": row.get::<_, i64>(4)?, "tried": row.get::<_, i64>(5)?, "none": row.get::<_, i64>(6)?,
                    }))
                },
            )
            .unwrap();
        let records = db
            .all("SELECT id, bounds, model, source, aspect, pinned FROM image_meta ORDER BY id", [], |row| {
                let bounds: Option<String> = row.get(1)?;
                Ok(json!({
                    "id": row.get::<_, i64>(0)?, "bounds": bounds.map_or(Value::Null, |bounds| serde_json::from_str(&bounds).expect("a box")),
                    "model": row.get::<_, Option<String>>(2)?, "source": row.get::<_, Option<String>>(3)?, "aspect": row.get::<_, Option<f64>>(4)?,
                    "pinned": row.get::<_, Option<String>>(5)?,
                }))
            })
            .unwrap();
        let cutouts = db
            .all("SELECT id, width, type, data FROM image_cache_v4 ORDER BY id, width", [], |row| {
                Ok(json!({ "id": row.get::<_, i64>(0)?, "width": row.get::<_, i64>(1)?, "type": row.get::<_, String>(2)?, "size": measures(&row.get::<_, Vec<u8>>(3)?) }))
            })
            .unwrap();
        let plain = db
            .all("SELECT id, width, data FROM image_plain ORDER BY id, width", [], |row| {
                Ok(json!({ "id": row.get::<_, i64>(0)?, "width": row.get::<_, i64>(1)?, "size": measures(&row.get::<_, Vec<u8>>(2)?) }))
            })
            .unwrap();
        let jobs = db
            .all("SELECT id, priority, attempts FROM image_jobs ORDER BY id", [], |row| {
                Ok(json!({ "id": row.get::<_, i64>(0)?, "priority": row.get::<_, i64>(1)?, "attempts": row.get::<_, i64>(2)? }))
            })
            .unwrap();
        let perfumes: Vec<Value> = db
            .all("SELECT id FROM catalog ORDER BY id", [], |row| row.get::<_, i64>(0))
            .unwrap()
            .into_iter()
            .map(|id| {
                let stored = [ImageSize::Small, ImageSize::Large, ImageSize::Xl].map(|size| image_stored(id, size).unwrap());
                json!({ "id": id, "status": item(id).image_status, "stored": stored })
            })
            .collect();
        json!({
            "asked": *requested.borrow(), "mattes": *mattes.borrow(), "warned": warned,
            "links": links, "records": records, "cutouts": cutouts, "plain": plain, "jobs": jobs, "perfumes": perfumes,
        })
    }

    /// PSNR and SSIM of two cut-outs as they show: on white, and by their transparency (the
    /// colour under a transparent pixel is anything, and shows on nothing). The worse counts.
    fn closeness(ours: &Image, theirs: &Image) -> (f64, f64) {
        let measure = |a: &Image, b: &Image| (psnr(&a.data, &b.data), ssim(&a.data, &b.data, a.width, a.height, a.channels));
        let alpha = |image: &Image| Image::from_raw(image.width, image.height, 1, image.alpha()).expect("a picture");
        let (shown, mask) = (measure(&ours.clone().flatten([255, 255, 255]), &theirs.clone().flatten([255, 255, 255])), measure(&alpha(ours), &alpha(theirs)));
        (shown.0.min(mask.0), shown.1.min(mask.1))
    }

    /// Every number as the 64 bits JavaScript holds it in: 1 and 1.0 are the same there.
    fn numbers_as_js(value: &Value) -> Value {
        match value {
            Value::Number(number) => json!(number.as_f64()),
            Value::Array(items) => items.iter().map(numbers_as_js).collect(),
            Value::Object(fields) => fields.iter().map(|(key, value)| (key.clone(), numbers_as_js(value))).collect(),
            other => other.clone(),
        }
    }

    /// Wait for the queue: it is at its end when no job is left to take (the model always
    /// answers here), as the generator waits for the TypeScript's.
    async fn queue_ended() {
        let started = std::time::Instant::now();
        let mut rounds = 0;
        while rounds < 3 {
            rt::immediate().await;
            rounds = if catalog::next_image_job().unwrap().is_none() { rounds + 1 } else { 0 };
            assert!(started.elapsed().as_secs() < 60, "the queue does not end");
        }
    }

    async fn replay(scenario: &Scenario) -> Vec<Value> {
        let db = set_up();
        let mattes = Mattes::default();
        let asked_of_model = mattes.clone();
        image_worker_stand_in(
            move |image, width, height| {
                asked_of_model.borrow_mut().push((image.len(), width, height));
                Some(block(width, height))
            },
            |mask, _, _, _| Some(mask.to_vec()),
        );
        let photos: HashMap<String, Vec<u8>> = scenario.photos.iter().map(|(url, file)| (url.clone(), golden(file))).collect();
        let requested = hosts(move |url| respond(photos.get(url).map(Vec::as_slice), url));

        let warned = RefCell::default();
        let mut output = vec![Value::Null; scenario.steps.len()];
        // An image request goes on by itself once it is made, as a promise does
        let mut asking: Vec<(usize, rt::Promise<Result<Option<ImageResult>>>)> = Vec::new();
        for (at, step) in scenario.steps.iter().enumerate() {
            match step {
                Step::Settle => {
                    for (at, answered) in asking.drain(..) {
                        output[at] = answer(answered.await);
                    }
                    queue_ended().await;
                }
                Step::State => output[at] = state(&db, &requested, &mattes, &warned),
                Step::Drain => drop(drain_images()),
                Step::Item(listed) => {
                    let listed = ListingItem {
                        path: listed.path.clone(),
                        media_key: listed.media_key.clone(),
                        image: listed.image.clone(),
                        name: listed.name.clone(),
                        brand: listed.brand.clone(),
                        year: listed.year,
                        rating: listed.rating,
                        votes: listed.votes,
                        ..ListingItem::default()
                    };
                    output[at] = json!(catalog::upsert_item(&listed).unwrap());
                }
                Step::Searched(found) => output[at] = json!(catalog::insert_from_search(&found.name, &found.brand, found.year, None).unwrap()),
                Step::Sql(sql) => drop(db.run(sql, []).unwrap()),
                Step::Store(picture) => catalog::set_image(picture.id, picture.width, "image/webp", &golden(&picture.file)).unwrap(),
                Step::Plain(picture) => catalog::set_plain_image(picture.id, picture.width, &golden(&picture.file)).unwrap(),
                Step::Prefetch(ids) => prefetch_images(ids).unwrap(),
                Step::View(view) => asking.push((at, rt::Promise::new(image(view.id, size_of(&view.size))))),
                Step::Variant(order) => {
                    let (id, variant) = (order.id, order.variant());
                    asking.push((at, rt::Promise::new(async move { image_variant(id, &variant).await })));
                }
                Step::Ready(order) => output[at] = json!(image_variant_ready(order.id, &order.variant()).unwrap()),
            }
        }
        for (at, answered) in asking {
            output[at] = answer(answered.await);
        }
        queue_ended().await;

        if let Some(Kept { file, enlarged }) = &scenario.keep {
            // Not the same encoder: held to how close its pixels are
            let ours = decode(&catalog::get_image(1, 1440).unwrap().expect("the largest size").data).unwrap();
            let theirs = decode(&std::fs::read(format!("{}/tests/golden/service_images/xl/{file}", env!("CARGO_MANIFEST_DIR"))).unwrap()).unwrap();
            assert_eq!((ours.width, ours.height, ours.channels), (theirs.width, theirs.height, theirs.channels), "{file}");
            let (psnr, ssim) = closeness(&ours, &theirs);
            // A mask that is not resized gives the very pixels (measured: no difference). One
            // that is enlarged sits half a pixel of the result further right and down in
            // libvips's picture than in ours (src/pixels/resize.rs: every resize here keeps the
            // centres of the two pictures on each other): across this mask's hard edge ours
            // reads 0 52 203 255 on both sides, libvips's 0 0 128 255 on the left and
            // 255 255 128 0 on the right. Measured 30.8 dB, SSIM 0.974 in this small picture;
            // another mask, or one that is off by more, is far below that
            let (least_psnr, least_ssim) = if *enlarged { (30.0, 0.97) } else { (50.0, 0.999) };
            assert!(psnr >= least_psnr && ssim >= least_ssim, "{file}: {psnr:.2} dB, SSIM {ssim:.5}");
        }
        output
    }

    /// Where two answers differ, by the field of a state that does.
    ///
    /// One field is not compared everywhere: the addresses asked for, in a state that is
    /// looked at before anything was waited for. The TypeScript calls `fetch` inside the call
    /// that needs the photo; here the download has its place in the line by then (what is
    /// stored says the same in both), and its request is handed to the network when the
    /// task next waits. The next state that follows a wait holds every address in the order
    /// asked, and that is compared.
    fn differences(scenario: &Scenario, ours: &[Value]) -> Vec<String> {
        assert_eq!(ours.len(), scenario.output.len(), "{}", scenario.name);
        let mut differences = Vec::new();
        let mut waited = false;
        for (at, (ours, theirs)) in ours.iter().zip(&scenario.output).enumerate() {
            match scenario.steps[at] {
                Step::Settle => waited = true,
                // What may ask for a photo
                Step::View(_) | Step::Variant(_) | Step::Prefetch(_) | Step::Drain => waited = false,
                _ => {}
            }
            let (ours, theirs) = (numbers_as_js(ours), numbers_as_js(theirs));
            match (&ours, &theirs) {
                (Value::Object(ours), Value::Object(theirs)) if theirs.contains_key("asked") => {
                    for (field, theirs) in theirs {
                        if field == "asked" && !waited {
                            continue;
                        }
                        if ours.get(field) != Some(theirs) {
                            differences.push(format!(
                                "{}, step {at}, {field}:\n   here  {}\n   there {theirs}",
                                scenario.name,
                                ours.get(field).unwrap_or(&Value::Null)
                            ));
                        }
                    }
                }
                _ if ours != theirs => differences.push(format!("{}, step {at}:\n   here  {ours}\n   there {theirs}", scenario.name)),
                _ => {}
            }
        }
        differences
    }

    /// Run every scenario of a kind, two at a time, each on a thread of its own. (No more at
    /// a time: other tests in this run wait for a real worker within real time limits, and
    /// the machine is shared.)
    fn replay_all(kind: &str, at_least: usize) {
        let scenarios = scenarios(kind);
        assert!(scenarios.len() >= at_least, "{} scenarios of {kind}", scenarios.len());
        let at_once = 2;
        let mut differing = Vec::new();
        for some in scenarios.chunks(at_once) {
            std::thread::scope(|scope| {
                let running: Vec<_> = some.iter().map(|scenario| (scenario, scope.spawn(move || differences(scenario, &rt::run(replay(scenario)))))).collect();
                for (scenario, run) in running {
                    match run.join() {
                        Ok(differences) => differing.extend(differences),
                        Err(_) => differing.push(format!("{}: did not run to its end", scenario.name)),
                    }
                }
            });
        }
        assert!(differing.is_empty(), "{} differences:\n{}", differing.len(), differing.join("\n"));
    }

    /// One perfume, asked for once and again after its cut-out had its turn: every state of
    /// its page at the second source, with every way each host's photo comes or does not.
    #[test]
    fn a_perfumes_photo_is_chosen_asked_for_and_cut_out_as_there() {
        replay_all("photo:", 76);
    }

    /// The order of the queue (the first that is asked for at once, then by urgency, then
    /// the most popular ten at a time), and what a photo that does not come does to it.
    #[test]
    fn the_queue_takes_its_jobs_in_the_same_order_and_rests_as_there() {
        replay_all("queue:", 4);
    }

    /// Cut-outs and plain photos that are stored: which is answered, which is made again,
    /// and the largest size built from a stored mask.
    #[test]
    fn what_is_stored_is_answered_and_made_again_as_there() {
        replay_all("stored:", 8);
    }

    /// Images made to order: which picture each is made from and by which box, its measures
    /// in every format, and what is answered from memory afterwards.
    #[test]
    fn an_image_is_made_to_order_from_the_same_picture_and_kept_as_there() {
        replay_all("made to order:", 5);
    }
}
