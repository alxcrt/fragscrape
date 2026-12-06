use std::cell::RefCell;
use std::future::ready;
use std::rc::Rc;

use super::*;
use crate::catalog::source::ListingItem;
use crate::database::Db;

/// A bottle-shaped block on nothing, 200 x 300 (a picture of the pinning tests)
fn cutout() -> Vec<u8> {
    let path = format!("{}/tests/golden/pinned/files/jest-cutout-254.png", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|err| panic!("{path}: {err}"))
}

fn fresh() -> Rc<Db> {
    let db = database::initialize_in_memory();
    catalog::init_catalog().unwrap();
    changes::init().unwrap();
    db
}

fn perfume(name: &str) -> i64 {
    catalog::upsert_item(&ListingItem {
        path: Some(format!("Pinned/{name}")),
        name: name.to_owned(),
        brand: "Pinned".to_owned(),
        year: Some(2020),
        ..ListingItem::default()
    })
    .unwrap()
}

/// A perfume linked to page `sid` of the second source
fn linked(name: &str, sid: i64) -> i64 {
    let id = perfume(name);
    second::set_link(id, sid, &format!("/perfume/Pinned/{name}-{sid}.html")).unwrap();
    id
}

/// What a command ended with, and the lines it printed.
async fn pin(arguments: &[&str], stdin: Option<Vec<u8>>) -> (Result<u8>, Vec<String>) {
    let arguments: Vec<String> = arguments.iter().map(|argument| (*argument).to_owned()).collect();
    let mut said = Vec::new();
    let picture = async move { stdin.ok_or_else(|| io::Error::other("nothing was to be read from the standard input")) };
    let code = run(&arguments, picture, |line| said.push(line)).await;
    (code, said)
}

fn failure(done: &(Result<u8>, Vec<String>)) -> Option<&str> {
    done.0.as_ref().err().map(Error::message)
}

#[test]
fn the_second_source_s_cut_out_is_fetched_checked_and_pinned() {
    rt::run(async {
        let db = fresh();
        let asked: Rc<RefCell<Vec<net::Request>>> = Rc::default();
        let seen = Rc::clone(&asked);
        net::stand_in(move |request: net::Request| {
            seen.borrow_mut().push(request.clone());
            let picture = |body: Vec<u8>| net::Response::new(200, body).with_header("Content-Type", "image/png").at(request.url.clone());
            ready(match request.url.rsplit('/').next() {
                Some("o.501.png") => Ok(picture(cutout())),
                Some("o.502.png") => Ok(net::Response::new(404, "gone").with_header("content-type", "image/png").at(request.url.clone())),
                Some("o.503.png") => Ok(net::Response::new(200, "<html>").with_header("content-type", "text/html").at(request.url.clone())),
                Some("o.504.png") => Ok(picture(Vec::new())),
                // Led somewhere else on the way
                Some("o.505.png") => Ok(picture(cutout()).at("https://elsewhere.example/o.505.png")),
                // More than is taken: what `net` says of an answer longer than it was told to take
                Some("o.506.png") => Err(Error::new("answer too large")),
                _ => Err(Error::new("connection refused")),
            })
        });
        let ids = [
            linked("Whole", 501),
            linked("Gone", 502),
            linked("Page", 503),
            linked("Empty", 504),
            linked("Moved", 505),
            linked("Huge", 506),
            linked("Down", 507),
        ];
        let unlinked = perfume("Unlinked");
        let named: Vec<String> = ids.iter().chain([&unlinked]).map(i64::to_string).collect();
        let arguments: Vec<&str> = std::iter::once("second").chain(named.iter().map(String::as_str)).collect();
        let (code, said) = pin(&arguments, None).await;
        let largest = db.get("SELECT length(data) FROM image_cache_v4 WHERE id = ? AND width = 1440", [ids[0]], |row| row.get::<_, i64>(0)).unwrap().unwrap();
        assert_eq!(
            said,
            [
                format!("{}: pinned, 200x300, {largest} bytes at the largest size", ids[0]),
                format!("{}: not pinned, the picture answered 404", ids[1]),
                format!("{}: not pinned, the answer is not a picture", ids[2]),
                format!("{}: not pinned, the picture is empty or too large", ids[3]),
                format!("{}: not pinned, the picture is somewhere else now", ids[4]),
                format!("{}: not pinned, the picture is empty or too large", ids[5]),
                format!("{}: not pinned, connection refused", ids[6]),
                format!("{unlinked}: not pinned, no page at the second source is linked"),
            ]
        );
        // One that was not pinned makes the command's code 1
        assert_eq!(code.unwrap(), 1);
        // Each was asked for once, at the second source's address for it, with the limits of the TypeScript
        {
            let asked = asked.borrow();
            assert_eq!(asked.len(), 7);
            assert_eq!(asked[0].url, second::cutout_url(501));
            assert!(asked.iter().all(|request| request.timeout_ms == 30_000 && request.max_bytes == 25 * 1024 * 1024 && request.follow_redirects));
        }
        // What was pinned is the second source's picture, and a change of the perfume's picture
        let stored =
            db.get("SELECT pinned, source FROM image_meta WHERE id = ?", [ids[0]], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))).unwrap();
        assert_eq!(stored, Some(("second-cutout".to_owned(), "second".to_owned())));
        let changed = changes::since(Some(0), 10).unwrap();
        assert_eq!(changed.changes.iter().map(|change| (change.id, change.kinds.names().collect::<Vec<_>>())).collect::<Vec<_>>(), [(ids[0], vec!["picture"])]);
        // All pinned: 0
        let (code, said) = pin(&["second", &ids[0].to_string()], None).await;
        assert_eq!((code.unwrap(), said.len()), (0, 1));
    });
}

#[test]
fn a_picture_from_the_standard_input_is_pinned_listed_and_handed_back() {
    rt::run(async {
        let db = fresh();
        let (a, b) = (perfume("By Hand"), perfume("Other"));
        let (code, said) = pin(&["file", &a.to_string()], Some(cutout())).await;
        assert_eq!(code.unwrap(), 0);
        assert_eq!(said.len(), 1);
        assert!(said[0].starts_with(&format!("{a}: pinned, 200x300, ")) && said[0].ends_with(" bytes at the largest size"), "{said:?}");
        let origin = |id: i64| db.get("SELECT pinned FROM image_meta WHERE id = ?", [id], |row| row.get::<_, Option<String>>(0)).unwrap().flatten();
        assert_eq!(origin(a).as_deref(), Some("file"));
        // With where it came from, and only the first id counts
        let (code, _) = pin(&["file", &b.to_string(), "the maker's press kit"], Some(cutout())).await;
        assert_eq!((code.unwrap(), origin(b).as_deref()), (0, Some("the maker's press kit")));

        let (code, listed) = pin(&["list"], None).await;
        assert_eq!(code.unwrap(), 0);
        let rendered = |id: i64| catalog::get_image_meta(id).unwrap().unwrap().rendered_at;
        assert_eq!(listed, [format!("{a}\tfile\t{}\tPinned By Hand", rendered(a)), format!("{b}\tthe maker's press kit\t{}\tPinned Other", rendered(b))]);

        let (code, said) = pin(&["unpin", &a.to_string(), "999", &a.to_string()], None).await;
        assert_eq!(code.unwrap(), 0);
        assert_eq!(
            said,
            [
                format!("{a}: unpinned; the pipeline renders it again when the image is next asked for"),
                "999: was not pinned".to_owned(),
                format!("{a}: was not pinned")
            ]
        );
        assert_eq!(pin(&["list"], None).await.1.len(), 1);

        // A picture that is none, and a perfume that is none: said on the standard error, code 1
        let unreadable = pin(&["file", &a.to_string()], Some(b"not a picture".to_vec())).await;
        assert!(failure(&unreadable).is_some() && unreadable.1.is_empty(), "{unreadable:?}");
        let nobody = pin(&["file", "424242"], Some(cutout())).await;
        assert_eq!(failure(&nobody), Some("No perfume 424242"));
        let unread = pin(&["file", &a.to_string()], None).await;
        assert_eq!(failure(&unread), Some("The picture could not be read from the standard input: nothing was to be read from the standard input"));
    });
}

#[test]
fn the_photo_the_pipeline_cuts_out_is_chosen_by_hand_or_handed_back_to_the_rules() {
    rt::run(async {
        let _db = fresh();
        let (id, unlinked) = (linked("Two Photos", 601), perfume("One Photo"));
        let named = id.to_string();
        let (code, said) = pin(&["photo", &named, "second"], None).await;
        assert_eq!(code.unwrap(), 0);
        assert_eq!(said, [format!("{id}: cut out from the second source's photo; rendered when the image is next asked for")]);
        assert!(catalog::image_job_queued(id).unwrap());
        assert_eq!(second::linked(id).unwrap().link().and_then(|link| link.photo), Some(true));
        assert_eq!(
            pin(&["photo", &named, "first"], None).await.1,
            [format!("{id}: cut out from the first source's photo; rendered when the image is next asked for")]
        );
        assert_eq!(
            pin(&["photo", &named, "auto"], None).await.1,
            [format!("{id}: the rules choose the photo again; rendered when the image is next asked for")]
        );
        assert_eq!(second::linked(id).unwrap().link().and_then(|link| link.photo), None);

        // A pinned cut-out stays: the choice counts once it is unpinned
        pin(&["file", &named], Some(cutout())).await.0.unwrap();
        assert_eq!(
            pin(&["photo", &named, "second"], None).await.1,
            [
                format!("{id}: its cut-out is pinned, so the choice counts only once it is unpinned"),
                format!("{id}: cut out from the second source's photo; rendered when the image is next asked for")
            ]
        );
        assert!(!catalog::image_job_queued(id).unwrap());

        assert_eq!(failure(&pin(&["photo", &named, "both"], None).await), Some("Say first, second or auto"));
        assert_eq!(failure(&pin(&["photo", &named], None).await), Some("Say first, second or auto"));
        let none = pin(&["photo", &unlinked.to_string(), "second"], None).await;
        assert_eq!(failure(&none), Some(format!("{unlinked}: no page at the second source is linked, so there is no choice to make").as_str()));
    });
}

#[test]
fn a_command_that_is_none_is_answered_with_the_usage_and_ids_are_whole_numbers_above_0() {
    rt::run(async {
        let _db = fresh();
        for unknown in [&[][..], &["pinned"], &["Second", "1"], &["help"]] {
            let (code, said) = pin(unknown, None).await;
            assert_eq!((code.unwrap(), said), (2, vec![USAGE.to_owned()]), "{unknown:?}");
        }
        for wrong in [
            &["second"][..],
            &["second", "0"],
            &["second", "1.5"],
            &["second", "abc"],
            &["unpin", "-1"],
            &["unpin", "3", ""],
            &["file"],
            &["photo"],
            &["file", "x"],
        ] {
            let done = pin(wrong, Some(cutout())).await;
            assert_eq!((failure(&done), done.1.len()), (Some("Give one or more perfume ids"), 0), "{wrong:?}");
        }
        // `Number` reads them: "0x10" is 16, " 7 " is 7
        assert_eq!(pin(&["unpin", "0x10", " 7 ", "1e2"], None).await.1, ["16: was not pinned", "7: was not pinned", "100: was not pinned"]);
    });
}
