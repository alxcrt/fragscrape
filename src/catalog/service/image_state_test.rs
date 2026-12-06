//! What records report of a perfume's image, and when a stored cut-out is made again
//! (image_state.rs), each checked against `service.ts`. The Jest tests reach these only
//! through the service (`toItem`, `imageStored`, `recheckGlass`); here each is asked directly.
//!
//! The render times are also asked of the TypeScript's own expression
//! (tools/golden/service_images.cjs, tests/golden/service_images/render_epoch.json).

use rusqlite::params;
use serde::Deserialize;

use super::*;
use crate::catalog::service::photos::tests::{perfume, row, set_up, stub_cut_out};
use crate::config::{self, Config};
use crate::database::Db;

fn with_photo(name: &str) -> i64 {
    perfume(&format!("State/{name}"), &format!("st{name}"), &format!("perfumes/st/st{name}_{name}-state_1200.jpg"), name, "State")
}

fn searched(name: &str) -> i64 {
    catalog::insert_from_search(name, "State", Some(2024), None).unwrap()
}

fn set_model(name: &str) {
    let mut settings = Config::defaults();
    settings.background_model.name = name.to_owned();
    config::set(settings);
}

mod a_photo {
    use super::*;

    #[test]
    fn is_the_first_sources_or_a_linked_perfumes_second_one_unless_that_was_the_coming_soon_graphic_lately() {
        let db = set_up();
        let has = |id: i64| has_photo(&row(id)).unwrap();
        let (first, none) = (with_photo("first"), searched("none"));
        assert!(has(first) && !has(none));
        // An address that is empty is none
        db.run("UPDATE catalog SET image = '' WHERE id = ?", [first]).unwrap();
        assert!(!has(first));
        // Linked: the second source has a photo of every perfume it lists...
        second::set_link(none, 801, "/perfume/State/None-801.html").unwrap();
        assert!(has(none));
        // ...unless it was the "coming soon" graphic not long ago
        second::set_no_photo(none, true).unwrap();
        assert!(!has(none));
        db.run("UPDATE second_link SET photo_none_at = datetime('now', '-8 days') WHERE id = ?", [none]).unwrap();
        assert!(has(none));
        // "No counterpart at the second source" is no link
        let nowhere = searched("nowhere");
        db.run("INSERT INTO second_link (id, sid, path) VALUES (?, NULL, NULL)", [nowhere]).unwrap();
        assert!(!has(nowhere));
        // The first source's photo is one whatever the second source says
        let both = with_photo("both");
        second::set_link(both, 802, "/perfume/State/Both-802.html").unwrap();
        second::set_no_photo(both, true).unwrap();
        assert!(has(both));
    }

    #[test]
    fn is_reported_as_none_pending_until_the_small_cut_out_is_stored_and_ready_from_then() {
        let db = set_up();
        let status = |id: i64| image_status(&row(id)).unwrap();
        let (shown, hidden) = (with_photo("shown"), searched("hidden"));
        assert_eq!((status(shown), status(hidden)), (ImageStatus::Pending, ImageStatus::None));
        // A larger size alone does not make it ready
        catalog::set_image(shown, 720, "image/webp", b"x").unwrap();
        assert_eq!(status(shown), ImageStatus::Pending);
        catalog::set_image(shown, 240, "image/webp", b"x").unwrap();
        assert_eq!(status(shown), ImageStatus::Ready);
        // Without a photo there is no image, even if a cut-out is stored
        catalog::set_image(hidden, 240, "image/webp", b"x").unwrap();
        assert_eq!(status(hidden), ImageStatus::None);
        db.run("UPDATE catalog SET image = NULL WHERE id = ?", [shown]).unwrap();
        assert_eq!(status(shown), ImageStatus::None);
        // As the records carry it
        assert_eq!(crate::js::json(&[ImageStatus::Ready, ImageStatus::Pending, ImageStatus::None]), r#"["ready","pending","none"]"#);
        assert_eq!(IMAGE_VERSION, 7);
    }
}

mod a_render_time {
    use super::*;

    #[test]
    fn is_seconds_since_1970_and_none_for_what_is_no_time() {
        assert_eq!(render_epoch(Some("2026-11-28 00:54:00")), Some(1_795_827_240));
        assert_eq!(rendered_ms("2026-11-28 00:54:00"), Some(1_795_827_240_000));
        assert_eq!(render_epoch(None), None);
        assert_eq!(render_epoch(Some("")), None);
        // Not a number in the TypeScript, which every caller took as none
        assert_eq!(render_epoch(Some("never")), None);
        assert_eq!(rendered_ms("never"), None);
        // The start of time is a time (the address of an image leaves a `t` of 0 out)
        assert_eq!(render_epoch(Some("1970-01-01 00:00:00")), Some(0));
        // Rounded down, before 1970 too
        assert_eq!(render_epoch(Some("2026-11-28 00:54:00.999")), Some(1_795_827_240));
        assert_eq!(render_epoch(Some("1969-12-31 23:59:59.500")), Some(-1));
    }

    #[derive(Deserialize)]
    struct Case {
        input: String,
        /// `Math.floor(Date.parse(input.replace(' ', 'T') + 'Z') / 1000)`; `null` for what is no number
        output: Option<i64>,
    }

    #[test]
    fn is_what_the_typescript_reads_from_every_stored_form() {
        let path = format!("{}/tests/golden/service_images/render_epoch.json", env!("CARGO_MANIFEST_DIR"));
        let cases: Vec<Case> = serde_json::from_str(&std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("{path}: {err}"))).unwrap();
        assert!(cases.len() >= 30);
        let differing: Vec<(&str, Option<i64>, Option<i64>)> =
            cases.iter().map(|case| (case.input.as_str(), render_epoch(Some(&case.input)), case.output)).filter(|(_, ours, theirs)| ours != theirs).collect();
        for (input, ours, theirs) in &differing {
            eprintln!("{input:?}: {ours:?} here, {theirs:?} there");
        }
        // Every form SQLite's datetime() writes (the only one the column holds), with and
        // without a fraction of a second or the seconds, is read as there, and so is 24:00:00
        // (the next day). What is no date SQLite would write is read by V8's lenient reader in
        // the TypeScript, and is no time here (clock::parse): a day the month does not have
        // (V8: the days after its end), a date without a time before the "Z" this adds, and
        // a lone digit (V8: "0Z" is the year 2000)
        let stricter = ["2023-02-29 00:00:00", "2026-11-28", "2026-11-31 00:00:00", "0"];
        assert_eq!(differing.iter().map(|(input, ours, _)| (*input, *ours)).collect::<Vec<_>>(), stricter.map(|input| (input, None)));
    }
}

mod the_recipe {
    use super::*;

    #[test]
    fn names_the_model_and_what_is_done_to_its_mask() {
        set_model("bria");
        assert_eq!((render_id().as_str(), earlier_recipe().as_str()), ("bria+glass3", "bria+glass2"));
        // A lighter model's mask is refined here, and no glass is repaired
        set_model("isnet");
        assert_eq!((render_id().as_str(), earlier_recipe().as_str()), ("isnet", "isnet+glass2"));
        set_model("birefnet");
        assert_eq!(render_id(), "birefnet");
        // A name that is no model means BRIA
        set_model("no such model");
        assert_eq!(render_id(), "bria+glass3");
    }
}

mod an_outdated_cut_out {
    use super::*;

    /// A perfume whose cut-out has this record.
    fn recorded(db: &Db, name: &str, model: Option<&str>, source: Option<&str>, pinned: Option<&str>) -> i64 {
        let id = with_photo(name);
        db.run("INSERT INTO image_meta (id, bounds, model, source, pinned) VALUES (?, NULL, ?, ?, ?)", params![id, model, source, pinned]).unwrap();
        id
    }

    fn choose(db: &Db, id: i64, sid: i64, photo: Option<i64>) {
        db.run(
            "INSERT OR REPLACE INTO second_link (id, sid, path, photo) VALUES (?, ?, ?, ?)",
            params![id, sid, format!("/perfume/State/X-{sid}.html"), photo],
        )
        .unwrap();
    }

    #[test]
    fn is_one_made_by_another_model_or_recipe() {
        let db = set_up();
        let of = |name: &str, model: Option<&str>| outdated(recorded(&db, name, model, Some("first"), None)).unwrap();
        assert!(!of("current", Some("bria+glass3")));
        // The recipe before this one stays current until each cut-out has been checked
        assert!(!of("earlier", Some("bria+glass2")));
        for (name, model) in [("plain", "bria"), ("int", "bria-int8"), ("older", "bria+glass1"), ("stale", "stale"), ("other", "isnet"), ("pin", "pinned")] {
            assert!(of(name, Some(model)), "{model}");
        }
        // A record without a model (measured at a start, not rendered)
        assert!(of("unknown", None));
        // Without a record there is nothing to be outdated: no cut-out, or one stored before records
        assert!(!outdated(with_photo("bare")).unwrap());
        assert!(!outdated(999_999).unwrap());
    }

    #[test]
    fn is_one_whose_model_is_no_longer_the_one_that_is_set() {
        let db = set_up();
        let (bria, isnet, earlier) = (
            recorded(&db, "a", Some("bria+glass3"), None, None),
            recorded(&db, "b", Some("isnet"), None, None),
            recorded(&db, "c", Some("isnet+glass2"), None, None),
        );
        assert_eq!([outdated(bria).unwrap(), outdated(isnet).unwrap(), outdated(earlier).unwrap()], [false, true, true]);
        set_model("isnet");
        assert_eq!([outdated(bria).unwrap(), outdated(isnet).unwrap(), outdated(earlier).unwrap()], [true, false, false]);
    }

    #[test]
    fn is_one_made_from_the_other_sources_photo_once_the_choice_is_made() {
        let db = set_up();
        // (which photo it shows, which was chosen) and whether it is made again
        let cases = [
            (Some("first"), None, false),
            (Some("second"), None, false),
            (Some("first"), Some(1), true),
            (Some("second"), Some(1), false),
            (Some("first"), Some(0), false),
            (Some("second"), Some(0), true),
            // What shows no source's photo by its record shows the first one's
            (None, Some(1), true),
            (None, Some(0), false),
        ];
        for (n, (source, photo, again)) in cases.into_iter().enumerate() {
            let id = recorded(&db, &format!("choice{n}"), Some("bria+glass3"), source, None);
            // Not linked, no choice
            assert!(!outdated(id).unwrap());
            choose(&db, id, 900 + n as i64, photo);
            assert_eq!(outdated(id).unwrap(), again, "{source:?} {photo:?}");
        }
        // "No counterpart" is no choice
        let nowhere = recorded(&db, "nowhere", Some("bria+glass3"), Some("second"), None);
        db.run("INSERT INTO second_link (id, sid, path, photo) VALUES (?, NULL, NULL, 1)", [nowhere]).unwrap();
        assert!(!outdated(nowhere).unwrap());
    }

    #[test]
    fn is_never_one_that_was_put_in_by_hand() {
        let db = set_up();
        let pinned = recorded(&db, "pinned", Some("pinned"), None, Some("file"));
        choose(&db, pinned, 950, Some(1));
        assert!(!outdated(pinned).unwrap());
        // Unpinned (the origin taken away), it is one of the pipeline's own again
        db.run("UPDATE image_meta SET pinned = NULL WHERE id = ?", [pinned]).unwrap();
        assert!(outdated(pinned).unwrap());
        // An origin that is empty is none
        let empty = recorded(&db, "empty", Some("pinned"), None, Some(""));
        assert!(outdated(empty).unwrap());
    }

    #[test]
    fn fails_when_the_store_does() {
        let db = set_up();
        let id = with_photo("failing");
        stub_cut_out(&db, id, "bria+glass3", "first");
        crate::database::fail_when(|sql| sql.contains("FROM image_meta").then(crate::database::busy));
        assert!(outdated(id).is_err_and(|err| err.is_database_busy()));
        crate::database::fail_when(|sql| sql.contains("FROM second_link").then(crate::database::busy));
        assert!(outdated(id).is_err());
        assert!(has_photo(&row(searched("unseen"))).is_err());
        crate::database::fail_never();
    }
}
