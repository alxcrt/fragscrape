//! The Jest tests of tests/catalog/pinned.test.ts, and the TypeScript's answers to more
//! pictures (tools/golden/pinned.cjs).
//!
//! The pictures the Jest tests draw with sharp are the files that script wrote with the
//! same calls (tests/golden/pinned/files/).
//!
//! Two of the four Jest tests go on to ask the service (`imageStored`, `image`,
//! `drainImages`), which is ported after this module. Here they stop where the service
//! begins, each with a note of what it asks next: the service's tests take them up from
//! there, with `net::stand_in` for the network and `image_worker_client::stand_in` for the
//! model ("no model in tests").

use rusqlite::params;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::*;
use crate::catalog::source::ListingItem;
use crate::database::{self, Db};
use crate::pixels::{Image, decode, metadata, psnr, ssim};
use std::rc::Rc;

const W: usize = 200;
const H: usize = 300;

fn golden(name: &str) -> Vec<u8> {
    let path = format!("{}/tests/golden/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|err| panic!("{path}: {err}"))
}

/// A bottle-shaped block on nothing, 200 x 300; `opaque` is the alpha its solid pixels
/// carry: 254 as a PNG, 255 as a lossless WebP.
fn cutout(opaque: u8) -> Vec<u8> {
    golden(match opaque {
        254 => "pinned/files/jest-cutout-254.png",
        _ => "pinned/files/jest-cutout-255.webp",
    })
}

fn fresh() -> Rc<Db> {
    let db = database::initialize_in_memory();
    catalog::init_catalog().expect("the catalog's tables");
    db
}

fn perfume(name: &str) -> i64 {
    let n = catalog::count().expect("a count") + 1;
    catalog::upsert_item(&ListingItem {
        path: Some(format!("Pinned/{name}")),
        media_key: Some(format!("pin{n:03}")),
        image: Some(format!("perfumes/pi/pin{n:03}_{}-pinned_1200.jpg", name.to_lowercase())),
        name: name.to_owned(),
        brand: "Pinned".to_owned(),
        year: Some(2020),
        rating: Some(8.0),
        votes: Some(10),
        ..ListingItem::default()
    })
    .expect("a perfume")
}

/// `model`, `pinned` and `source` of the perfume's cut-out, as the table holds them.
fn model(db: &Db, id: i64) -> (String, Option<String>, Option<String>) {
    db.get("SELECT model, pinned, source FROM image_meta WHERE id = ?", [id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .expect("a row")
        .expect("a cut-out")
}

fn queued(id: i64) -> bool {
    catalog::image_job_queued(id).expect("the queue")
}

mod a_cut_out_put_in_by_hand {
    use super::*;

    #[test]
    fn is_stored_in_the_three_sizes_like_any_other_fully_opaque_where_the_picture_is_solid() {
        rt::run(async {
            let db = fresh();
            let id = perfume("Stored");
            catalog::enqueue_image_job(id, 1).unwrap();
            let pinned = pin_cutout(id, cutout(254), "second-cutout", Some(PhotoSource::Second)).await.unwrap();
            assert_eq!((pinned.id, pinned.width, pinned.height), (id, W, H));
            assert_eq!((pinned.bounds, pinned.aspect), (ImageBounds { x: 0.25, y: 0.1, w: 0.5, h: 0.8 }, Some(0.417)));
            // Fitted into 240 px; never enlarged for the two larger sizes
            for (width, w, h) in [(240, 160, 240), (720, W, H), (1440, W, H)] {
                let stored = catalog::get_image(id, width).unwrap().expect("a stored size");
                assert_eq!(stored.content_type, "image/webp");
                let picture = decode(&stored.data).expect("a picture");
                assert_eq!((picture.width, picture.height, picture.channels), (w, h, 4));
                // 254 in the picture is solid in the cut-out; outside the bottle nothing
                assert_eq!(picture.data[((h >> 1) * w + (w >> 1)) * 4 + 3], 255);
                assert_eq!(picture.data[((h >> 1) * w + (w >> 4)) * 4 + 3], 0);
            }
            assert_eq!(model(&db, id), ("pinned".to_owned(), Some("second-cutout".to_owned()), Some("second".to_owned())));
            assert!(!queued(id));
            assert!(catalog::pinned_images().unwrap().iter().any(|row| row.id == id));
        });
    }

    #[test]
    fn is_refused_when_it_is_a_photo_has_its_background_shows_nothing_or_names_no_perfume() {
        rt::run(async {
            let _db = fresh();
            let id = perfume("Refused");
            let refusal = |pinned: Result<Pinned>| pinned.expect_err("a refusal").message().to_owned();
            let photo = golden("pinned/files/jest-photo.jpg");
            assert!(refusal(pin_cutout(id, photo, "file", None).await).contains("no transparency"));
            let opaque = golden("pinned/files/jest-opaque.png");
            assert!(refusal(pin_cutout(id, opaque, "file", None).await).contains("background was not removed"));
            let empty = golden("pinned/files/jest-empty.png");
            assert!(refusal(pin_cutout(id, empty, "file", None).await).contains("no product"));
            assert!(refusal(pin_cutout(987654, cutout(254), "file", None).await).contains("No perfume"));
            assert!(refusal(pin_cutout(id, cutout(254), " ", None).await).contains("origin"));
            assert_eq!(catalog::get_image(id, 240).unwrap(), None);
            assert_eq!(catalog::get_image_meta(id).unwrap(), None);
        });
    }

    #[test]
    fn is_left_alone_by_the_pipeline_no_other_recipe_and_no_photo_choice_renders_it_again() {
        rt::run(async {
            let db = fresh();
            let id = perfume("Kept");
            pin_cutout(id, cutout(255), "file", None).await.unwrap();
            // A cut-out of the pipeline's own with this record would be made again twice over: its
            // "model" is not the current recipe, and the other source's photo has been chosen since
            db.run("INSERT INTO second_link (id, sid, path, photo) VALUES (?, 4242, ?, 1)", params![id, "/perfume/Pinned/Kept-4242.html"]).unwrap();
            // What the pipeline reads to leave it alone (service.ts, `outdated`): it is pinned
            let meta = catalog::get_image_meta(id).unwrap().expect("a cut-out");
            assert_eq!((meta.pinned.as_deref(), meta.model.as_deref(), meta.source), (Some("file"), Some("pinned"), None));
            assert!(catalog::has_final_image(id, 240).unwrap());
            assert!(!queued(id));
            // From here the Jest test asks the service, with the network answering "no network
            // in this test" and every request written down:
            //   service.imageStored(id, 'small') is true
            //   service.image(id, 'xl') is { final: true, body: the stored 1440 px file }, and nothing is queued
            //   a job left over from before the pin (enqueueImageJob(id, 2)) is dropped by
            //   service.drainImages() without a download: nothing queued, no request whose
            //   address has "4242" or "kept" in it, the stored 1440 px file as it was
        });
    }

    #[test]
    fn goes_back_to_the_pipeline_when_unpinned_served_until_its_turn_comes_then_rendered_again() {
        rt::run(async {
            let db = fresh();
            let id = perfume("Unpinned");
            assert_eq!(unpin_cutout(id), Ok(false));
            pin_cutout(id, cutout(254), "file", None).await.unwrap();
            assert_eq!(unpin_cutout(id), Ok(true));
            let (model, pinned, _) = model(&db, id);
            assert_eq!((model.as_str(), pinned), ("stale", None));
            assert_eq!(model, STALE_MODEL);
            assert!(queued(id));
            assert!(catalog::get_image(id, 240).unwrap().is_some());
            // Stored, but no longer an answer the limiter may wave through as final: the Jest
            // test asks service.imageStored(id, 'small') here, which is false
            assert_eq!(unpin_cutout(id), Ok(false));
        });
    }
}

#[derive(Deserialize)]
struct Input {
    file: String,
    origin: String,
    source: Option<String>,
    /// Another perfume than the one made for this picture: one that does not exist
    perfume: Option<i64>,
}

#[derive(Deserialize)]
struct Answer {
    width: usize,
    height: usize,
    bounds: ImageBounds,
    aspect: Option<f64>,
    bytes: Sizes<usize>,
}

#[derive(Deserialize)]
struct Meta {
    bounds: Option<ImageBounds>,
    model: Option<String>,
    source: Option<String>,
    aspect: Option<f64>,
    pinned: Option<String>,
}

#[derive(Deserialize)]
struct Stored {
    #[serde(rename = "type")]
    content_type: String,
    width: usize,
    height: usize,
    bytes: usize,
    sha256: String,
    /// sharp's file, kept where the size was resized
    file: Option<String>,
}

#[derive(Deserialize)]
struct Output {
    pinned: Option<Answer>,
    error: Option<String>,
    meta: Option<Meta>,
    queued: bool,
    stored: Sizes<Option<Stored>>,
}

#[derive(Deserialize)]
struct Case {
    input: Input,
    output: Output,
}

/// PSNR and SSIM of two cut-outs as they show: on white, and by their transparency. The worse counts.
fn closeness(ours: &Image, theirs: &Image) -> (f64, f64) {
    let measure = |a: &Image, b: &Image| (psnr(&a.data, &b.data), ssim(&a.data, &b.data, a.width, a.height, a.channels));
    let alpha = |image: &Image| Image::from_raw(image.width, image.height, 1, image.alpha()).expect("a picture");
    let (shown, mask) = (measure(&ours.clone().flatten([255, 255, 255]), &theirs.clone().flatten([255, 255, 255])), measure(&alpha(ours), &alpha(theirs)));
    (shown.0.min(mask.0), shown.1.min(mask.1))
}

/// Every picture is pinned or refused as the TypeScript pins or refuses it, and the database
/// holds the same afterwards. A stored size that needed no resizing is the file sharp
/// wrote; one that did is the same size, about the same bytes, and close to sharp's pixels
/// (another resampler than libvips's).
#[test]
fn pins_or_refuses_every_golden_picture_as_the_typescript_does() {
    rt::run(async {
        let cases: Vec<Case> = serde_json::from_str(include_str!("../../tests/golden/pinned/pin.json")).expect("the golden file");
        assert_eq!(cases.len(), 30);
        let _db = fresh();
        let (mut refused, mut same, mut close) = (0, 0, 0);
        for (n, Case { input, output }) in cases.iter().enumerate() {
            let what = format!("{} from {:?}", input.file, input.origin);
            let id = perfume(&format!("Golden {}", n + 1));
            // A job from before, which pinning takes off the queue
            catalog::enqueue_image_job(id, 1).unwrap();
            let source = input.source.as_deref().map(|source| if source == "second" { PhotoSource::Second } else { PhotoSource::First });
            let pinned = pin_cutout(input.perfume.unwrap_or(id), golden(&input.file), &input.origin, source).await;
            match (&pinned, &output.pinned, &output.error) {
                (Err(err), None, Some(error)) => {
                    assert_eq!(err.message(), error, "{what}");
                    refused += 1;
                }
                (Ok(ours), Some(theirs), None) => {
                    assert_eq!(
                        (ours.id, ours.width, ours.height, ours.bounds, ours.aspect),
                        (id, theirs.width, theirs.height, theirs.bounds, theirs.aspect),
                        "{what}"
                    );
                }
                _ => panic!("{what}: {pinned:?}, the TypeScript {:?}", output.error),
            }
            let meta = catalog::get_image_meta(id).unwrap();
            assert_eq!(meta.is_some(), output.meta.is_some(), "{what}");
            if let (Some(ours), Some(theirs)) = (meta, &output.meta) {
                assert_eq!(
                    (ours.bounds, ours.model, ours.source, ours.aspect, ours.pinned),
                    (theirs.bounds, theirs.model.clone(), theirs.source.clone(), theirs.aspect, theirs.pinned.clone()),
                    "{what}"
                );
            }
            assert_eq!(queued(id), output.queued, "{what}");
            for (size, theirs) in output.stored.iter() {
                let what = format!("{what}, {}", size.name());
                let ours = catalog::get_image(id, size.width()).unwrap();
                let (Some(ours), Some(theirs)) = (&ours, theirs) else {
                    assert_eq!(ours.is_none(), theirs.is_none(), "{what}");
                    continue;
                };
                let answered = *pinned.as_ref().expect("pinned").bytes.get(size);
                assert_eq!((ours.content_type.as_str(), ours.data.len()), (theirs.content_type.as_str(), answered), "{what}");
                let meta = metadata(&ours.data).expect("a head");
                assert_eq!((meta.width, meta.height, meta.has_alpha), (theirs.width, theirs.height, true), "{what}");
                let Some(file) = &theirs.file else {
                    assert_eq!(ours.data.len(), theirs.bytes, "{what}");
                    assert_eq!(Sha256::digest(&ours.data).iter().map(|byte| format!("{byte:02x}")).collect::<String>(), theirs.sha256, "{what}");
                    assert_eq!(answered, *output.pinned.as_ref().expect("pinned").bytes.get(size), "{what}");
                    same += 1;
                    continue;
                };
                let (psnr, ssim) = closeness(&decode(&ours.data).expect("a picture"), &decode(&golden(&format!("pinned/{file}"))).expect("a picture"));
                // 45 dB and more; the largest size of the WebP is libwebp's own scaling, and sharp's pixels
                assert!(psnr >= 43.0 && ssim >= 0.993, "{what}: {psnr:.2} dB, SSIM {ssim:.5}");
                assert!(
                    ours.data.len() * 100 >= theirs.bytes * 85 && ours.data.len() * 100 <= theirs.bytes * 115,
                    "{what}: {} bytes, sharp {}",
                    ours.data.len(),
                    theirs.bytes
                );
                close += 1;
            }
        }
        assert_eq!((refused, same, close), (14, 38, 10));
    });
}

#[test]
fn says_whose_photo_a_cut_out_shows_as_the_table_holds_it() {
    assert_eq!((PhotoSource::First.name(), PhotoSource::Second.name()), ("first", "second"));
}

#[test]
fn refuses_what_is_no_picture_and_stores_nothing_of_it() {
    rt::run(async {
        let _db = fresh();
        let id = perfume("Nothing");
        assert!(pin_cutout(id, b"not a picture".to_vec(), "file", None).await.is_err());
        assert!(pin_cutout(id, Vec::new(), "file", None).await.is_err());
        assert_eq!(catalog::get_image_meta(id).unwrap(), None);
    });
}

#[test]
fn unpins_nothing_of_a_perfume_whose_cut_out_the_pipeline_made() {
    rt::run(async {
        let db = fresh();
        let id = perfume("Own");
        catalog::set_image_meta(id, None, Some("isnet+glass3"), None, None).unwrap();
        assert_eq!(unpin_cutout(id), Ok(false));
        assert_eq!(model(&db, id).0, "isnet+glass3");
        assert!(!queued(id));
    });
}
