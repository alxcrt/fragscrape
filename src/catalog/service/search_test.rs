use futures::future::join_all;
use serde_json::json;

use super::super::details::kit::*;
use super::super::{ImageStatus, to_item};
use super::*;
use crate::catalog::source::ListingItem;
use crate::clock;
use crate::config::{self, Config};

fn names(ranked: &[Ranked]) -> Vec<&str> {
    ranked.iter().map(|ranked| ranked.row.name.as_str()).collect()
}

fn brands(ranked: &[Ranked]) -> Vec<&str> {
    ranked.iter().map(|ranked| ranked.row.brand.as_str()).collect()
}

fn ids(ranked: &[Ranked]) -> Vec<i64> {
    ranked.iter().map(|ranked| ranked.row.id).collect()
}

// ---------- the Jest tests of tests/catalog/service.test.ts ----------

mod pacing_of_live_lookups {
    use super::*;

    #[test]
    fn keeps_a_scanned_shelf_inside_the_per_minute_budget() {
        rt::run_paused(async {
            set_up_as_jest();
            let key = search_key('s');
            let calls = serves(move |url| {
                if url.contains("algolia.net") {
                    page_response(200, r#"{"results":[{"hits":[]}]}"#)
                } else if url.contains("/search/") {
                    page_response(200, format!("<script>let k = \"{key}\"; window.fragranticaRuntime = {{\"algoliaAppId\":\"FGVI612DFZ\"}};</script>"))
                } else {
                    page_response(200, "<html></html>")
                }
            });
            let texts: Vec<String> = (0..20).map(|i| format!("Maison Inconnue Flacon Mystere{i} Extrait Rare{i} eau de parfum 100ml")).collect();
            let results = join_all(texts.iter().map(|text| r#match(text, 5))).await;
            assert_eq!(results.len(), 20);
            assert!(results.iter().all(Result::is_ok));
            let to = |part: &str| calls.borrow().iter().filter(|url| url.contains(part)).count();
            // The first source: its per-minute budget. The name search: one key read, one question per text at most
            assert!(to("s_perfumes_x.php") > 0);
            assert!(to("s_perfumes_x.php") <= 12);
            assert_eq!(to("/search/"), 1);
            assert!(to("algolia.net") <= 20);
            assert_eq!(calls.borrow().len(), to("s_perfumes_x.php") + to("/search/") + to("algolia.net"));
        });
    }

    #[test]
    fn answers_from_the_catalog_at_once_while_the_source_refuses_without_asking_again() {
        rt::run_paused(async {
            set_up_as_jest();
            let calls = serves(|_| page_response(403, "bot check"));
            let started = clock::now_ms();
            assert_eq!(r#match("Completely Unknown Thing eau de toilette", 5).await.unwrap(), []);
            assert_eq!(autocomplete("unknownthing", 8, None).await.unwrap(), []);
            assert_eq!(r#match("Another Unknown Bottle", 5).await.unwrap(), []);
            // One refusal from each source (the name search's key page, the first source's search), then neither is asked
            assert_eq!(calls.borrow().len(), 2);
            assert!(clock::now_ms() - started < 1000);
        });
    }
}

mod perfumes_found_through_the_second_sources_search {
    use super::*;

    mod while_typing {
        use super::*;

        #[test]
        fn a_typo_still_finds_the_perfume_at_once_and_without_a_request_to_the_first_source() {
            rt::run_paused(async {
                let sources = sources();
                sources.answers("vantextasy", vec![hit(63049, "Vanextasy", "Maison Tahité – Officine Creative Profumi", Some(2020))]);
                let Suggestions { ranked, complete } = suggest("vantextasy", 8, None).await.unwrap();
                assert_eq!(names(&ranked), ["Vanextasy"]);
                assert!(complete);
                assert_eq!(sources.asked(), Asked::of(&[], &["vantextasy"]));
                // A full entry: an id, the year and wearer the search gave, and the second source's photo on its way
                let item = to_item(&ranked[0].row, BASE).unwrap();
                assert_eq!(
                    (item.name.as_str(), item.brand.as_str(), item.year, item.gender.as_deref(), item.image_status),
                    ("Vanextasy", "Maison Tahité – Officine Creative Profumi", Some(2020), Some("unisex"), ImageStatus::Pending)
                );
                assert!(item.image.as_deref().unwrap().contains(&format!("/images/{}.webp", item.id)));
                assert_eq!(linked_to(item.id), Some((63049, "/perfume/Maison-Tahite-Officine-Creative-Profumi/Vanextasy-63049.html".to_owned())));
                // Typed again: the catalog answers, nothing is asked anywhere
                assert_eq!(ids(&autocomplete("vantextasy", 8, None).await.unwrap()), [item.id]);
                assert_eq!(sources.asked(), Asked::of(&[], &["vantextasy"]));
            });
        }

        #[test]
        fn offers_what_the_search_answers_for_a_typo_in_a_half_typed_word_which_the_scoring_here_does_not_see() {
            rt::run_paused(async {
                let sources = sources();
                sources.answers(
                    "zantex",
                    vec![
                        hit(311, "Zanextasy", "Maison Demi", Some(2020)),
                        hit(312, "Zanthe", "Other", None),
                        hit(313, "Zany", "Third", None),
                        hit(314, "Zanzibar Nights", "Fourth", None),
                        hit(315, "Zan", "Fifth", None),
                    ],
                );
                let ranked = autocomplete("zantex", 8, None).await.unwrap();
                // The search's best answers, in its order; its fourth and fifth are not taken on its word alone
                assert_eq!(names(&ranked), ["Zanextasy", "Zanthe", "Zany"]);
                assert_eq!(named(&sources.db, "Zanzibar Nights").len(), 0);
                assert_eq!(sources.asked(), Asked::of(&[], &["zantex"]));
                // Typed again, from what is stored: the same list
                assert_eq!(names(&autocomplete("zantex", 8, None).await.unwrap()), ["Zanextasy", "Zanthe", "Zany"]);
                // ...and they fill the end of a list, behind what the scoring here does see
                held("maison-demi/zantex-noir", "Zantex Noir", "Maison Demi", More::default());
                assert_eq!(names(&autocomplete("zantex", 8, None).await.unwrap()), ["Zantex Noir", "Zanextasy", "Zanthe", "Zany"]);
                assert_eq!(names(&autocomplete("zantex", 2, None).await.unwrap()), ["Zantex Noir", "Zanextasy"]);
            });
        }

        #[test]
        fn shows_the_perfume_named_like_the_typed_text_before_the_houses_that_start_with_it() {
            rt::run_paused(async {
                let sources = sources();
                // "solen" shows perfumes of the house Solenne, none named like it
                for (i, name) in ["Rive", "Brise", "Dune"].into_iter().enumerate() {
                    held(&format!("solenne/{name}"), name, "Solenne", More { votes: Some(50 - i as i64), ..More::default() });
                }
                sources.answers("solen", vec![hit(301, "Solen", "Other House", None)]);
                let ranked = autocomplete("solen", 8, None).await.unwrap();
                assert_eq!((ranked[0].row.brand.as_str(), ranked[0].row.name.as_str()), ("Other House", "Solen"));
                assert_eq!(brands(&ranked[1..]), ["Solenne", "Solenne", "Solenne"]);
                assert_eq!(sources.asked(), Asked::of(&[], &["solen"]));
            });
        }

        #[test]
        fn never_spends_the_first_sources_pace_on_what_the_search_answers() {
            rt::run_paused(async {
                let sources = sources();
                // It used to ask the first source on every keystroke: twenty in ten minutes, and then nothing was found
                let typed: Vec<String> = (0..14u8).map(|i| format!("Keystroke{}x", char::from(b'a' + i))).collect();
                for (i, name) in typed.iter().enumerate() {
                    sources.answers(&name.to_lowercase(), vec![hit(400 + i as i64, name, "Typing House", None)]);
                }
                for name in &typed {
                    assert_eq!(autocomplete(&name.to_lowercase(), 8, None).await.unwrap()[0].row.name, *name);
                }
                assert_eq!(sources.asked().first, [""; 0]);
                assert_eq!(sources.asked().search.len(), 14);
            });
        }

        #[test]
        fn asks_nothing_at_all_when_the_catalog_already_answers_the_typed_text_with_a_full_list() {
            rt::run_paused(async {
                let sources = sources();
                for (i, letter) in ["a", "b", "c"].into_iter().enumerate() {
                    held(&format!("fullhouse/fullname-{i}"), &format!("Fullname {letter}"), "Fullhouse", More { votes: Some(500), ..More::default() });
                }
                assert_eq!(brands(&autocomplete("fullname", 3, None).await.unwrap()), ["Fullhouse", "Fullhouse", "Fullhouse"]);
                assert_eq!(sources.asked(), Asked::of(&[], &[]));
            });
        }

        #[test]
        fn asks_the_first_source_only_when_the_search_has_nothing() {
            rt::run_paused(async {
                let sources = sources();
                sources.lists("qwertine", card("lune-astrale/qwertine", "Qwertine", "Lune Astrale", "ff6666"));
                assert_eq!(names(&autocomplete("qwertine", 8, None).await.unwrap()), ["Qwertine"]);
                assert_eq!(sources.asked(), Asked::of(&["qwertine"], &["qwertine"]));
            });
        }

        #[test]
        fn says_when_it_could_not_look_so_that_an_empty_list_is_not_taken_for_no_such_perfume() {
            rt::run_paused(async {
                let sources = sources();
                // The search is off and the first source's share for typing is used up
                config::set(Config { second_source: false, ..Config::defaults() });
                spend(&sources.db, "first", 6, 5);
                assert_eq!(suggest("nowherium", 8, None).await.unwrap(), Suggestions { ranked: Vec::new(), complete: false });
                assert_eq!(sources.asked(), Asked::of(&[], &[]));
                // Once it can be asked again, "nothing" is an answer
                sources.db.exec("DELETE FROM upstream_requests").unwrap();
                assert_eq!(suggest("nowherium", 8, None).await.unwrap(), Suggestions { ranked: Vec::new(), complete: true });
                assert_eq!(sources.asked().first, ["nowherium"]);
            });
        }
    }

    mod a_search_answer {
        use super::*;

        #[test]
        fn for_a_perfume_the_catalog_holds_joins_that_entry_and_gives_it_its_page_at_the_second_source() {
            rt::run_paused(async {
                let sources = sources();
                let id = held("maison-w/held-amber", "Held Amber", "Maison W", More { year: Some(2019), ..More::default() });
                sources.answers("held ambr", vec![hit(501, "Held Amber", "Maison W Parfums", Some(2019))]);
                assert_eq!(ids(&autocomplete("held ambr", 8, None).await.unwrap()), [id]);
                assert_eq!(named(&sources.db, "Held Amber").len(), 1);
                assert_eq!(linked_to(id), Some((501, "/perfume/Maison-W-Parfums/Held-Amber-501.html".to_owned())));
            });
        }

        #[test]
        fn is_matched_by_the_linking_rules_another_concentration_of_the_same_year_is_another_perfume() {
            rt::run_paused(async {
                let sources = sources();
                held("maison-t/conc-edt", "Concentra", "Maison T", More { variant: Some("Eau de Toilette"), year: Some(2015), ..More::default() });
                sources.answers("concentra", vec![hit(511, "Concentra Eau de Parfum", "Maison T", Some(2018))]);
                autocomplete("concentra", 8, None).await.unwrap();
                assert_eq!(
                    rows(&sources.db, "SELECT name, variant FROM catalog WHERE brand = 'Maison T' ORDER BY id"),
                    json!([{ "name": "Concentra", "variant": "Eau de Toilette" }, { "name": "Concentra Eau de Parfum", "variant": null }])
                );
            });
        }

        #[test]
        fn gets_no_entry_of_its_own_when_namesakes_are_there_and_none_is_clearly_it() {
            rt::run_paused(async {
                let sources = sources();
                held("maison-v/twin-edp", "Twin Note", "Maison V", More { variant: Some("Eau de Parfum"), year: Some(2015), ..More::default() });
                held("maison-v/twin-edt", "Twin Note", "Maison V", More { variant: Some("Eau de Toilette"), year: Some(2015), ..More::default() });
                sources.answers("twin note", vec![hit(521, "Twin Note", "Maison V", Some(2015))]);
                autocomplete("twin note", 8, None).await.unwrap();
                assert_eq!(named(&sources.db, "Twin Note").len(), 2);
                assert_eq!(second::by_sid(521).unwrap(), None);
            });
        }

        #[test]
        fn is_the_entry_already_linked_to_that_page_whatever_that_entry_is_called_by_now() {
            rt::run_paused(async {
                let sources = sources();
                sources.answers("pinned name", vec![hit(551, "Pinned Name", "Maison P", Some(2020))]);
                let first = autocomplete("pinned name", 8, None).await.unwrap().remove(0);
                // As after joining the first source's entry, which may write the name quite differently
                sources.db.run("UPDATE catalog SET name = 'Epingle', search_text = ' maison p epingle ' WHERE id = ?", [first.row.id]).unwrap();
                autocomplete("pinned name", 8, None).await.unwrap();
                assert_eq!(named(&sources.db, "Pinned Name").len(), 0);
                assert_eq!(rows(&sources.db, "SELECT id FROM second_link WHERE sid = 551"), json!([{ "id": first.row.id }]));
            });
        }

        #[test]
        fn gets_no_entry_when_it_is_another_form_of_a_perfume_the_catalog_holds() {
            rt::run_paused(async {
                let sources = sources();
                held("maison-f/formula", "Formula", "Maison F", More { year: Some(2019), ..More::default() });
                sources.answers(
                    "formula",
                    vec![
                        hit(561, "Formula Scented Hair Mist", "Maison F", Some(2022)),
                        hit(562, "Formula Solid Perfume", "Maison F", None),
                        hit(563, "Formula Intense", "Maison F", Some(2021)),
                    ],
                );
                autocomplete("formula", 8, None).await.unwrap();
                assert_eq!(
                    rows(&sources.db, "SELECT name FROM catalog WHERE brand = 'Maison F' ORDER BY id"),
                    json!([{ "name": "Formula" }, { "name": "Formula Intense" }])
                );
            });
        }

        #[test]
        fn for_a_new_perfume_of_a_house_the_catalog_holds_is_filed_under_that_houses_name_as_held() {
            rt::run_paused(async {
                let sources = sources();
                held("ds-durga/held-one", "Held One", "D.S. & Durga", More::default());
                sources.answers("durga newcomer", vec![hit(571, "Newcomer", "DS&Durga", Some(2024))]);
                let found = autocomplete("durga newcomer", 8, None).await.unwrap().remove(0);
                assert_eq!(
                    (found.row.name.as_str(), found.row.brand.as_str(), found.row.year, found.row.path.as_deref()),
                    ("Newcomer", "D.S. & Durga", Some(2024), None)
                );
            });
        }

        #[test]
        fn is_not_taken_without_the_perfumes_number_and_page() {
            rt::run_paused(async {
                let sources = sources();
                let mut shapeless = hit(531, "Shapeless", "Maison S", None);
                shapeless["slug"] = json!("not a page");
                sources.answers("shapeless", vec![shapeless]);
                sources.lists("shapeless", "<html></html>".to_owned());
                assert_eq!(autocomplete("shapeless", 8, None).await.unwrap(), []);
                assert_eq!(named(&sources.db, "Shapeless").len(), 0);
            });
        }

        #[test]
        fn is_joined_by_the_first_sources_listing_of_the_same_perfume_when_that_arrives_later() {
            rt::run_paused(async {
                let sources = sources();
                sources.answers("brume doree", vec![hit(541, "Brume Dorée", "Maison U", Some(2022))]);
                let found = autocomplete("brume doree", 8, None).await.unwrap().remove(0);
                assert_eq!((found.row.path.as_deref(), found.row.image.as_deref()), (None, None));
                let row = catalog::upsert_items(&[ListingItem {
                    path: Some("maison-u/brume-doree".into()),
                    media_key: Some("ab5410".into()),
                    image: Some("perfumes/ab/ab5410_brume-doree-maison-u_1200.jpg".into()),
                    name: "Brume Dorée".into(),
                    brand: "Maison U".into(),
                    variant: None,
                    year: Some(2022),
                    gender: Some(Gender::Female),
                    rating: Some(7.9),
                    votes: Some(120),
                    similarity: None,
                }])
                .unwrap()
                .remove(0);
                // The same entry, now with the first source's page, photo and rating; its link to the second source stays
                assert_eq!(
                    (row.id, row.path.as_deref(), row.media_key.as_deref(), row.rating, row.votes),
                    (found.row.id, Some("maison-u/brume-doree"), Some("ab5410"), Some(7.9), Some(120))
                );
                assert_eq!(named(&sources.db, "Brume Dorée").len(), 1);
                assert_eq!(linked_to(row.id).map(|(sid, _)| sid), Some(541));
            });
        }
    }

    mod on_a_label {
        use super::*;

        #[test]
        fn the_perfume_behind_a_misread_house_is_named_by_the_search_and_the_first_source_is_not_asked() {
            rt::run_paused(async {
                let sources = sources();
                sources.answers("al anbar loren", vec![hit(601, "Loren", "Al Ambra", None), hit(602, "Lorena", "Amzan", None)]);
                let ranked = r#match("Al Anbar Loren", 5).await.unwrap();
                assert_eq!((ranked[0].row.brand.as_str(), ranked[0].row.name.as_str()), ("Al Ambra", "Loren"));
                assert!(ranked[0].score > 0.9);
                assert_eq!(sources.asked().search, ["al anbar loren"]);
                // Only what the label could mean enters the catalog: "Lorena" by another house does not
                assert_eq!(named(&sources.db, "Lorena").len(), 0);
                // Behind the answer, for when the match is opened: its page at the first source is looked for, once
                rt::settle().await;
                assert_eq!(sources.asked().first, ["loren al ambra"]);
                // Scanned again: everything comes from the catalog
                r#match("Al Anbar Loren", 5).await.unwrap();
                rt::settle().await;
                assert_eq!(sources.asked(), Asked::of(&["loren al ambra"], &["al anbar loren"]));
            });
        }

        #[test]
        fn every_perfume_of_that_name_is_offered_when_the_label_shows_no_house() {
            rt::run_paused(async {
                let sources = sources();
                sources.answers(
                    "zafira",
                    vec![hit(611, "Zafira", "Hamidi", None), hit(612, "Zafira", "Other House", None), hit(613, "Zafirah Gold", "Third", None)],
                );
                let ranked = r#match("Zafira", 5).await.unwrap();
                let mut houses = brands(&ranked);
                houses.sort_unstable();
                assert_eq!(houses, ["Hamidi", "Other House"]);
                // A name alone is a match, never one to accept without a look
                assert!(ranked[0].score > 0.55);
                assert!(ranked[0].score < 0.85);
                // ...so the first source is still asked for the text as read (and then, behind the answer, for the top match's page)
                assert_eq!(sources.asked().first[0], "zafira");
                rt::settle().await;
                let first = sources.asked().first;
                assert_eq!(first.len(), 2);
                assert!(first[1] == "zafira hamidi" || first[1] == "zafira other house", "{first:?}");
            });
        }

        #[test]
        fn the_name_search_is_not_asked_for_what_the_catalog_already_holds() {
            rt::run_paused(async {
                let sources = sources();
                held("maison-y/held", "Heldwood", "Maison Y", More::default());
                r#match("Maison Y Heldwood", 5).await.unwrap();
                assert_eq!(sources.asked(), Asked::of(&[], &[]));
            });
        }

        #[test]
        fn the_first_source_alone_still_works_when_the_name_search_is_switched_off() {
            rt::run_paused(async {
                let sources = sources();
                config::set(Config { second_source: false, ..Config::defaults() });
                sources.lists("velours noir", card("maison-x/velours-noir", "Velours Noir", "Maison X", "ee5555"));
                let ranked = r#match("Velours Noir", 5).await.unwrap();
                assert_eq!(ranked[0].row.name, "Velours Noir");
                assert_eq!(sources.asked().search, [""; 0]);
            });
        }
    }
}

// ---------- added: what no Jest test pins ----------

/// Which check kept a phrase from being asked, or that it is being asked.
fn kind(lookup: &Lookup) -> &'static str {
    match lookup {
        Lookup::TooShort => "too short",
        Lookup::Recent => "recent",
        Lookup::NoBudget => "no budget",
        Lookup::Asked(_) => "asked",
    }
}

fn asked_of(lookup: Lookup) -> rt::Promise<Result<usize>> {
    match lookup {
        Lookup::Asked(lookup) => lookup,
        other => panic!("not asked: {}", kind(&other)),
    }
}

/// The phrases being looked up just now.
fn inflight() -> Vec<String> {
    INFLIGHT.with_borrow(|inflight| inflight.keys().cloned().collect())
}

/// The lines logged since the last look about live lookups.
fn lookup_lines() -> Vec<(crate::logger::Level, String)> {
    crate::logger::captured().into_iter().filter(|(_, line)| line.starts_with("Live lookup failed")).collect()
}

mod a_live_lookup {
    use super::*;
    use crate::database;
    use crate::logger::Level;

    #[test]
    fn is_not_made_for_one_letter_for_a_phrase_asked_not_long_ago_or_while_the_source_cannot_be_asked() {
        rt::run_paused(async {
            let db = set_up();
            let asked = serves(|_| page_response(200, "<html></html>"));
            // The checks, in this order, on the phrase as the catalog writes it
            assert_eq!(kind(&live_lookup(" Î ", Urgency::Waiting).unwrap()), "too short");
            catalog::mark_queried("iris noir", 0).unwrap();
            assert_eq!(kind(&live_lookup("  ÎRIS  Noir ", Urgency::Waiting).unwrap()), "recent");
            spend(&db, "first", 6, 0);
            assert_eq!(kind(&live_lookup("velours noir", Urgency::Background).unwrap()), "no budget");
            assert_eq!(kind(&live_lookup("iris noir", Urgency::Background).unwrap()), "recent");
            assert_eq!(kind(&live_lookup("i", Urgency::Background).unwrap()), "too short");
            rt::settle().await;
            assert_eq!((inflight(), asked.borrow().len()), (vec![], 0));
            // The share of someone waiting is not used up
            assert_eq!(kind(&live_lookup("velours noir", Urgency::Waiting).unwrap()), "asked");
            assert_eq!(inflight(), ["velours noir"]);
            rt::settle().await;
            assert_eq!((inflight(), asked.borrow().len()), (vec![], 1));
            // What the store fails with is the answer, before anything is asked
            database::fail_when(|sql| sql.contains("FROM live_queries").then(database::busy));
            assert!(live_lookup("ambre gris", Urgency::Waiting).err().unwrap().is_database_busy());
            database::fail_never();
            assert_eq!((inflight(), asked.borrow().len()), (vec![], 1));
        });
    }

    #[test]
    fn is_made_once_for_everyone_who_asks_for_its_phrase_meanwhile_and_remembered() {
        rt::run_paused(async {
            let db = set_up();
            let gate = Gate::new();
            let passed = gate.clone();
            let asked = asks(move |_| {
                let passed = passed.passed();
                async move {
                    passed.await;
                    page_response(
                        200,
                        [
                            card("maison-x/velours-noir", "Velours Noir", "Maison X", "ee9101"),
                            card("maison-x/velours-blanc", "Velours Blanc", "Maison X", "ee9102"),
                        ]
                        .concat(),
                    )
                }
            });
            let first = asked_of(live_lookup("Velours Noir", Urgency::Waiting).unwrap());
            assert_eq!(inflight(), ["velours noir"]);
            // The same phrase, however it is written and for whomever: the lookup under way
            let second = asked_of(live_lookup(" velours  NOIR ", Urgency::Background).unwrap());
            assert!(second.same(&first));
            rt::settle().await;
            assert_eq!(asked.borrow().len(), 1);
            gate.open();
            assert_eq!((first.await, second.await), (Ok(2), Ok(2)));
            assert_eq!(inflight(), [] as [&str; 0]);
            assert_eq!(*asked.borrow(), ["https://www.parfumo.com/s_perfumes_x.php?in=1&order=&filter=velours%20noir"]);
            // What it found is in the catalog, and the phrase is not asked again for a while
            assert_eq!(named(&db, "Velours Noir").len() + named(&db, "Velours Blanc").len(), 2);
            assert_eq!(value(&rows(&db, "SELECT query, result_count FROM live_queries")).to_string(), r#"[{"query":"velours noir","result_count":2}]"#);
            assert_eq!(kind(&live_lookup("Velours Noir", Urgency::Waiting).unwrap()), "recent");
            assert_eq!(lookup_lines(), []);
        });
    }

    #[test]
    fn that_fails_finds_nothing_is_logged_and_leaves_its_phrase_to_be_asked_again() {
        rt::run_paused(async {
            let db = set_up();
            let asked = serves(|_| page_response(500, ""));
            let lookup = asked_of(live_lookup("velours noir", Urgency::Waiting).unwrap());
            assert_eq!(lookup.await, Ok(0));
            let lines = lookup_lines();
            assert_eq!(lines.len(), 1);
            assert_eq!(lines[0].0, Level::Warn);
            assert!(lines[0].1.starts_with("Live lookup failed for \"velours noir\": "), "{}", lines[0].1);
            // Under way no more, and not remembered as asked
            assert_eq!(inflight(), [] as [&str; 0]);
            assert_eq!(rows(&db, "SELECT * FROM live_queries").as_array().unwrap().len(), 0);
            assert_eq!(kind(&live_lookup("velours noir", Urgency::Waiting).unwrap()), "asked");
            rt::settle().await;
            assert_eq!((asked.borrow().len(), inflight()), (2, vec![]));
        });
    }

    #[test]
    fn whose_results_cannot_be_stored_finds_nothing_and_is_logged() {
        rt::run_paused(async {
            let db = set_up();
            serves(|_| page_response(200, card("maison-x/velours-noir", "Velours Noir", "Maison X", "ee9111")));
            let lookup = asked_of(live_lookup("velours noir", Urgency::Waiting).unwrap());
            database::fail_when(|sql| sql.starts_with("INSERT INTO catalog").then(|| crate::errors::Error::new("disk full")));
            assert_eq!(lookup.await, Ok(0));
            database::fail_never();
            assert_eq!(lookup_lines(), [(Level::Warn, "Live lookup failed for \"velours noir\": disk full".to_owned())]);
            assert_eq!((inflight(), named(&db, "Velours Noir").len()), (vec![], 0));
            assert_eq!(rows(&db, "SELECT * FROM live_queries").as_array().unwrap().len(), 0);
        });
    }

    #[test]
    fn refused_when_its_turn_comes_finds_nothing_without_a_word() {
        rt::run_paused(async {
            let db = set_up();
            let asked = serves(|_| page_response(200, "<html></html>"));
            let lookup = asked_of(live_lookup("velours noir", Urgency::Background).unwrap());
            // The background's share is used up by the time the request's turn comes
            spend(&db, "first", 6, 0);
            assert_eq!(lookup.await, Ok(0));
            assert_eq!((lookup_lines(), inflight(), asked.borrow().len()), (vec![], vec![], 0));
            assert_eq!(rows(&db, "SELECT * FROM live_queries").as_array().unwrap().len(), 0);
        });
    }
}

mod the_catalogs_own_answer {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;
    use crate::database;

    /// How often the catalog's candidates for a text are read from now on.
    fn candidate_reads() -> Rc<RefCell<usize>> {
        let count = Rc::new(RefCell::new(0));
        let seen = count.clone();
        database::fail_when(move |sql| {
            if sql.contains("catalog_fts MATCH") {
                *seen.borrow_mut() += 1;
            }
            None
        });
        count
    }

    #[test]
    fn is_ranked_again_only_once_something_was_written_to_the_store() {
        rt::run_paused(async {
            set_up();
            let id = held("maison-x/velours-noir", "Velours Noir", "Maison X", More::default());
            let reads = candidate_reads();
            let mut pool = Catalogued::new("velours noir", MatchMode::Autocomplete, 8);
            assert_eq!(names(pool.rank().unwrap()), ["Velours Noir"]);
            assert_eq!(pool.rank().unwrap(), rank_local("velours noir", MatchMode::Autocomplete, 8).unwrap());
            let read = *reads.borrow();
            // Nothing written since (reading writes nothing): the answer at hand is the answer
            assert!(catalog::get_by_id(id).unwrap().is_some() && !catalog::recently_queried("velours noir").unwrap());
            assert_eq!(names(pool.rank().unwrap()), ["Velours Noir"]);
            assert_eq!(*reads.borrow(), read);
            // An entry more: ranked again, and the answer is the catalog's as it stands
            held("maison-x/velours-noir-intense", "Velours Noir Intense", "Maison X", More::default());
            assert_eq!(pool.rank().unwrap().len(), 2);
            assert_eq!(*reads.borrow(), read + 1);
            let expected = rank_local("velours noir", MatchMode::Autocomplete, 8).unwrap();
            let read = *reads.borrow();
            assert_eq!(pool.rank().unwrap(), expected);
            assert_eq!(*reads.borrow(), read);
            // An entry changed, where its name is not: the row at hand would be an old one
            catalog::raw_db().run("UPDATE catalog SET votes = 5000 WHERE id = ?", [id]).unwrap();
            assert_eq!(pool.rank().unwrap()[0].row.votes, Some(5000));
            assert_eq!(*reads.borrow(), read + 1);
            // Any write counts, also one that changes no entry: nothing is assumed about what it touched
            catalog::mark_queried("velours noir", 2).unwrap();
            pool.rank().unwrap();
            assert_eq!(*reads.borrow(), read + 2);
            database::fail_never();
        });
    }

    #[test]
    fn is_read_once_for_a_label_the_catalog_holds_and_the_best_match_is_warmed_as_the_catalog_has_it() {
        rt::run_paused(async {
            let sources = sources();
            let id = held("maison-x/velours-noir", "Velours Noir", "Maison X", More::default());
            let reads = candidate_reads();
            let ranked = r#match("Maison X Velours Noir", 5).await.unwrap();
            database::fail_never();
            assert_eq!((ids(&ranked), *reads.borrow()), (vec![id], 1));
            assert_eq!(sources.asked(), Asked::default());
        });
    }
}

mod suggestions {
    use super::*;

    #[test]
    fn of_a_list_of_none_are_none_and_nothing_is_asked() {
        rt::run_paused(async {
            let sources = sources();
            held("maison-x/velours-noir", "Velours Noir", "Maison X", More::default());
            assert_eq!(suggest("velours noir intense", 0, None).await.unwrap(), Suggestions { ranked: vec![], complete: true });
            assert_eq!(autocomplete("vel", 0, Some("Maison X")).await.unwrap(), []);
            assert_eq!(sources.asked(), Asked::default());
        });
    }
}

mod the_phrases_a_label_is_looked_up_by {
    use super::*;

    fn queue(text: &str) -> Vec<String> {
        attempts_for(text).1
    }

    #[test]
    fn are_the_text_its_first_pair_of_words_and_its_longest_word_each_once() {
        // (Words no list of the catalog's knows: each counts as a word of a name)
        assert_eq!(
            attempts_for("Zorval Quentix Brimo Aldexa"),
            ("zorval quentix brimo aldexa".to_owned(), vec!["zorval quentix brimo aldexa".to_owned(), "zorval quentix".to_owned(), "quentix".to_owned()])
        );
        // One word is all three; a word of three letters is looked up as the text it is
        assert_eq!(queue("Zorval"), ["zorval"]);
        assert_eq!(queue("Zor"), ["zor"]);
        assert_eq!(queue("Zor Quentix"), ["zor quentix", "quentix"]);
        // Of words equally long, the earlier
        assert_eq!(queue("abcd efgh"), ["abcd efgh", "abcd"]);
        assert_eq!(queue("abc def"), ["abc def"]);
        // Nothing to look up
        assert_eq!(attempts_for(""), (String::new(), vec![]));
        assert_eq!(attempts_for("  "), (String::new(), vec![]));
    }

    #[test]
    fn are_four_at_the_most_with_eight_words_of_a_long_text() {
        let text = "zorval quentix brimo aldexa fenwick jorund kestrelle mivando obrecht";
        let (phrase, queue) = attempts_for(text);
        assert_eq!(phrase, text);
        assert_eq!(queue, [text, "zorval quentix brimo aldexa fenwick jorund kestrelle mivando", "zorval quentix", "kestrelle"]);
    }

    #[test]
    fn the_longest_word_is_the_first_of_the_longest_by_javascripts_count() {
        let words = |words: &[&str]| words.iter().map(|word| (*word).to_owned()).collect::<Vec<_>>();
        assert_eq!(longest(&words(&["ab", "abcd", "wxyz", "a"])), Some("abcd"));
        assert_eq!(longest(&words(&[])), None);
        // Two letters outside the basic plane count four
        assert_eq!(longest(&words(&["abc", "𝒳𝒳", "abcd"])), Some("𝒳𝒳"));
    }
}
