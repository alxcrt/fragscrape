//! The Jest tests of tests/catalog/service.test.ts, "cut-outs made before the glass repair
//! restored missing pieces", and what no Jest test pins of the upkeep: the check's gaps,
//! waits and giving up on a paused clock, its flag, its log line, and the one-time repairs
//! of the start.
//!
//! The photo and the two stored cut-outs are the ones the Jest tests draw
//! (tests/golden/service_images/files/glass*.{jpg,webp}); the glass repair runs as it does
//! in the worker (`photos_test.rs`, `set_up`).

use super::*;
use crate::catalog::service::photos::tests::{Gate, Requested, asked, first_url, golden, hosts, link, perfume, respond, set_up};
use crate::catalog::service::{ImageSize, image_stored, image_worker_stand_in};
use crate::database;
use crate::logger::Level;

// ---------- what the tests are made of ----------

fn model_of(id: i64) -> String {
    catalog::get_image_meta(id).unwrap().expect("its record").model.expect("a model")
}

/// A studio photo of a bottle with a gold label over a heavy base of slightly grey glass, as a JPEG.
fn photo() -> Vec<u8> {
    golden("glass.jpg")
}

/// The cut-out of that photo as it is stored, made by the earlier recipe; `bite` leaves a
/// piece of the base out, as the model did.
fn store(name: &str, bite: bool) -> i64 {
    store_from(name, bite, "first")
}

fn store_from(name: &str, bite: bool, source: &str) -> i64 {
    let id = perfume(&format!("Glass/{name}"), name, &format!("perfumes/gl/{name}_x.jpg"), name, "Glass");
    let webp = golden(if bite { "glass-bitten.webp" } else { "glass-whole.webp" });
    for width in [240, 720, 1440] {
        catalog::set_image(id, width, "image/webp", &webp).unwrap();
    }
    catalog::set_image_meta(id, None, Some("bria+glass2"), Some(source), None).unwrap();
    id
}

/// Every photo host answers `body`, or refuses.
fn serve(body: Option<Vec<u8>>) -> Requested {
    hosts(move |url| respond(body.as_deref(), url))
}

fn queued(id: i64) -> bool {
    catalog::image_job_queued(id).unwrap()
}

/// What the check said when it ended.
fn summary() -> Vec<String> {
    logger::captured_at(Level::Info).into_iter().filter(|line| line.starts_with("Glass repair: ")).collect()
}

// ---------- the Jest tests ----------

mod cut_outs_made_before_the_glass_repair_restored_missing_pieces {
    use super::*;

    #[test]
    fn stay_current_until_they_are_checked_against_their_photo() {
        rt::run(async {
            let _db = set_up();
            let id = store("unchecked", true);
            assert!(image_stored(id, ImageSize::Large).unwrap());
            assert!(!queued(id));
        });
    }

    #[test]
    fn are_marked_current_when_the_repair_changes_nothing_and_rendered_again_when_it_restores_glass() {
        rt::run(async {
            let _db = set_up();
            serve(Some(photo()));
            let whole = store("whole", false);
            let bitten = store("bitten", true);
            recheck_glass(0, RECHECK_PAUSE_MS).await.unwrap();
            assert_eq!(model_of(whole), "bria+glass3");
            assert!(!queued(whole));
            assert!(image_stored(whole, ImageSize::Large).unwrap());
            // The old cut-out is still served, and its new one is queued
            assert_eq!(model_of(bitten), "stale");
            assert!(queued(bitten));
            assert!(catalog::has_final_image(bitten, 720).unwrap());
            assert!(!image_stored(bitten, ImageSize::Large).unwrap());
            // (Not in the Jest test: what the check says of its pass)
            assert_eq!(summary(), ["Glass repair: of 2 stored cut-outs, 1 are unchanged, 1 are queued for a re-render, 0 could not be checked"]);
        });
    }

    #[test]
    fn are_compared_with_their_own_photo_only_one_download_and_no_photo_is_chosen_on_the_way() {
        rt::run(async {
            let db = set_up();
            let requested = serve(Some(photo()));
            // Linked to the second source, the choice between the two photos still open
            let first = store("ownfirst", false);
            db.run("INSERT INTO second_link (id, sid, path, photo) VALUES (?, 501, ?, NULL)", params![first, "/perfume/Glass/Own-501.html"]).unwrap();
            // Made from the second source's photo
            let second = store_from("ownsecond", false, "second");
            db.run("INSERT INTO second_link (id, sid, path, photo) VALUES (?, 502, ?, 1)", params![second, "/perfume/Glass/Own-502.html"]).unwrap();
            recheck_glass(0, RECHECK_PAUSE_MS).await.unwrap();
            assert_eq!(requested.borrow().len(), 2);
            assert_eq!(asked(&requested, "ownfirst_x.jpg"), 1);
            assert_eq!(asked(&requested, "/o.502.jpg"), 1);
            assert_eq!(link(first).photo, None);
            assert_eq!([model_of(first), model_of(second)], ["bria+glass3", "bria+glass3"]);
        });
    }

    #[test]
    fn are_queued_without_a_look_when_the_other_sources_photo_was_chosen_since() {
        rt::run(async {
            let db = set_up();
            let requested = serve(Some(photo()));
            let id = store("chosen", false);
            db.run("INSERT INTO second_link (id, sid, path, photo) VALUES (?, 503, ?, 1)", params![id, "/perfume/Glass/Chosen-503.html"]).unwrap();
            recheck_glass(0, RECHECK_PAUSE_MS).await.unwrap();
            // (the queue may already be fetching the chosen photo for the new cut-out)
            assert_eq!(asked(&requested, "chosen_x.jpg"), 0);
            assert_eq!(model_of(id), "stale");
            assert!(queued(id));
        });
    }

    #[test]
    fn are_left_as_they_are_while_their_photo_cannot_be_downloaded_and_checked_at_the_next_start() {
        rt::run(async {
            let _db = set_up();
            serve(None);
            let id = store("nophoto", true);
            recheck_glass(0, RECHECK_PAUSE_MS).await.unwrap();
            assert_eq!(model_of(id), "bria+glass2");
            assert!(!queued(id));
            assert!(image_stored(id, ImageSize::Large).unwrap());
        });
    }

    #[test]
    fn are_tried_once_more_at_the_end_of_the_pass_when_something_failed_in_passing() {
        rt::run(async {
            let _db = set_up();
            let jpeg = photo();
            let steady = store("steady", false);
            let flaky = store("flaky", false);
            let refused = Cell::new(0);
            // The photo host refuses this one once
            let requested =
                hosts(move |url| respond((!url.contains("flaky_x.jpg") || refused.replace(refused.get() + 1) != 0).then_some(jpeg.as_slice()), url));
            recheck_glass(0, RECHECK_PAUSE_MS).await.unwrap();
            assert_eq!(asked(&requested, "flaky_x.jpg"), 2);
            assert_eq!([model_of(steady), model_of(flaky)], ["bria+glass3", "bria+glass3"]);
        });
    }

    /// The Jest test counts the timers of 60 s that are set and does not sit through them.
    /// Here the clock is the test's: the pauses are what passes on it.
    #[test]
    fn are_not_waited_for_again_in_that_second_try_when_the_same_ones_still_fail() {
        rt::run_paused(async {
            let db = set_up();
            let jpeg = photo();
            let steady = store("steadier", false);
            // checked first: the most popular
            db.run("UPDATE catalog SET votes = 99 WHERE id = ?", [steady]).unwrap();
            for i in 0..10 {
                store(&format!("gone{i}"), false);
            }
            let requested = hosts(move |url| respond((!url.contains("gone")).then_some(jpeg.as_slice()), url));
            let started = clock::now_ms();
            recheck_glass(0, 60_000).await.unwrap();
            // One that works, then ten that do not: a pause after the fifth and after the tenth.
            // Then the ten once more, straight through
            assert_eq!((clock::now_ms() - started) / 60_000, 2);
            assert_eq!(clock::now_ms() - started, 2 * 60_000);
            assert_eq!(requested.borrow().len(), 21);
            assert_eq!(model_of(steady), "bria+glass3");
        });
    }

    #[test]
    fn are_left_as_they_are_while_the_worker_gives_no_answer_nothing_is_marked_unchanged_unseen() {
        rt::run(async {
            let _db = set_up();
            serve(Some(photo()));
            // worker.down = true
            image_worker_stand_in(|_, _, _| None, |_, _, _, _| None);
            let id = store("noworker", true);
            recheck_glass(0, RECHECK_PAUSE_MS).await.unwrap();
            assert_eq!(model_of(id), "bria+glass2");
            assert!(!queued(id));
        });
    }

    #[test]
    fn wait_when_nothing_can_be_checked_instead_of_running_through_the_catalog() {
        rt::run_paused(async {
            let _db = set_up();
            let requested = serve(None);
            for i in 0..12 {
                store(&format!("down{i}"), false);
            }
            // The pause between tries is the only timer here: what passes on the clock is the pauses
            let started = clock::now_ms();
            recheck_glass(0, 60_000).await.unwrap();
            // 12 photos that do not download: a pause after the fifth and after the tenth
            assert_eq!(clock::now_ms() - started, 2 * 60_000);
            assert_eq!(requested.borrow().len(), 12);
        });
    }

    #[test]
    fn are_kept_when_the_photo_under_their_address_is_not_the_one_they_show() {
        rt::run(async {
            let _db = set_up();
            let recoloured = store("recoloured", false);
            serve(Some(golden("navy-240.jpg")));
            recheck_glass(0, RECHECK_PAUSE_MS).await.unwrap();
            assert_eq!(model_of(recoloured), "bria+glass2");
            assert!(!queued(recoloured));
            // ...or one of another shape
            let reshaped = store("reshaped", false);
            serve(Some(golden("glass-480.jpg")));
            recheck_glass(0, RECHECK_PAUSE_MS).await.unwrap();
            assert_eq!(model_of(reshaped), "bria+glass2");
            assert!(!queued(reshaped));
        });
    }
}

// ---------- beyond the Jest tests: the check ----------

mod the_glass_check {
    use super::*;

    /// A cut-out to check with one stored size, which is all the check reads.
    fn slim(n: usize) -> i64 {
        let name = format!("many{n}");
        let id = perfume(&format!("Glass/{name}"), &name, &format!("perfumes/gl/{name}_x.jpg"), &name, "Glass");
        catalog::set_image(id, 1440, "image/webp", b"x").unwrap();
        catalog::set_image_meta(id, None, Some("bria+glass2"), Some("first"), None).unwrap();
        id
    }

    #[test]
    fn leaves_a_gap_after_each_cut_out_and_a_minute_before_it_tries_again_what_failed() {
        rt::run_paused(async {
            let _db = set_up();
            let jpeg = photo();
            // Nothing fails: a gap after each, the last too
            let requested = serve(Some(jpeg.clone()));
            let (a, b) = (store("gap1", false), store("gap2", false));
            let started = clock::now_ms();
            recheck_glass(RECHECK_GAP_MS, RECHECK_PAUSE_MS).await.unwrap();
            assert_eq!(clock::now_ms() - started, 2 * 700);
            assert_eq!([model_of(a), model_of(b)], ["bria+glass3", "bria+glass3"]);
            assert_eq!(requested.borrow().len(), 2);

            // One is refused once: three gaps, the minute, and the gap after the second try
            let c = store("gap3", false);
            let flaky = store("gapflaky", false);
            let d = store("gap4", false);
            let refused = Cell::new(0);
            let requested = hosts(move |url| respond((!url.contains("gapflaky") || refused.replace(refused.get() + 1) != 0).then_some(jpeg.as_slice()), url));
            let started = clock::now_ms();
            recheck_glass(RECHECK_GAP_MS, RECHECK_PAUSE_MS).await.unwrap();
            assert_eq!(clock::now_ms() - started, 3 * 700 + 60_000 + 700);
            assert_eq!([model_of(c), model_of(flaky), model_of(d)], ["bria+glass3", "bria+glass3", "bria+glass3"]);
            assert_eq!(requested.borrow().len(), 4);
            assert_eq!(
                summary().last().map(String::as_str),
                Some("Glass repair: of 3 stored cut-outs, 3 are unchanged, 0 are queued for a re-render, 0 could not be checked")
            );
        });
    }

    #[test]
    fn gives_up_after_twelve_waits_and_leaves_the_rest_for_the_next_start() {
        rt::run_paused(async {
            let _db = set_up();
            let requested = serve(None);
            let ids: Vec<i64> = (0..70).map(slim).collect();
            let started = clock::now_ms();
            recheck_glass(0, RECHECK_PAUSE_MS).await.unwrap();
            // Five that cannot be checked, a wait of ten minutes; the thirteenth time it gives up instead
            assert_eq!(clock::now_ms() - started, 12 * 600_000);
            assert_eq!(requested.borrow().len(), 13 * 5);
            assert!(ids.iter().all(|id| model_of(*id) == "bria+glass2" && !queued(*id)));
            assert_eq!(logger::captured_at(Level::Warn), ["Glass repair: the stored cut-outs still cannot be checked; the rest waits for the next start"]);
        });
    }

    #[test]
    fn says_what_it_found_and_names_at_most_twenty_it_could_not_check() {
        rt::run(async {
            let _db = set_up();
            serve(None);
            // Nothing to check: nothing said
            recheck_glass(0, 0).await.unwrap();
            assert!(summary().is_empty());
            let ids: Vec<i64> = (0..3).map(slim).collect();
            // (No wait between the tries: the test is about what is said)
            recheck_glass(0, 0).await.unwrap();
            let named = ids.iter().map(i64::to_string).collect::<Vec<_>>().join(", ");
            assert_eq!(
                summary(),
                [format!("Glass repair: of 3 stored cut-outs, 0 are unchanged, 0 are queued for a re-render, 3 could not be checked ({named})")]
            );
            let more: Vec<i64> = (3..22).map(slim).collect();
            recheck_glass(0, 0).await.unwrap();
            let named = ids.iter().chain(&more).take(20).map(i64::to_string).collect::<Vec<_>>().join(", ");
            assert_eq!(
                summary(),
                [format!("Glass repair: of 22 stored cut-outs, 0 are unchanged, 0 are queued for a re-render, 22 could not be checked ({named}, ...)")]
            );
        });
    }

    #[test]
    fn counts_a_check_that_fails_as_one_that_could_not_be_made_and_goes_on() {
        rt::run(async {
            let _db = set_up();
            let jpeg = photo();
            // The stored picture of one cannot be read; the photo of another is no picture
            let unreadable = slim(1);
            let good = store("readable", false);
            let no_picture = store("nopicture", false);
            hosts(move |url| respond(Some(if url.contains("nopicture") { b"no picture".as_slice() } else { jpeg.as_slice() }), url));
            recheck_glass(0, RECHECK_PAUSE_MS).await.unwrap();
            let warnings = logger::captured_at(Level::Warn);
            // The bad stored image fails on both passes. An unreadable download
            // counts as unavailable and leaves its existing recipe in place.
            assert_eq!(warnings.len(), 2, "{warnings:?}");
            assert!(warnings.iter().all(|line| line.starts_with(&format!("Glass check of image {unreadable} failed: "))));
            for id in [unreadable, no_picture] {
                assert_eq!(model_of(id), "bria+glass2");
            }
            assert_eq!(model_of(good), "bria+glass3");
        });
    }

    #[test]
    fn marks_a_cut_out_with_nothing_stored_to_compare_as_current_and_reads_the_large_size_when_there_is_no_larger() {
        rt::run(async {
            let db = set_up();
            let requested = serve(Some(photo()));
            // A record without a picture: the next view renders it afresh anyway
            let bare = perfume("Glass/bare", "bare", "perfumes/gl/bare_x.jpg", "bare", "Glass");
            catalog::set_image_meta(bare, None, Some("bria+glass2"), Some("first"), None).unwrap();
            // Rendered before the largest size existed
            let older = store("older", true);
            db.run("DELETE FROM image_cache_v4 WHERE id = ? AND width = 1440", [older]).unwrap();
            // The first source has no photo of it any more, and one made from a second photo has lost its page there
            let photoless = store("photoless", true);
            db.run("UPDATE catalog SET image = NULL WHERE id = ?", [photoless]).unwrap();
            let unlinked = store_from("unlinked", true, "second");
            recheck_glass(0, RECHECK_PAUSE_MS).await.unwrap();
            // (the queue may already be fetching the photo for the new cut-out of the one that changed)
            assert!(asked(&requested, "older_x.jpg") >= 1);
            assert!(requested.borrow().iter().all(|url| *url == first_url("perfumes/gl/older_x.jpg")), "{:?}", requested.borrow());
            assert_eq!([model_of(bare), model_of(older), model_of(photoless), model_of(unlinked)], ["bria+glass3", "stale", "bria+glass2", "bria+glass2"]);
            assert!(queued(older) && !queued(bare));
        });
    }

    #[test]
    fn does_not_mark_or_queue_a_cut_out_that_was_made_anew_while_it_was_checked() {
        rt::run(async {
            let db = set_up();
            let gate = Gate::shut();
            let id = store("meanwhile", true);
            let checking = recheck_glass(0, RECHECK_PAUSE_MS);
            rt::settle().await;
            // Its photo is on its way; the queue renders the cut-out anew meanwhile
            db.run("UPDATE image_meta SET model = 'bria+glass3' WHERE id = ?", [id]).unwrap();
            gate.answer(&first_url("perfumes/gl/meanwhile_x.jpg"), Some(&photo()));
            checking.await.unwrap();
            assert_eq!(model_of(id), "bria+glass3");
            assert!(!queued(id));
            assert_eq!(summary(), ["Glass repair: of 1 stored cut-outs, 0 are unchanged, 0 are queued for a re-render, 0 could not be checked"]);
        });
    }

    #[test]
    fn is_one_pass_at_a_time_and_gives_its_flag_back_however_it_ends() {
        rt::run(async {
            let _db = set_up();
            let gate = Gate::shut();
            let id = store("once", false);
            let first = recheck_glass(0, RECHECK_PAUSE_MS);
            // Marked as under way when it is asked for; asked for again, it is answered at once
            assert!(RECHECKING.get() && !first.is_settled());
            assert_eq!(recheck_glass(0, RECHECK_PAUSE_MS).peek(), Some(Ok(())));
            rt::settle().await;
            gate.answer(&first_url("perfumes/gl/once_x.jpg"), Some(&photo()));
            first.await.unwrap();
            assert!(!RECHECKING.get());
            assert_eq!(gate.requested.borrow().len(), 1);
            assert_eq!(model_of(id), "bria+glass3");

            // The store fails: the pass fails, and the next one can begin
            let again = store("twice", false);
            database::fail_when(|sql| sql.contains("FROM image_meta m").then(database::busy));
            assert!(recheck_glass(0, RECHECK_PAUSE_MS).await.is_err_and(|err| err.is_database_busy()));
            assert!(!RECHECKING.get());
            // ...also when it fails half-way, at the marking
            database::fail_when(|sql| sql.contains("UPDATE image_meta SET model").then(database::busy));
            let half_way = recheck_glass(0, RECHECK_PAUSE_MS);
            rt::settle().await;
            gate.answer(&first_url("perfumes/gl/twice_x.jpg"), Some(&photo()));
            assert!(half_way.await.is_err());
            assert!(!RECHECKING.get());
            database::fail_never();
            assert_eq!(model_of(again), "bria+glass2");
        });
    }

    #[test]
    fn is_not_made_when_a_lighter_models_masks_are_refined_here() {
        rt::run(async {
            let _db = set_up();
            let mut settings = crate::config::Config::defaults();
            settings.background_model.name = "birefnet".to_owned();
            crate::config::set(settings);
            let requested = serve(Some(photo()));
            let id = perfume("Glass/lighter", "lighter", "perfumes/gl/lighter_x.jpg", "lighter", "Glass");
            catalog::set_image(id, 1440, "image/webp", &golden("glass-bitten.webp")).unwrap();
            catalog::set_image_meta(id, None, Some("birefnet+glass2"), Some("first"), None).unwrap();
            let checking = recheck_glass(0, RECHECK_PAUSE_MS);
            assert_eq!(checking.peek(), Some(Ok(())));
            assert!(!RECHECKING.get());
            rt::settle().await;
            assert!(requested.borrow().is_empty());
            assert_eq!(model_of(id), "birefnet+glass2");
        });
    }
}

// ---------- beyond the Jest tests: the repairs of the start ----------

mod at_the_start {
    use super::*;
    use crate::pixels;

    fn bare(name: &str) -> i64 {
        perfume(&format!("Start/{name}"), name, &format!("perfumes/st/{name}_x.jpg"), name, "Start")
    }

    #[test]
    fn images_that_kept_their_background_are_dropped_so_they_are_made_again() {
        rt::run(async {
            let db = set_up();
            assert_eq!(purge_uncut_images().await.unwrap(), 0);
            assert!(logger::captured_at(Level::Info).is_empty());
            // Every pixel solid, with and without an alpha channel; and a cut-out
            let (solid, plain, cut) = (bare("solid"), bare("plain"), bare("cut"));
            for (id, picture) in [(solid, "black-300x400.webp"), (plain, "glass.jpg"), (cut, "glass-whole.webp")] {
                for width in [240, 720] {
                    catalog::set_image(id, width, "image/webp", &golden(picture)).unwrap();
                }
                catalog::set_image_meta(id, None, Some("bria"), Some("first"), None).unwrap();
            }
            assert_eq!(purge_uncut_images().await.unwrap(), 2);
            assert_eq!(logger::captured_at(Level::Info), ["Re-rendering 2 images that kept their background"]);
            for id in [solid, plain] {
                assert!(!catalog::has_final_image(id, 240).unwrap() && !catalog::has_final_image(id, 720).unwrap());
                assert_eq!(catalog::get_image_meta(id).unwrap(), None);
            }
            assert!(catalog::has_final_image(cut, 240).unwrap() && catalog::get_image_meta(cut).unwrap().is_some());
            // A stored picture that cannot be read fails the cleanup, as sharp's failure did (the start logs that and goes on)
            db.run("UPDATE image_cache_v4 SET data = x'00' WHERE id = ? AND width = 240", [cut]).unwrap();
            assert!(purge_uncut_images().await.is_err());
        });
    }

    #[test]
    fn cut_outs_without_a_record_get_their_box_measured_and_keep_their_render_time() {
        rt::run(async {
            let db = set_up();
            let (measured, large_only, small_only, recorded) = (bare("measured"), bare("largeonly"), bare("smallonly"), bare("recorded"));
            let whole = golden("glass-whole.webp");
            for width in [240, 720] {
                catalog::set_image(measured, width, "image/webp", &whole).unwrap();
            }
            db.run("UPDATE image_cache_v4 SET fetched_at = '2026-11-20 10:11:12' WHERE id = ?", [measured]).unwrap();
            catalog::set_image(large_only, 720, "image/webp", &whole).unwrap();
            // Only the large size is measured
            catalog::set_image(small_only, 240, "image/webp", &whole).unwrap();
            catalog::set_image(recorded, 720, "image/webp", &whole).unwrap();
            catalog::set_image_meta(recorded, None, Some("bria+glass3"), Some("first"), None).unwrap();
            backfill_image_meta().await.unwrap();
            let picture = pixels::decode_rgba(&whole).unwrap();
            let expected = opaque_bounds(&picture.data, picture.width, picture.height);
            assert!(expected.is_some_and(|bounds| (bounds.x - 80.0 / 240.0).abs() < 0.01 && (bounds.w - 80.0 / 240.0).abs() < 0.01));
            // Rendered when its small size was stored
            let meta = catalog::get_image_meta(measured).unwrap().expect("its record");
            assert_eq!((meta.bounds, meta.rendered_at.as_str(), meta.model, meta.source), (expected, "2026-11-20 10:11:12", None, None));
            // ...and without a small size, now
            let meta = catalog::get_image_meta(large_only).unwrap().expect("its record");
            assert_eq!(meta.bounds, expected);
            let rendered = crate::catalog::service::image_state::rendered_ms(&meta.rendered_at).expect("a time");
            assert!((clock::now_ms() - rendered).abs() < 60_000, "{}", meta.rendered_at);
            assert_eq!(catalog::get_image_meta(small_only).unwrap(), None);
            assert_eq!(catalog::get_image_meta(recorded).unwrap().expect("its record").bounds, None);
            // An unreadable picture fails the backfill (the start logs that and goes on)
            let broken = bare("broken");
            catalog::set_image(broken, 720, "image/webp", b"x").unwrap();
            assert!(backfill_image_meta().await.is_err());
        });
    }

    #[test]
    fn the_retired_builds_cut_outs_are_marked_and_queued_once() {
        rt::run(async {
            let db = set_up();
            let (before, after, no_small) = (bare("before"), bare("after"), bare("nosmall"));
            for (id, width, at) in [(before, 240, "2026-11-27 23:59:59"), (after, 240, "2026-11-28 00:54:00"), (no_small, 720, "2026-11-28 09:00:00")] {
                catalog::set_image(id, width, "image/webp", b"x").unwrap();
                db.run("UPDATE image_cache_v4 SET fetched_at = ? WHERE id = ?", params![at, id]).unwrap();
                db.run("INSERT INTO image_meta (id, bounds, rendered_at) VALUES (?, NULL, '2026-11-30 12:00:00')", [id]).unwrap();
            }
            migrate_int8_renders().unwrap();
            let record = |id: i64| {
                let meta = catalog::get_image_meta(id).unwrap().expect("its record");
                (meta.model.expect("a model"), meta.rendered_at)
            };
            assert_eq!(record(before), ("bria".to_owned(), "2026-11-27 23:59:59".to_owned()));
            assert_eq!(record(after), ("bria-int8".to_owned(), "2026-11-28 00:54:00".to_owned()));
            // Without a small size there is no time to go by: its record's own stays
            assert_eq!(record(no_small), ("bria".to_owned(), "2026-11-30 12:00:00".to_owned()));
            let jobs: Vec<(i64, i64)> = db.all("SELECT id, priority FROM image_jobs", [], |row| Ok((row.get(0)?, row.get(1)?))).unwrap();
            assert_eq!(jobs, [(after, 0)]);
            assert_eq!(logger::captured_at(Level::Info), ["Queued INT8 cut-outs for a full-precision re-render"]);
            // Once: a second start changes nothing and says nothing
            db.run("UPDATE image_meta SET model = 'bria+glass3' WHERE id = ?", [after]).unwrap();
            db.exec("DELETE FROM image_jobs").unwrap();
            migrate_int8_renders().unwrap();
            assert_eq!(record(after).0, "bria+glass3");
            assert!(!queued(after));
            assert!(logger::captured_at(Level::Info).is_empty());
        });
    }

    #[test]
    fn the_choices_for_the_second_photo_are_opened_again_once() {
        rt::run(async {
            let db = set_up();
            let link_of = |name: &str, sid: i64, photo: Option<i64>, by_hand: i64| {
                let id = bare(name);
                db.run(
                    "INSERT INTO second_link (id, sid, path, photo, photo_by_hand, photo_tried_at) VALUES (?, ?, ?, ?, ?, datetime('now'))",
                    params![id, sid, format!("/perfume/Start/{name}-{sid}.html"), photo, by_hand],
                )
                .unwrap();
                id
            };
            let (second, first, by_hand) = (link_of("second", 601, Some(1), 0), link_of("first", 602, Some(0), 0), link_of("byhand", 603, Some(1), 1));
            let choice = |id: i64| -> (Option<i64>, bool) {
                db.get("SELECT photo, photo_tried_at IS NOT NULL FROM second_link WHERE id = ?", [id], |row| Ok((row.get(0)?, row.get(1)?)))
                    .unwrap()
                    .expect("a link")
            };
            redo_second_photo_choices().unwrap();
            assert_eq!([choice(second), choice(first), choice(by_hand)], [(None, false), (Some(0), true), (Some(1), true)]);
            assert_eq!(logger::captured_at(Level::Info), ["Choosing again between the photos of 1 perfumes"]);
            // Once: a choice for the second photo made since stays
            db.run("UPDATE second_link SET photo = 1 WHERE id = ?", [second]).unwrap();
            redo_second_photo_choices().unwrap();
            assert_eq!(choice(second).0, Some(1));
            assert!(logger::captured_at(Level::Info).is_empty());
        });
    }

    #[test]
    fn perfumes_without_a_counterpart_are_looked_for_again_once() {
        rt::run(async {
            let db = set_up();
            let (linked, nowhere) = (bare("linked"), bare("nowhere"));
            db.run("INSERT INTO second_link (id, sid, path) VALUES (?, 701, '/perfume/Start/linked-701.html')", [linked]).unwrap();
            db.run("INSERT INTO second_link (id) VALUES (?)", [nowhere]).unwrap();
            let kept = || db.all("SELECT id FROM second_link ORDER BY id", [], |row| row.get::<_, i64>(0)).unwrap();
            look_again_for_missing_counterparts().unwrap();
            assert_eq!(kept(), [linked]);
            assert_eq!(logger::captured_at(Level::Info), ["Looking again for 1 perfumes at the second source"]);
            // Once: what is found since stays for its two weeks
            db.run("INSERT INTO second_link (id) VALUES (?)", [nowhere]).unwrap();
            look_again_for_missing_counterparts().unwrap();
            assert_eq!(kept(), [linked, nowhere]);
            assert!(logger::captured_at(Level::Info).is_empty());
        });
    }

    #[test]
    fn proportions_are_recorded_from_the_large_size_when_there_is_no_small_one_and_an_unreadable_picture_does_not_stop_the_rest() {
        rt::run(async {
            let _db = set_up();
            let bounds = catalog::ImageBounds { x: 0.25, y: 0.0, w: 0.5, h: 1.0 };
            let (broken, large_only, boxless, without) = (bare("broken"), bare("largeonly"), bare("boxless"), bare("without"));
            catalog::set_image(broken, 240, "image/webp", b"no picture").unwrap();
            catalog::set_image(large_only, 720, "image/webp", &golden("black-300x400.webp")).unwrap();
            catalog::set_image(boxless, 240, "image/webp", &golden("black-300x400.webp")).unwrap();
            for id in [broken, large_only, without] {
                catalog::set_image_meta(id, Some(&bounds), Some("bria+glass3"), Some("first"), None).unwrap();
            }
            catalog::set_image_meta(boxless, None, Some("bria+glass3"), Some("first"), None).unwrap();
            backfill_image_aspect().await.unwrap();
            let aspect = |id: i64| catalog::get_image_meta(id).unwrap().expect("its record").aspect;
            // half of 300 wide, all of 400 tall
            assert_eq!([aspect(broken), aspect(large_only), aspect(boxless), aspect(without)], [None, Some(0.375), None, None]);
        });
    }
}
