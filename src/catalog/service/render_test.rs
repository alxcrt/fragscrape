//! The queue of cut-outs and the making of one (render.rs). The Jest tests reach the queue
//! only in passing (`photos_test.rs`, "photos that do not download"; `images_test.rs`, the
//! cut-outs put in by hand), with no model: these tests are what pins its order, its rests
//! and timers, what a failure does to it, and what a cut-out is made of.
//!
//! A test that needs the model has a stand-in that answers a mask ([`model`]).

use std::cell::RefCell;
use std::rc::Rc;

use rusqlite::params;

use super::*;
use crate::catalog::service::photos::tests::{Requested, asked, block, first_url, golden, hosts, item, perfume, respond, set_up, stub_cut_out};
use crate::catalog::service::{ImageSize, ImageStatus, image};
use crate::database::{self, Db};
use crate::errors::Error;
use crate::logger::Level;

// ---------- what the tests are made of ----------

/// What the model and the glass repair were asked: (bytes of the photo's file, width,
/// height), and (bytes of the mask, bytes of the pixels).
#[derive(Default)]
struct Asked {
    mattes: RefCell<Vec<(usize, usize, usize)>>,
    seals: RefCell<Vec<(usize, usize)>>,
}

/// A model that works: every photo's product is a block in its middle ([`block`]), and the
/// glass repair leaves the mask as it is.
fn model() -> Rc<Asked> {
    let asked = Rc::new(Asked::default());
    let (mattes, seals) = (asked.clone(), asked.clone());
    image_worker_stand_in(
        move |image, width, height| {
            mattes.mattes.borrow_mut().push((image.len(), width, height));
            Some(block(width, height))
        },
        move |mask, _, _, rgba| {
            seals.seals.borrow_mut().push((mask.len(), rgba.len()));
            Some(mask.to_vec())
        },
    );
    asked
}

fn image_of(n: usize) -> String {
    format!("perfumes/aa/aaaa{n:02}_q{n}-queue_1200.jpg")
}

/// The perfume "Q<n>" of the house Queue, with this many votes.
fn numbered(db: &Db, n: usize, votes: i64) -> i64 {
    let id = perfume(&format!("Queue/q{n}"), &format!("aaaa{n:02}"), &image_of(n), &format!("Q{n}"), "Queue");
    db.run("UPDATE catalog SET votes = ? WHERE id = ?", params![votes, id]).unwrap();
    id
}

/// Which of the numbered perfumes' photos were asked for, in the order they were.
fn order(requested: &Requested) -> Vec<usize> {
    let number = |url: &String| url.split_once("_q")?.1.split('-').next()?.parse().ok();
    requested.borrow().iter().filter_map(number).collect()
}

/// Every photo host answers the Jest tests' white square.
fn white_photos() -> Requested {
    let white = golden("white-64.jpg");
    hosts(move |url| respond(Some(&white), url))
}

fn attempts(db: &Db, id: i64) -> Option<i64> {
    db.get("SELECT attempts FROM image_jobs WHERE id = ?", [id], |row| row.get(0)).unwrap()
}

fn made(id: i64) -> bool {
    catalog::has_final_image(id, 240).unwrap()
}

/// Wait for the run of the queue that someone else started (`enqueue_image`, the timer).
async fn idle() {
    rt::settle().await;
    while DRAINING.get() {
        rt::immediate().await;
    }
    rt::settle().await;
}

// ---------- the order of the queue ----------

mod the_queue {
    use super::*;

    #[test]
    fn takes_what_is_viewed_first_then_what_is_about_to_be_shown_then_re_renders_then_the_most_popular_without_a_cut_out() {
        rt::run(async {
            let db = set_up();
            let asked_of_model = model();
            let requested = white_photos();
            let ids: Vec<i64> = (0..=6).map(|n| numbered(&db, n, 100 * n as i64)).collect();
            // The queue is started by the first image that is asked for, and begins with that
            // one there and then, whatever is asked for right after (the TypeScript's
            // `drainImages` up to its first `await`)
            enqueue_image(ids[0], Priority::Upgrade).unwrap();
            assert!(DRAINING.get());
            enqueue_image(ids[1], Priority::Upgrade).unwrap();
            prefetch_images(&[ids[2], ids[3]]).unwrap();
            enqueue_image(ids[4], Priority::Viewed).unwrap();
            assert_eq!(catalog::image_queue_length().unwrap(), 5);
            idle().await;
            // Of the two about to be shown, the one with the later id (see `the_idle_pass`); the
            // rest of the catalog comes by itself once nothing asked for is left
            assert_eq!(order(&requested), [0, 4, 3, 2, 1, 6, 5]);
            assert!(ids.iter().all(|id| made(*id)));
            assert_eq!(db.get("SELECT COUNT(*) FROM image_jobs", [], |row| row.get::<_, i64>(0)).unwrap(), Some(0));
            assert_eq!(asked_of_model.mattes.borrow().len(), 7);
            assert!(!DRAINING.get());
        });
    }

    #[test]
    fn moves_an_image_up_when_it_is_asked_for_with_more_urgency_and_never_down() {
        rt::run(async {
            let db = set_up();
            model();
            let requested = white_photos();
            let ids: Vec<i64> = (1..=4).map(|n| numbered(&db, n, 10)).collect();
            // (The first is begun at once; the others wait: the later id first)
            prefetch_images(&ids).unwrap();
            // The second is viewed, and afterwards found worth a re-render: it stays where viewing put it
            enqueue_image(ids[1], Priority::Viewed).unwrap();
            enqueue_image(ids[1], Priority::Upgrade).unwrap();
            assert_eq!(db.get("SELECT priority FROM image_jobs WHERE id = ?", [ids[1]], |row| row.get::<_, i64>(0)).unwrap(), Some(2));
            idle().await;
            assert_eq!(order(&requested), [1, 2, 4, 3]);
        });
    }

    #[test]
    fn is_worked_through_by_one_run_at_a_time() {
        rt::run(async {
            let db = set_up();
            model();
            let requested = white_photos();
            let id = numbered(&db, 1, 10);
            let first = drain_images();
            // Marked as under way when it is asked for; whoever asks meanwhile is answered at once
            assert!(DRAINING.get() && !first.is_settled());
            let second = drain_images();
            assert_eq!(second.peek(), Some(Ok(())));
            assert!(!second.same(&first));
            first.await.unwrap();
            assert!(made(id) && !DRAINING.get());
            assert_eq!(requested.borrow().len(), 1);
        });
    }

    #[test]
    fn leaves_a_cut_out_that_is_stored_and_current_alone_and_makes_an_outdated_one_again() {
        rt::run(async {
            let db = set_up();
            let asked_of_model = model();
            let requested = white_photos();
            let (current, old) = (numbered(&db, 1, 10), numbered(&db, 2, 10));
            stub_cut_out(&db, current, "bria+glass3", "first");
            // Made by the build that was retired
            stub_cut_out(&db, old, "bria-int8", "first");
            prefetch_images(&[current, old]).unwrap();
            assert!(!catalog::image_job_queued(current).unwrap() && catalog::image_job_queued(old).unwrap());
            // A job left in the queue for a current cut-out is dropped without a download
            catalog::enqueue_image_job(current, 2).unwrap();
            idle().await;
            assert_eq!(order(&requested), [2]);
            assert_eq!(asked_of_model.mattes.borrow().len(), 1);
            assert_eq!(catalog::get_image(current, 240).unwrap().expect("the cut-out").data, [0]);
            assert_ne!(catalog::get_image(old, 240).unwrap().expect("the cut-out").data, [0]);
            assert_eq!(catalog::get_image_meta(old).unwrap().expect("its record").model.as_deref(), Some("bria+glass3"));
            assert!(!catalog::image_job_queued(current).unwrap() && !catalog::image_job_queued(old).unwrap());
        });
    }
}

mod the_idle_pass {
    use super::*;

    /// "The most popular first" holds from ten to ten: the queue's order is priority, then
    /// the second a job was last asked for, then the catalog id, the latest first. The ten
    /// are queued in the same second, so within them the latest catalog entries come first.
    /// That is the stored queue's order in the TypeScript too (`catalog.nextImageJob`).
    #[test]
    fn queues_the_ten_most_popular_perfumes_without_a_cut_out_then_the_next_ten() {
        rt::run(async {
            let db = set_up();
            model();
            let requested = white_photos();
            // Twelve perfumes, the first the most popular; one of them has its cut-out
            let ids: Vec<i64> = (1..=12).map(|n| numbered(&db, n, 1000 - n as i64)).collect();
            stub_cut_out(&db, ids[4], "bria+glass3", "first");
            // ...and one the first source has no photo of is never queued by itself
            let photoless = catalog::insert_from_search("No Photo", "Queue", Some(2020), None).unwrap();
            db.run("UPDATE catalog SET votes = 5000 WHERE id = ?", [photoless]).unwrap();
            drain_images().await.unwrap();
            assert_eq!(order(&requested), [11, 10, 9, 8, 7, 6, 4, 3, 2, 1, 12]);
            assert!(ids.iter().all(|id| made(*id)));
            assert!(!catalog::image_job_queued(photoless).unwrap());
        });
    }

    #[test]
    fn rests_ten_minutes_after_a_perfume_without_a_photo_while_what_is_asked_for_is_still_made() {
        rt::run_paused(async {
            let db = set_up();
            model();
            let white = golden("white-64.jpg");
            let requested = hosts(move |url| respond((!url.contains("gone")).then_some(white.as_slice()), url));
            let gone = perfume("Queue/gone", "bbbb01", "perfumes/bb/bbbb01_gone-queue_1200.jpg", "Gone", "Queue");
            let started = clock::now_ms();
            drain_images().await.unwrap();
            // The job gave up at once and stays in the queue, so nothing queues it again
            assert_eq!(attempts(&db, gone), Some(3));
            assert_eq!(IDLE_AFTER.get(), started + 600_000);
            assert_eq!(REST_UNTIL.get(), 0);
            // A perfume that comes now is not queued by itself...
            let later = numbered(&db, 1, 10);
            drain_images().await.unwrap();
            assert!(!catalog::image_job_queued(later).unwrap());
            // ...while one that is asked for is made
            let wanted = numbered(&db, 2, 10);
            prefetch_images(&[wanted]).unwrap();
            idle().await;
            assert!(made(wanted) && !made(later));
            rt::advance(599_999).await;
            drain_images().await.unwrap();
            assert!(!made(later));
            rt::advance(1).await;
            drain_images().await.unwrap();
            assert!(made(later));
            // The photo that is gone was asked for once; ten minutes later it may be asked for again
            assert_eq!(asked(&requested, "gone"), 1);
            assert_eq!(attempts(&db, gone), Some(3));
        });
    }

    /// An id the catalog does not have is queued like any other (`prefetchImages` does not
    /// look the perfume up in the TypeScript either), finds no photo, and the idle pass rests
    /// for it as for a photo that is gone.
    #[test]
    fn rests_also_after_an_image_is_asked_for_that_the_catalog_does_not_have() {
        rt::run_paused(async {
            let db = set_up();
            model();
            let requested = white_photos();
            let waiting = numbered(&db, 1, 10);
            let started = clock::now_ms();
            prefetch_images(&[999_999]).unwrap();
            idle().await;
            assert_eq!(attempts(&db, 999_999), Some(3));
            assert_eq!(IDLE_AFTER.get(), started + 600_000);
            // No host was asked, and the perfume that waits is not made by itself
            assert!(requested.borrow().is_empty());
            assert!(!made(waiting) && !catalog::image_job_queued(waiting).unwrap());
            rt::advance(600_000).await;
            drain_images().await.unwrap();
            assert!(made(waiting));
        });
    }
}

// ---------- the model gives no mask ----------

mod a_model_that_gives_no_mask {
    use super::*;

    #[test]
    fn costs_the_image_one_try_and_rests_the_whole_queue_for_a_minute_at_a_time() {
        rt::run_paused(async {
            let db = set_up();
            let requested = white_photos();
            let (a, b) = (numbered(&db, 1, 10), numbered(&db, 2, 10));
            catalog::enqueue_image_job(a, 2).unwrap();
            catalog::enqueue_image_job(b, 2).unwrap();
            let started = clock::now_ms();
            drain_images().await.unwrap();
            // One try of one image; the other is not even downloaded
            assert_eq!((attempts(&db, b), attempts(&db, a)), (Some(1), Some(0)));
            assert_eq!(order(&requested), [2]);
            assert_eq!((REST_UNTIL.get(), IDLE_AFTER.get()), (started + 60_000, started + 600_000));
            assert!(!DRAINING.get());
            // While it rests, a run that is asked for does nothing
            let resting = drain_images();
            assert_eq!(resting.peek(), Some(Ok(())));
            assert!(!DRAINING.get());
            rt::advance(60_049).await;
            assert_eq!(attempts(&db, b), Some(1));
            // It starts again by itself, 50 ms after the rest: the same image's second try, and the next rest
            rt::advance(1).await;
            idle().await;
            assert_eq!((attempts(&db, b), attempts(&db, a)), (Some(2), Some(0)));
            assert_eq!(REST_UNTIL.get(), started + 120_050);
            rt::advance(60_050).await;
            idle().await;
            // The third try was its last; the other image's tries begin a minute later
            assert_eq!((attempts(&db, b), attempts(&db, a)), (Some(3), Some(0)));
            rt::advance(60_050).await;
            idle().await;
            assert_eq!((attempts(&db, b), attempts(&db, a)), (Some(3), Some(1)));
            rt::advance(2 * 60_050).await;
            idle().await;
            assert_eq!(attempts(&db, a), Some(3));
            // Nothing is left to try: the run after the last rest ends, and sets no timer
            rt::advance(60_050).await;
            idle().await;
            let rested_until = REST_UNTIL.get();
            rt::advance(10 * 60_050).await;
            idle().await;
            assert_eq!(REST_UNTIL.get(), rested_until);
            assert_eq!((attempts(&db, b), attempts(&db, a)), (Some(3), Some(3)));
            // (Each photo is kept two minutes after it came: the third try of each downloads it again)
            assert_eq!(order(&requested), [2, 2, 1, 1]);
            assert!(logger::captured_at(Level::Warn).is_empty());
        });
    }

    #[test]
    fn is_also_a_worker_that_dies_during_the_glass_repair() {
        rt::run_paused(async {
            let db = set_up();
            image_worker_stand_in(|_, width, height| Some(block(width, height)), |_, _, _, _| None);
            white_photos();
            let id = numbered(&db, 1, 10);
            let started = clock::now_ms();
            drain_images().await.unwrap();
            assert_eq!(attempts(&db, id), Some(1));
            assert_eq!(REST_UNTIL.get(), started + 60_000);
            assert!(!made(id));
        });
    }

    #[test]
    fn makes_the_cut_out_by_itself_once_the_model_is_back() {
        rt::run_paused(async {
            let db = set_up();
            let requested = white_photos();
            let id = numbered(&db, 1, 10);
            // Viewed: the plain photo is answered, and the cut-out queued
            assert!(!image(id, ImageSize::Small).await.unwrap().expect("an image").is_final);
            idle().await;
            assert_eq!(attempts(&db, id), Some(1));
            model();
            rt::advance(60_050).await;
            idle().await;
            assert!(made(id));
            assert_eq!(attempts(&db, id), None);
            assert!(image(id, ImageSize::Small).await.unwrap().expect("an image").is_final);
            // One download for the plain photo and both tries
            assert_eq!(requested.borrow().len(), 1);
        });
    }
}

// ---------- failures ----------

mod a_failure {
    use super::*;

    #[test]
    fn of_one_image_is_logged_and_counted_against_it_and_the_queue_goes_on() {
        rt::run(async {
            let db = set_up();
            // The second perfume is photographed, but its model returns an incomplete mask.
            let white = golden("white-64.jpg");
            let second = golden("lone-500.jpg");
            let second_len = second.len();
            image_worker_stand_in(
                move |photo, width, height| Some(if photo.len() == second_len { vec![0] } else { block(width, height) }),
                |mask, _, _, _| Some(mask.to_vec()),
            );
            let requested = hosts(move |url| respond(Some(if url.contains("_q2-") { &second } else { &white }), url));
            let (good, bad) = (numbered(&db, 1, 10), numbered(&db, 2, 10));
            drain_images().await.unwrap();
            // Three tries in a row, each failing at once, from one download; then the next image
            assert_eq!(attempts(&db, bad), Some(3));
            assert_eq!(order(&requested), [2, 1]);
            assert!(made(good) && !made(bad));
            let warnings = logger::captured_at(Level::Warn);
            assert_eq!(warnings.len(), 3, "{warnings:?}");
            assert!(warnings.iter().all(|line| line.starts_with(&format!("Image {bad} failed: "))), "{warnings:?}");
            assert!(!DRAINING.get());
        });
    }

    #[test]
    fn of_the_store_ends_the_run_gives_the_flag_back_and_is_logged_by_whoever_started_the_run() {
        rt::run(async {
            let db = set_up();
            model();
            let white = golden("white-64.jpg");
            hosts(move |url| respond(Some(if url.contains("_q2-") { b"no picture".as_slice() } else { white.as_slice() }), url));
            let id = numbered(&db, 1, 10);
            // The queue cannot be read
            database::fail_when(|sql| sql.contains("FROM image_jobs").then(database::busy));
            assert!(drain_images().await.is_err_and(|err| err.is_database_busy()));
            assert!(!DRAINING.get());
            // ...at once, when it fails before its first wait: the flag is given back there and then
            let failing = drain_images();
            assert!(failing.peek().is_some_and(|ended| ended.is_err()) && !DRAINING.get());
            // Started by an image request, nobody waits for it: it is logged by each who started it
            enqueue_image(id, Priority::Viewed).unwrap();
            enqueue_image(id, Priority::Viewed).unwrap();
            idle().await;
            assert_eq!(logger::captured_at(Level::Error), ["The image queue stopped: database is locked"; 2]);
            assert!(!DRAINING.get());

            // A failed try that cannot be counted ends the run too
            let bad = numbered(&db, 2, 10);
            catalog::enqueue_image_job(bad, 2).unwrap();
            database::fail_when(|sql| sql.contains("UPDATE image_jobs SET attempts").then(|| Error::new("disk I/O error")));
            let run = drain_images().await;
            assert!(run.is_err_and(|err| err.message() == "disk I/O error"));
            assert_eq!(logger::captured_at(Level::Warn).len(), 1);
            assert!(!DRAINING.get());

            // The store answers again, and so does the queue
            database::fail_never();
            drain_images().await.unwrap();
            assert!(made(id));
        });
    }

    #[test]
    fn rolls_back_all_sizes_if_the_record_cannot_be_stored() {
        rt::run(async {
            let db = set_up();
            model();
            white_photos();
            let id = numbered(&db, 1, 10);
            database::fail_when(|sql| sql.contains("INTO image_meta").then(database::busy));
            drain_images().await.unwrap();
            database::fail_never();
            assert!(catalog::get_image_meta(id).unwrap().is_none());
            for width in [IMAGE_SIZES.small, IMAGE_SIZES.large, IMAGE_SIZES.xl] {
                assert!(!catalog::has_final_image(id, width).unwrap());
            }
            assert_eq!(attempts(&db, id), Some(3));
        });
    }

    #[test]
    fn retries_every_size_after_a_single_store_failure() {
        rt::run(async {
            let db = set_up();
            model();
            white_photos();
            let id = numbered(&db, 1, 10);
            let stored = Rc::new(Cell::new(0));
            database::fail_when(move |sql| (sql.contains("INTO image_cache_v4") && stored.replace(stored.get() + 1) == 1).then(database::busy));
            drain_images().await.unwrap();
            database::fail_never();
            for width in [IMAGE_SIZES.small, IMAGE_SIZES.large, IMAGE_SIZES.xl] {
                assert!(catalog::has_final_image(id, width).unwrap());
            }
            assert!(catalog::get_image_meta(id).unwrap().is_some());
            assert_eq!(attempts(&db, id), None);
        });
    }
}

// ---------- the cut-out itself ----------

mod a_cut_out {
    use super::*;
    use crate::catalog::image_worker_client::{self, Ask};
    use crate::catalog::service::photos::tests::{link, linked_perfume};
    use crate::pixels;

    #[test]
    fn is_the_photo_cut_by_the_models_mask_stored_in_every_size_with_its_record() {
        rt::run(async {
            let db = set_up();
            let asked_of_model = model();
            let photo = golden("lone-2400.jpg");
            let bytes = photo.len();
            let requested = hosts(move |url| respond(Some(&photo), url));
            let id = numbered(&db, 1, 10);
            drain_images().await.unwrap();
            assert_eq!(*requested.borrow(), [first_url(&image_of(1))]);
            // The model is given the file as it came, and told the size of the picture it is to mask:
            // no larger than the largest stored size. The repair gets the mask and the pixels
            assert_eq!(*asked_of_model.mattes.borrow(), [(bytes, 1440, 1440)]);
            assert_eq!(*asked_of_model.seals.borrow(), [(1440 * 1440, 1440 * 1440 * 4)]);
            for (size, side) in [(ImageSize::Small, 240), (ImageSize::Large, 720), (ImageSize::Xl, 1440)] {
                let stored = catalog::get_image(id, size.width()).unwrap().expect("the size");
                assert_eq!(stored.content_type, "image/webp");
                let picture = pixels::decode_rgba(&stored.data).unwrap();
                assert_eq!((picture.width, picture.height), (side, side));
                // Nothing outside the block, all of the photo inside it
                let alpha = |x: usize, y: usize| picture.data[(y * side + x) * 4 + 3];
                assert_eq!((alpha(side / 8, side / 2), alpha(side / 2, side / 16), alpha(side / 2, side / 2)), (0, 0, 255), "{size:?}");
            }
            let meta = catalog::get_image_meta(id).unwrap().expect("its record");
            assert_eq!(meta.bounds, Some(catalog::ImageBounds { x: 0.25, y: 0.125, w: 0.5, h: 0.75 }));
            assert_eq!((meta.model.as_deref(), meta.source.as_deref(), meta.aspect, meta.pinned), (Some("bria+glass3"), Some("first"), Some(0.667), None));
            assert_eq!(attempts(&db, id), None);
            // Answered as the final image from now on, with its render time
            let answer = image(id, ImageSize::Xl).await.unwrap().expect("an image");
            assert!(answer.is_final);
            assert_eq!(answer.version, render_epoch_of(&meta.rendered_at));
            assert!(answer.version.is_some_and(|version| (clock::now_seconds() - version).abs() < 60));
            let listed = item(id);
            assert_eq!((listed.image_status, listed.image_aspect), (ImageStatus::Ready, Some(0.667)));
        });
    }

    fn render_epoch_of(rendered_at: &str) -> Option<i64> {
        crate::catalog::service::image_state::render_epoch(Some(rendered_at))
    }

    #[test]
    fn is_no_larger_than_its_photo_and_says_which_sources_photo_it_shows() {
        rt::run(async {
            let db = set_up();
            model();
            let (first, second) = (golden("lone-500.jpg"), golden("lone-800.jpg"));
            crate::catalog::service::photos::tests::serve(Some(first), Some(second));
            let id = linked_perfume(&db, "c0ffd1", 9401);
            db.run("UPDATE second_link SET photo = 1 WHERE id = ?", [id]).unwrap();
            drain_images().await.unwrap();
            assert_eq!(link(id).photo, Some(true));
            let meta = catalog::get_image_meta(id).unwrap().expect("its record");
            assert_eq!(meta.source.as_deref(), Some("second"));
            // 800 px: the two larger sizes are the photo's own size, the same picture
            let side = |width| pixels::metadata(&catalog::get_image(id, width).unwrap().expect("the size").data).unwrap().width;
            assert_eq!((side(240), side(720), side(1440)), (240, 720, 800));
        });
    }

    #[test]
    fn is_made_from_the_very_bytes_that_were_downloaded() {
        rt::run(async {
            let db = set_up();
            white_photos();
            let id = numbered(&db, 1, 10);
            let seen: Rc<RefCell<Vec<Bytes>>> = Rc::default();
            let noted = seen.clone();
            image_worker_client::stand_in(move |ask| {
                if let Ask::Matte { image, .. } = ask {
                    noted.borrow_mut().push(image);
                }
                std::future::ready(None)
            });
            drain_images().await.unwrap();
            let photo = original(id).await.unwrap().expect("the photo").body;
            let seen = seen.borrow();
            assert_eq!(seen.len(), 1);
            assert_eq!((seen[0].as_ptr(), seen[0].len()), (photo.as_ptr(), photo.len()));
        });
    }

    #[test]
    fn is_stored_whole_when_a_lighter_model_is_set_and_the_photo_is_no_studio_shot() {
        rt::run(async {
            let db = set_up();
            let mut settings = crate::config::Config::defaults();
            settings.background_model.name = "isnet".to_owned();
            crate::config::set(settings);
            let asked_of_model = model();
            // A photo with nothing white around it, then a white studio shot
            let (navy, lone) = (golden("navy-240.jpg"), golden("lone-500.jpg"));
            hosts(move |url| respond(Some(if url.contains("_q1-") { &navy } else { &lone }), url));
            let (scene, studio) = (numbered(&db, 1, 10), numbered(&db, 2, 20));
            drain_images().await.unwrap();
            // The scene is not shown to the model: it is stored as it is, every pixel solid
            assert_eq!(*asked_of_model.mattes.borrow(), [(golden("lone-500.jpg").len(), 500, 500)]);
            assert!(asked_of_model.seals.borrow().is_empty());
            let whole = pixels::decode(&catalog::get_image(scene, 240).unwrap().expect("the size").data).unwrap();
            assert!(whole.is_opaque());
            let meta = catalog::get_image_meta(scene).unwrap().expect("its record");
            assert_eq!((meta.model.as_deref(), meta.bounds), (Some("isnet"), Some(catalog::ImageBounds { x: 0.0, y: 0.0, w: 1.0, h: 1.0 })));
            // The studio shot is cut by the model's mask, made a clean one here
            let cut = pixels::decode_rgba(&catalog::get_image(studio, 240).unwrap().expect("the size").data).unwrap();
            assert_eq!(cut.data[3], 0);
            assert_eq!(catalog::get_image_meta(studio).unwrap().expect("its record").model.as_deref(), Some("isnet"));
        });
    }
}
