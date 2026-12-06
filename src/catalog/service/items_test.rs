use super::*;
use crate::catalog::source::ListingItem;
use crate::config::{self, Config};
use crate::database;
use crate::rt;

fn cleaned(name: &str, year: Option<i64>) -> (&str, Option<i64>) {
    let CleanName { name, year } = clean_name(name, year);
    (name, year)
}

// ---------- cleanName ----------

#[test]
fn moves_a_trailing_year_into_year() {
    assert_eq!(cleaned("Dior Homme Intense (2011)", None), ("Dior Homme Intense", Some(2011)));
}

#[test]
fn keeps_an_existing_year_and_other_names_untouched() {
    assert_eq!(cleaned("Ombré Leather (2018)", Some(2018)), ("Ombré Leather", Some(2018)));
    assert_eq!(cleaned("Baccarat Rouge 540", Some(2015)), ("Baccarat Rouge 540", Some(2015)));
    assert_eq!(cleaned("Pornstar (Noyau Doux)", None), ("Pornstar (Noyau Doux)", None));
}

/// Not in the Jest tests: what the TypeScript's pattern makes of names at its edges, as
/// Node answered each of them.
#[test]
fn reads_the_year_only_where_the_pattern_of_the_typescript_does() {
    let split = [
        ("A(2011)", "A", 2011),
        ("A \n(2011)", "A", 2011),
        ("A\u{a0}(2011)", "A", 2011),
        ("Foo (1999) (2011)", "Foo (1999)", 2011),
        ("Foo\u{2028}(1987)", "Foo", 1987),
        ("Été (1999)", "Été", 1999),
        ("Foo\u{feff} (2011)", "Foo", 2011),
    ];
    for (name, without, year) in split {
        assert_eq!(cleaned(name, None), (without, Some(year)), "{name:?}");
        // A year the entry has stays, also a year 0
        assert_eq!(cleaned(name, Some(0)), (without, Some(0)), "{name:?}");
    }
    let whole =
        [" (2011)", "(2011)", "A\nB (2011)", "x\u{2028}y (2011)", "Foo (1899)", "Foo (2100)", "Foo (２０１１)", "Foo (2011) ", "Foo (2011)\n", "", "(201)"];
    for name in whole {
        assert_eq!(cleaned(name, None), (name, None), "{name:?}");
    }
}

// ---------- toItem image state ----------

fn listed(path: &str, name: &str, image: Option<&str>) -> ListingItem {
    ListingItem {
        path: Some(path.to_owned()),
        name: name.to_owned(),
        brand: "Creed".to_owned(),
        year: Some(2010),
        image: image.map(str::to_owned),
        ..ListingItem::default()
    }
}

#[test]
fn reports_pending_ready_and_none() {
    rt::run(async {
        config::set(Config::defaults());
        let _db = database::initialize_in_memory();
        catalog::init_catalog().unwrap();
        let with_image = catalog::upsert_item(&listed("Creed/aventus", "Aventus", Some("perfumes/66/66dd48_aventus-creed_1200.jpg"))).unwrap();
        let no_image = catalog::upsert_item(&listed("Creed/none", "Ghost", None)).unwrap();
        let item = |id: i64| to_item(&catalog::get_by_id(id).unwrap().unwrap(), "https://h").unwrap();

        let pending = item(with_image);
        assert_eq!(pending.image_status, ImageStatus::Pending);
        assert_eq!(pending.image_version, IMAGE_VERSION);
        assert_eq!(pending.image.as_deref(), Some(format!("https://h/images/{with_image}.webp?v={IMAGE_VERSION}&pending=1").as_str()));
        assert_eq!(pending.image_trimmed.as_deref(), Some(format!("https://h/images/{with_image}.webp?fit=trim&v={IMAGE_VERSION}&pending=1").as_str()));

        let none = item(no_image);
        assert_eq!(none.image_status, ImageStatus::None);
        assert_eq!(none.image, None);
        assert_eq!(none.image_trimmed, None);

        catalog::set_image(with_image, 240, "image/webp", b"x").unwrap();
        let bounds = ImageBounds { x: 0.1, y: 0.05, w: 0.8, h: 0.9 };
        catalog::set_image_meta(with_image, Some(&bounds), None, None, None).unwrap();
        let ready = item(with_image);
        assert_eq!(ready.image_status, ImageStatus::Ready);
        assert_eq!(ready.image_bounds, Some(bounds));
        let image = ready.image.as_deref().unwrap();
        assert!(!image.contains("pending"), "{image}");
        // .toMatch(/&t=\d+$/)
        let (address, t) = image.rsplit_once("&t=").unwrap();
        assert_eq!(address, format!("https://h/images/{with_image}.webp?v={IMAGE_VERSION}"));
        assert!(!t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()), "{image}");
        // .toMatch(/^\d{4}-\d{2}-\d{2}T/), and the same moment as the address's `t`
        let updated = ready.image_updated_at.as_deref().unwrap();
        assert_eq!(crate::clock::parse(updated).map(|ms| ms / 1000), t.parse().ok(), "{updated}");
        assert!(updated.ends_with(".000Z"), "{updated}");

        // What the record looks like as JSON: the keys in the order `toItem` sets them, then
        // the two of API 3.0
        assert_eq!(
            js::json(&none),
            format!(
                r#"{{"id":{no_image},"name":"Ghost","brand":"Creed","imageStatus":"none","imageVersion":{IMAGE_VERSION},"year":2010,"label":"Creed Ghost (2010)","picture":{{"status":"none","final":false,"version":{IMAGE_VERSION}}}}}"#
            )
        );
        let keys: Vec<String> = serde_json::from_str::<serde_json::Value>(&js::json(&ready)).unwrap().as_object().unwrap().keys().cloned().collect();
        assert_eq!(
            keys,
            ["id", "name", "brand", "imageStatus", "imageVersion", "year", "image", "imageTrimmed", "imageBounds", "imageUpdatedAt", "label", "picture"]
        );

        // The picture says in one place what the other keys say between them
        assert_eq!(
            pending.picture,
            Picture {
                status: ImageStatus::Pending,
                is_final: false,
                version: IMAGE_VERSION,
                url: pending.image_trimmed.clone(),
                aspect: None,
                updated_at: None
            }
        );
        assert_eq!(
            ready.picture,
            Picture {
                status: ImageStatus::Ready,
                is_final: true,
                version: t.parse().unwrap(),
                url: ready.image_trimmed.clone(),
                aspect: None,
                updated_at: ready.image_updated_at.clone(),
            }
        );
        assert!(ready.picture.url.as_deref().unwrap().ends_with(&format!("fit=trim&v={IMAGE_VERSION}&t={t}")));
        catalog::set_image_meta(with_image, Some(&bounds), None, None, Some(0.4321)).unwrap();
        let shaped = item(with_image);
        assert_eq!((shaped.image_aspect, shaped.picture.aspect), (Some(0.4321), Some(0.4321)));
    });
}

/// Not in the Jest tests: the larger sizes of an image's address.
#[test]
fn writes_the_size_into_the_address_of_a_larger_image() {
    rt::run(async {
        config::set(Config::defaults());
        let _db = database::initialize_in_memory();
        catalog::init_catalog().unwrap();
        let id = catalog::upsert_item(&listed("Creed/aventus", "Aventus", Some("perfumes/66/66dd48_aventus-creed_1200.jpg"))).unwrap();
        let row = catalog::get_by_id(id).unwrap().unwrap();
        let link = |size, status, rendered_at, trim| image_link(&row, "https://h", size, status, rendered_at, trim).unwrap();
        assert_eq!(link(ImageSize::Large, ImageStatus::Pending, None, false), format!("https://h/images/{id}.webp?size=large&v={IMAGE_VERSION}&pending=1"));
        assert_eq!(link(ImageSize::Xl, ImageStatus::Pending, None, true), format!("https://h/images/{id}.webp?fit=trim&size=xl&v={IMAGE_VERSION}&pending=1"));
        // A ready image whose record is not there has no render time to carry
        assert_eq!(link(ImageSize::Xl, ImageStatus::Ready, None, false), format!("https://h/images/{id}.webp?size=xl&v={IMAGE_VERSION}"));
        assert_eq!(
            link(ImageSize::Small, ImageStatus::Ready, Some("2026-11-28 00:54:00"), false),
            format!("https://h/images/{id}.webp?v={IMAGE_VERSION}&t=1795827240")
        );
        // No time, or the very start of time, is left out
        assert_eq!(link(ImageSize::Small, ImageStatus::Ready, Some("never"), false), format!("https://h/images/{id}.webp?v={IMAGE_VERSION}"));
        assert_eq!(link(ImageSize::Small, ImageStatus::Ready, Some("1970-01-01 00:00:00"), false), format!("https://h/images/{id}.webp?v={IMAGE_VERSION}"));
        assert_eq!(link(ImageSize::Small, ImageStatus::None, Some("2026-11-28 00:54:00"), false), format!("https://h/images/{id}.webp?v={IMAGE_VERSION}"));
    });
}

/// Not in the Jest tests (API 3.0): a perfume named in one line.
#[test]
fn names_a_perfume_in_one_line() {
    rt::run(async {
        config::set(Config::defaults());
        let _db = database::initialize_in_memory();
        catalog::init_catalog().unwrap();
        let label = |name: &str, variant: Option<&str>, year: Option<i64>| {
            let listed = ListingItem {
                path: Some(format!("Dior/{}", name.replace(' ', "-"))),
                name: name.to_owned(),
                brand: "Dior".to_owned(),
                variant: variant.map(str::to_owned),
                year,
                ..ListingItem::default()
            };
            let id = catalog::upsert_item(&listed).unwrap();
            to_item(&catalog::get_by_id(id).unwrap().unwrap(), "https://h").unwrap().label
        };
        assert_eq!(label("Sauvage", None, None), "Dior Sauvage");
        assert_eq!(label("Homme Intense", Some("Eau de Parfum"), Some(2011)), "Dior Homme Intense Eau de Parfum (2011)");
        assert_eq!(label("Fahrenheit", None, Some(1988)), "Dior Fahrenheit (1988)");
        assert_eq!(label("Eau Sauvage", Some("Parfum"), None), "Dior Eau Sauvage Parfum");
        // The year written into the name is the year, once
        assert_eq!(label("Homme (2020)", Some("Eau de Toilette"), None), "Dior Homme Eau de Toilette (2020)");
    });
}
