//! What changed in the catalogue since a client last looked (API 3.0, `GET /api/changes`).
//!
//! No TypeScript stands behind this module: it is new with API 3.0.
//!
//! A client that keeps perfumes' records asks here which of them to fetch again. The
//! answer comes from one small table, `changes`: a row per perfume and kind of change,
//! numbered as the changes happen (`seq`). A later change of the same kind takes the place
//! of the earlier one, under a new number, so the table never holds more than three rows a
//! perfume and a client that reads it to its end has heard of every change once.
//!
//! The table is filled by SQLite itself: triggers on the tables the records are made from,
//! created by [`init`]. Nothing that writes those tables knows of this module, and nothing
//! can forget to say what it changed: whoever writes the tables (this service, the one
//! before it on the same file, a person with a console) writes the changes with them, in
//! the same transaction. A trigger fires only when what a record shows is different after
//! the statement, so a listing that is read again and says what it said before costs one
//! comparison per watched column and writes nothing.
//!
//! The three kinds:
//!
//! - `record`: the name, the house, the variant, the year or the gender changed. (A
//!   perfume new to the catalogue is no change: nobody holds its record yet. Ratings and
//!   votes move all the time and are no change either.)
//! - `picture`: a cut-out was stored, rendered again, pinned, unpinned or removed, its box
//!   or proportions were recorded, or the first source began or ceased to have a photo.
//! - `details`: a page's data was stored and says something else than before: the notes,
//!   the accords, the similar perfumes, the description, the perfumers and the like.
//!   Ratings and counts alone are no change.

use std::collections::HashMap;

use serde::Serialize;
use serde::ser::{SerializeSeq, Serializer};

use crate::catalog::catalog::raw_db;
use crate::catalog::cutout::IMAGE_SIZES;
use crate::errors::Result;

/// What can change of a perfume, in the order an answer names them.
pub const KINDS: [&str; 3] = ["record", "picture", "details"];

/// How many changes an answer lists when the client names no limit.
pub const DEFAULT_LIMIT: usize = 200;

/// The most changes one answer lists.
pub const MAX_LIMIT: usize = 500;

/// The kinds of change one perfume had, written as the list of their names
/// (`["record","details"]`), in the order of [`KINDS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Kinds(u8);

impl Kinds {
    /// The kinds named, for a test or a caller that knows them.
    ///
    /// # Panics
    /// When a name is none of [`KINDS`].
    pub fn of(names: &[&str]) -> Self {
        let mut kinds = Self::default();
        for name in names {
            assert!(kinds.add(name), "{name:?} is no kind of change");
        }
        kinds
    }

    /// The single-bit mask for a known kind name, or `0` for an unknown kind.
    fn bit(name: &str) -> u8 {
        match name {
            "record" => 1 << 0,
            "picture" => 1 << 1,
            "details" => 1 << 2,
            _ => 0,
        }
    }

    /// With the kind `name`; `false` when it is none this release knows.
    fn add(&mut self, name: &str) -> bool {
        let mask = Self::bit(name);
        if mask != 0 {
            self.0 |= mask;
            true
        } else {
            false
        }
    }

    /// The names of the kinds, in the order of [`KINDS`].
    pub fn names(self) -> impl Iterator<Item = &'static str> {
        KINDS.iter().enumerate().filter(move |(at, _)| self.0 & (1 << at) != 0).map(|(_, kind)| *kind)
    }
}

impl Serialize for Kinds {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut list = serializer.serialize_seq(Some(self.0.count_ones() as usize))?;
        for name in self.names() {
            list.serialize_element(name)?;
        }
        list.end()
    }
}

/// One perfume that changed: in which ways, and the number of its latest change among
/// those listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Change {
    pub id: i64,
    pub kinds: Kinds,
    pub seq: i64,
}

/// A stretch of the changes: the `data` of `GET /api/changes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Changes {
    /// The perfumes that changed, the one that changed longest ago first, each once
    pub changes: Vec<Change>,
    /// Where this answer ends: `since` of the next question
    pub cursor: i64,
    /// Whether there are more changes after `cursor` already: ask again at once
    pub more: bool,
    /// The cursor asked from is one this catalogue has not given out (it is further than
    /// the catalogue has come: the cursor of another database, or of this one before it
    /// was put back from a copy). What the client holds may be out of date in ways no
    /// list of changes can say: it should fetch all of it again, and go on from `cursor`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub reset: bool,
}

/// The trigger that notes a change of `kind` for the perfume `id` (an expression of the
/// trigger's row) after or before `event`, when `condition` holds.
///
/// The body deletes the row of the same perfume and kind and writes a new one. It is not
/// written as `INSERT OR REPLACE`: a statement's own `OR IGNORE` or `OR REPLACE` takes the
/// place of that of every statement in the triggers it fires, and the change of an
/// `INSERT OR IGNORE` would then be dropped without a word.
fn trigger(name: &str, event: &str, condition: &str, kind: &str, id: &str) -> (String, String) {
    let name = format!("changes_{name}");
    let sql = format!(
        "CREATE TRIGGER {name} {event}\nWHEN {condition}\nBEGIN\n  DELETE FROM changes WHERE id = {id} AND kind = '{kind}';\n  INSERT INTO changes (id, kind, at) VALUES ({id}, '{kind}', datetime('now'));\nEND"
    );
    (name, sql)
}

/// What a stored record of the second source shows: everything but its rating and votes
/// (which move all the time), an empty record being the same as none.
fn shown_of_second(data: &str) -> String {
    format!("CASE WHEN json_valid({data}) THEN json_remove({data}, '$.rating', '$.votes', '$.empty') ELSE {data} END")
}

/// Every trigger of this module: its name and the statement that creates it.
fn triggers() -> Vec<(String, String)> {
    let small = IMAGE_SIZES.small;
    // The perfume a stored page of the first source belongs to, by the page's address
    // ("https://.../Perfumes/Creed/aventus" is the page of the entry with the path "Creed/aventus")
    let path_of_page = "substr(NEW.url, instr(NEW.url, '/Perfumes/') + 10)";
    let same_page = [
        "name",
        "brand",
        "year",
        "concentration",
        "gender",
        "description",
        "notes_top",
        "notes_heart",
        "notes_base",
        "accords",
        "perfumer",
        "production_status",
        "similar_fragrances",
    ]
    .map(|column| format!("{column} IS NEW.{column}"))
    .join(" AND ");
    vec![
        trigger(
            "record",
            "AFTER UPDATE OF name, brand, variant, year, gender ON catalog",
            "OLD.name IS NOT NEW.name OR OLD.brand IS NOT NEW.brand OR COALESCE(OLD.variant, '') IS NOT COALESCE(NEW.variant, '')
  OR COALESCE(OLD.year, 0) IS NOT COALESCE(NEW.year, 0) OR COALESCE(OLD.gender, '') IS NOT COALESCE(NEW.gender, '')",
            "record",
            "NEW.id",
        ),
        // A photo where there was none, or none where there was one: the picture's state
        trigger(
            "picture_photo",
            "AFTER UPDATE OF image ON catalog",
            "(COALESCE(OLD.image, '') = '') IS NOT (COALESCE(NEW.image, '') = '')",
            "picture",
            "NEW.id",
        ),
        // The small cut-out is the one a record's state goes by (`has_final_image`). Before
        // the row is written, so that the row it takes the place of can still be looked at
        trigger(
            "picture_stored",
            "BEFORE INSERT ON image_cache_v4",
            &format!("NEW.width = {small} AND NOT EXISTS (SELECT 1 FROM image_cache_v4 WHERE id = NEW.id AND width = NEW.width AND data IS NEW.data)"),
            "picture",
            "NEW.id",
        ),
        trigger("picture_removed", "AFTER DELETE ON image_cache_v4", &format!("OLD.width = {small}"), "picture", "OLD.id"),
        trigger("picture_rendered", "AFTER INSERT ON image_meta", "1", "picture", "NEW.id"),
        trigger(
            "picture_rendered_again",
            "AFTER UPDATE OF bounds, rendered_at, aspect, pinned ON image_meta",
            "OLD.bounds IS NOT NEW.bounds OR OLD.rendered_at IS NOT NEW.rendered_at OR OLD.aspect IS NOT NEW.aspect OR OLD.pinned IS NOT NEW.pinned",
            "picture",
            "NEW.id",
        ),
        trigger("picture_forgotten", "AFTER DELETE ON image_meta", "1", "picture", "OLD.id"),
        trigger(
            "details_similar",
            "AFTER UPDATE OF similar, notes_estimated ON catalog",
            "OLD.similar IS NOT NEW.similar OR COALESCE(OLD.notes_estimated, 0) IS NOT COALESCE(NEW.notes_estimated, 0)",
            "details",
            "NEW.id",
        ),
        // A page of the first source is stored in place of the one stored before
        // (`INSERT OR REPLACE`): before it is, the two can be laid side by side
        trigger(
            "details_page",
            "BEFORE INSERT ON perfumes",
            &format!(
                "instr(NEW.url, '/Perfumes/') > 0 AND EXISTS (SELECT 1 FROM catalog WHERE path = {path_of_page})
  AND NOT EXISTS (SELECT 1 FROM perfumes WHERE url = NEW.url AND {same_page})"
            ),
            "details",
            &format!("(SELECT id FROM catalog WHERE path = {path_of_page})"),
        ),
        trigger(
            "details_second",
            "BEFORE INSERT ON second_detail",
            &format!(
                "({}) IS NOT COALESCE((SELECT {} FROM second_detail WHERE id = NEW.id), '{{\"accords\":[],\"perfumers\":[]}}')",
                shown_of_second("NEW.data"),
                shown_of_second("data")
            ),
            "details",
            "NEW.id",
        ),
    ]
}

/// Create the table of changes and the triggers that fill it, and bring the triggers of an
/// earlier release up to date. Call after `catalog::init_catalog` (the triggers stand on
/// its tables). Nothing is written when everything is as it should be.
///
/// The table and the triggers are in the database file, so a release from before this
/// module runs on the file as before: it never reads `changes`, and what it writes is
/// noted there by the triggers all the same.
pub fn init() -> Result<()> {
    let db = raw_db();
    // AUTOINCREMENT: a number is never given out twice, also not the one of the last row
    // when that row has been replaced
    if !db.exists("SELECT 1 FROM sqlite_master WHERE type = 'index' AND name = 'changes_of'", [])? {
        db.exec(
            "CREATE TABLE IF NOT EXISTS changes (seq INTEGER PRIMARY KEY AUTOINCREMENT, id INTEGER NOT NULL, kind TEXT NOT NULL, at TEXT NOT NULL);
             CREATE UNIQUE INDEX IF NOT EXISTS changes_of ON changes (id, kind);",
        )?;
    }
    let wanted = triggers();
    let stored: HashMap<String, String> = db
        .all("SELECT name, sql FROM sqlite_master WHERE type = 'trigger' AND name LIKE 'changes!_%' ESCAPE '!'", [], |row| Ok((row.get(0)?, row.get(1)?)))?
        .into_iter()
        .collect();
    if stored.len() == wanted.len() && wanted.iter().all(|(name, sql)| stored.get(name) == Some(sql)) {
        return Ok(());
    }
    db.transaction(|| {
        for name in stored.keys() {
            db.exec(&format!("DROP TRIGGER IF EXISTS {name}"))?;
        }
        for (_, sql) in &wanted {
            db.exec(sql)?;
        }
        Ok(())
    })
}

/// Where the changes have come to: the number of the latest one, 0 when there was none.
pub fn cursor() -> Result<i64> {
    Ok(raw_db().get("SELECT MAX(seq) FROM changes", [], |row| row.get::<_, Option<i64>>(0))?.flatten().unwrap_or(0))
}

/// The changes after `since`, at most `limit` perfumes of them, the one that changed
/// longest ago first.
///
/// Without `since` nothing is listed and the cursor is the present: where a client begins
/// that has just fetched what it holds. `since` 0 lists every change there is a row for. A
/// `since` beyond the present is answered with `reset` ([`Changes::reset`]).
///
/// A perfume with several kinds of change in the stretch is one entry, with the number of
/// the latest of them. The stretch ends before the perfume that would be one too many, so
/// a perfume whose changes lie apart may be named in two answers that follow each other,
/// and never be left out of both.
pub fn since(since: Option<i64>, limit: usize) -> Result<Changes> {
    let present = cursor()?;
    let Some(since) = since else {
        return Ok(Changes { changes: Vec::new(), cursor: present, more: false, reset: false });
    };
    if since > present {
        return Ok(Changes { changes: Vec::new(), cursor: present, more: false, reset: true });
    }
    let limit = limit.clamp(1, MAX_LIMIT);
    // A perfume has at most one row a kind: this many rows hold more perfumes than `limit`
    let most = i64::try_from(limit * KINDS.len() + 1).unwrap_or(i64::MAX);
    let rows: Vec<(i64, i64, u8)> = raw_db().all("SELECT seq, id, kind FROM changes WHERE seq > ?1 ORDER BY seq LIMIT ?2", (since.max(0), most), |row| {
        let bit = row.get_ref(2)?.as_str().map(Kinds::bit).unwrap_or(0);
        Ok((row.get(0)?, row.get(1)?, bit))
    })?;
    // Whether there may be rows after these
    let mut more = i64::try_from(rows.len()).is_ok_and(|read| read == most);
    let mut changes: Vec<Change> = Vec::with_capacity(limit.min(rows.len()));
    let mut place: HashMap<i64, usize> = HashMap::with_capacity(limit.min(rows.len()));
    let mut cursor = since.max(0);
    for (seq, id, kind_bit) in rows {
        let at = match place.get(&id) {
            Some(at) => *at,
            None if changes.len() == limit => {
                more = true;
                break;
            }
            None => {
                place.insert(id, changes.len());
                changes.push(Change { id, kinds: Kinds::default(), seq });
                changes.len() - 1
            }
        };
        // A kind of a later release is passed over, and its number with it
        if let Some(change) = changes.get_mut(at)
            && kind_bit != 0
        {
            change.kinds.0 |= kind_bit;
            change.seq = seq;
        }
        cursor = seq;
    }
    changes.retain(|change| change.kinds != Kinds::default());
    changes.sort_unstable_by_key(|change| change.seq);
    Ok(Changes { changes, cursor, more, reset: false })
}

#[cfg(test)]
#[path = "changes_test.rs"]
mod tests;
