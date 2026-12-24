//! Paged reads of the GameBanana stores for the virtualized grids: one sort, optional
//! search, category and tag filters, and a keyset cursor that continues after the last card.

use rusqlite::types::Value;

use super::gamebanana::stored_thumbnail;
use super::items::{gb_id, string_list};
use super::tags::clean_tags_json;
use super::{StoreClient, StoreItemId, StoreKind};
use crate::GbId;
use crate::error::QueryError;

/// The order a store page is read in; ties fall back to the newest GameBanana id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum StoreSort {
    /// Most likes first.
    MostLiked,
    /// Most views first.
    MostViewed,
    /// Most recently added first.
    Newest,
}

impl StoreSort {
    fn column(self) -> &'static str {
        match self {
            StoreSort::MostLiked => "like_count",
            StoreSort::MostViewed => "view_count",
            StoreSort::Newest => "date_added",
        }
    }
}

/// Where the next page starts; valid only for the sort of the page it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct StoreCursor {
    key: i64,
    gb_id: i64,
}

/// One page request: a sort, optional filters, an optional cursor and a page size.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct StoreQuery {
    /// The order of the cards.
    pub sort: StoreSort,
    /// Text matched literally and ASCII case-insensitively against name or author;
    /// blank means no filter.
    pub search: Option<String>,
    /// The sound category to keep; ignored by the other stores.
    pub category: Option<String>,
    /// GameBanana tag matched exactly and case-sensitively against one of the card's tags;
    /// blank means no filter.
    pub tag: Option<String>,
    /// Continue after this card; `None` reads the first page.
    pub after: Option<StoreCursor>,
    /// The most cards to return.
    pub limit: u32,
    /// Keep only cards starred in this store.
    pub favorites_only: bool,
}

impl StoreQuery {
    /// The first page of `limit` cards in `sort` order, unfiltered.
    pub fn new(sort: StoreSort, limit: u32) -> Self {
        Self {
            sort,
            search: None,
            category: None,
            tag: None,
            after: None,
            limit,
            favorites_only: false,
        }
    }

    /// Keep only cards whose name or author contains `text`.
    pub fn with_search(mut self, text: impl Into<String>) -> Self {
        self.search = Some(text.into());
        self
    }

    /// Keep only sounds in `category`.
    pub fn with_category(mut self, category: impl Into<String>) -> Self {
        self.category = Some(category.into());
        self
    }

    /// Keep only cards carrying exactly `tag`.
    pub fn with_tag(mut self, tag: impl Into<String>) -> Self {
        self.tag = Some(tag.into());
        self
    }

    /// Keep only cards starred in this store when `on`.
    pub fn with_favorites_only(mut self, on: bool) -> Self {
        self.favorites_only = on;
        self
    }

    /// Continue after `cursor`, taken from a card of the same sort.
    pub fn with_after(mut self, cursor: StoreCursor) -> Self {
        self.after = Some(cursor);
        self
    }
}

/// How many of a sound pack's usable sounds the library holds, when it holds some but not all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct PackShare {
    /// The pack's sounds in the library.
    pub held: u32,
    /// The pack's usable sounds.
    pub total: u32,
}

impl PackShare {
    // A pack counts as partly held only when every library sound of it records its member and
    // its pack size; older sounds stand for the whole item, as they did before sizes were kept.
    fn of(held: i64, total: Option<i64>) -> Option<Self> {
        let (held, total) = (u32::try_from(held).ok()?, u32::try_from(total?).ok()?);
        (held > 0 && held < total).then_some(Self { held, total })
    }
}

/// The two columns `PackShare::of` reads for the item whose gb_id is `gb`, from the library
/// `table` (a crate constant): the members the library holds (import never repeats one), and
/// the pack size, NULL when any entry of it records no member.
fn share_columns(table: &str, gb: &str) -> String {
    format!(
        "(SELECT COUNT(l.store_member) FROM {table} l WHERE l.store_gb_id = {gb}),
         (SELECT CASE WHEN SUM(l.store_member IS NULL) > 0 THEN NULL
                 ELSE MAX(l.store_pack_size) END
          FROM {table} l WHERE l.store_gb_id = {gb})"
    )
}

/// One grid card: the columns a store grid shows plus whether the library holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct StoreCard {
    /// The GameBanana id.
    pub id: StoreItemId,
    /// The item's name.
    pub name: String,
    /// The submitter's name.
    pub author: String,
    /// The card image, if GameBanana has one.
    pub thumbnail_url: Option<String>,
    /// GameBanana's tags; empty when the cached list does not parse.
    pub tags: Vec<String>,
    /// Likes on GameBanana.
    pub like_count: i64,
    /// Views on GameBanana.
    pub view_count: i64,
    /// When it was added, in Unix seconds.
    pub date_added: i64,
    /// True when a library entry was downloaded from this item.
    pub in_library: bool,
    /// Sounds only: "hitsound", "killsound" or "sound"; None when empty or for other kinds.
    pub category: Option<String>,
    /// Sounds only: true when the row has a non-empty preview URL.
    pub has_preview: bool,
    /// Sounds and Crosshairs: set when the library holds some but not all of the item's pack.
    pub partly_in_library: Option<PackShare>,
    /// Pass to `StoreQuery::with_after` to read the page after this card.
    pub cursor: StoreCursor,
}

impl StoreClient {
    /// One page of `kind`'s cached cards, read through the reader connection. Curated HUDs
    /// and Addons are NotPaged.
    pub fn store_cards(
        &self,
        kind: StoreKind,
        q: &StoreQuery,
    ) -> Result<Vec<StoreCard>, QueryError> {
        let (sql, params) = cards_sql(kind, q, false).ok_or(QueryError::NotPaged { kind })?;
        let sort = q.sort;
        self.db
            .read(|conn| {
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map(rusqlite::params_from_iter(&params), |r| {
                    let Some(id) = gb_id(r, 0)? else {
                        return Ok(None);
                    };
                    let (like_count, view_count, date_added): (i64, i64, i64) =
                        (r.get(5)?, r.get(6)?, r.get(7)?);
                    let sort_key = match sort {
                        StoreSort::MostLiked => like_count,
                        StoreSort::MostViewed => view_count,
                        StoreSort::Newest => date_added,
                    };
                    let images = r
                        .get::<_, Option<String>>(13)?
                        .map(|json| string_list(&json))
                        .unwrap_or_default();
                    Ok(Some(StoreCard {
                        id,
                        name: r.get(1)?,
                        author: r.get(2)?,
                        thumbnail_url: stored_thumbnail(r.get(3)?, &images),
                        tags: clean_tags_json(&r.get::<_, String>(4)?),
                        like_count,
                        view_count,
                        date_added,
                        in_library: r.get(8)?,
                        category: r.get::<_, Option<String>>(9)?.filter(|c| !c.is_empty()),
                        has_preview: r.get(10)?,
                        partly_in_library: PackShare::of(r.get(11)?, r.get(12)?),
                        cursor: StoreCursor {
                            key: sort_key,
                            gb_id: r.get(0)?,
                        },
                    }))
                })?;
                rows.filter_map(Result::transpose).collect()
            })
            .map_err(database)
    }

    /// How many cached cards of `kind` match `q`'s filters; the cursor and limit are
    /// ignored. Curated HUDs and Addons are NotPaged.
    pub fn store_count(&self, kind: StoreKind, q: &StoreQuery) -> Result<u64, QueryError> {
        let (sql, params) = cards_sql(kind, q, true).ok_or(QueryError::NotPaged { kind })?;
        let count: i64 = self
            .db
            .read(|conn| conn.query_row(&sql, rusqlite::params_from_iter(&params), |r| r.get(0)))
            .map_err(database)?;
        Ok(u64::try_from(count).unwrap_or(0))
    }

    /// The share of `kind` item `gb` the library holds, when it holds some but not all of it.
    /// Only Sounds and Crosshairs come as packs; every other kind gives `Ok(None)`.
    pub fn pack_share(&self, kind: StoreKind, gb: GbId) -> Result<Option<PackShare>, QueryError> {
        let Some(table) = kind.pack_table() else {
            return Ok(None);
        };
        let Ok(column) = i64::try_from(gb.get()) else {
            return Ok(None);
        };
        self.db
            .read(|conn| {
                let sql = format!("SELECT {}", share_columns(table, "?1"));
                conn.query_row(&sql, [column], |r| Ok(PackShare::of(r.get(0)?, r.get(1)?)))
            })
            .map_err(database)
    }
}

pub(super) fn database(e: rusqlite::Error) -> QueryError {
    QueryError::Database {
        message: e.to_string(),
    }
}

/// The page query (or, with `count`, its `COUNT(*)` form without the cursor) and its
/// parameters; `None` for the stores that are read whole. Every identifier is a crate
/// constant; an unsearched `ORDER BY` reads migration 10's `(key DESC, gb_id DESC)` indexes.
pub(super) fn cards_sql(
    kind: StoreKind,
    q: &StoreQuery,
    count: bool,
) -> Option<(String, Vec<Value>)> {
    let library = match kind {
        StoreKind::GameBananaHuds => "library_huds",
        StoreKind::Sounds | StoreKind::Crosshairs | StoreKind::CuratedHuds | StoreKind::Addons => {
            kind.pack_table()?
        }
    };
    let table = kind.table();
    // Sound cards show an avatar, so their table has no gallery.
    let images = match kind {
        StoreKind::Crosshairs | StoreKind::GameBananaHuds => "s.images_json",
        StoreKind::Sounds | StoreKind::CuratedHuds | StoreKind::Addons => "NULL",
    };
    // Only store_sounds has the category and preview columns; Sounds and Crosshairs come as
    // packs and select their share, and the others select constants.
    let sound_columns = match kind {
        StoreKind::Sounds => format!(
            "s.category, COALESCE(s.preview_url, '') <> '', {}",
            share_columns(library, "s.gb_id")
        ),
        StoreKind::Crosshairs => format!("NULL, 0, {}", share_columns(library, "s.gb_id")),
        StoreKind::CuratedHuds | StoreKind::GameBananaHuds | StoreKind::Addons => {
            "NULL, 0, 0, NULL".to_owned()
        }
    };
    let key = q.sort.column();
    let mut filters = Vec::new();
    let mut params = Vec::new();
    if let (StoreKind::Sounds, Some(category)) = (kind, &q.category) {
        filters.push("s.category = ?".to_owned());
        params.push(Value::Text(category.clone()));
    }
    let search = q.search.as_deref().filter(|t| !t.trim().is_empty());
    let tag = q.tag.as_deref().filter(|t| !t.trim().is_empty());
    let filtering = search.is_some() || tag.is_some() || q.favorites_only;
    if let Some(text) = search {
        let pattern = like_pattern(text);
        filters.push("(s.name LIKE ? ESCAPE '\\' OR s.author LIKE ? ESCAPE '\\')".to_owned());
        params.push(Value::Text(pattern.clone()));
        params.push(Value::Text(pattern));
    }
    // The tag matches the cleaned list the card shows; a malformed cached list reads as empty,
    // so it drops its row instead of failing the page.
    if let Some(tag) = tag {
        filters.push("gb_has_tag(s.tags_json, ?)".to_owned());
        params.push(Value::Text(tag.to_owned()));
    }
    // Favorites keep GameBanana ids as text, so the list is cast back to compare with gb_id.
    if q.favorites_only {
        filters.push(
            "s.gb_id IN (SELECT CAST(item_key AS INTEGER) FROM store_favorites \
             WHERE kind = ? AND source = 'gb')"
                .to_owned(),
        );
        params.push(Value::Text(kind.key().to_owned()));
    }
    if count {
        let clause = where_clause(&filters);
        return Some((format!("SELECT COUNT(*) FROM {table} s{clause}"), params));
    }
    if let Some(after) = &q.after {
        filters.push(format!("(s.{key}, s.gb_id) < (?, ?)"));
        params.push(Value::Integer(after.key));
        params.push(Value::Integer(after.gb_id));
    }
    let clause = where_clause(&filters);
    // Neither LIKE nor a tag lookup can use an index, so a filtered page scans the table once
    // and top-N sorts the matches; walking the sort index instead visits every row when rare.
    // A favorites page still reaches its few rows by rowid, which NOT INDEXED allows.
    let scan = if filtering { " NOT INDEXED" } else { "" };
    params.push(Value::Integer(i64::from(q.limit)));
    let sql = format!(
        "SELECT s.gb_id, s.name, s.author, s.thumbnail_url, s.tags_json, s.like_count,
                s.view_count, s.date_added,
                EXISTS (SELECT 1 FROM {library} l WHERE l.store_gb_id = s.gb_id),
                {sound_columns},
                {images}
         FROM {table} s{scan}{clause}
         ORDER BY s.{key} DESC, s.gb_id DESC LIMIT ?"
    );
    Some((sql, params))
}

/// A LIKE pattern matching `text` anywhere, with LIKE's wildcards escaped by `\` so the
/// text matches literally.
pub(super) fn like_pattern(text: &str) -> String {
    let mut pattern = String::from("%");
    for c in text.chars() {
        if matches!(c, '\\' | '%' | '_') {
            pattern.push('\\');
        }
        pattern.push(c);
    }
    pattern.push('%');
    pattern
}

pub(super) fn where_clause(filters: &[String]) -> String {
    if filters.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", filters.join(" AND "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Database;
    use crate::paths::DataDir;
    use rusqlite::types::Value;

    fn plan(db: &Database, sql: &str, params: &[Value]) -> String {
        db.read(|c| {
            let mut stmt = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
            let rows = stmt.query_map(rusqlite::params_from_iter(params), |r| {
                r.get::<_, String>(3)
            })?;
            rows.collect::<rusqlite::Result<Vec<String>>>()
        })
        .unwrap()
        .join(" | ")
    }

    /// 300 rows per paged store with tied sort keys and three sound categories, then ANALYZE,
    /// so the planner sees statistics like a synced store's.
    fn seed(db: &Database) {
        db.write(|c| {
            for table in ["store_sounds", "store_crosshairs", "store_huds_gb"] {
                c.execute_batch(&format!(
                    "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 300)
                     INSERT INTO {table} (gb_id, name, like_count, view_count, date_added, fetched_at)
                     SELECT i, 'item ' || i, i % 17, i % 29, i * 7, 'x' FROM n;"
                ))?;
            }
            c.execute_batch(
                "UPDATE store_sounds SET category = CASE gb_id % 3 WHEN 0 THEN 'hitsound'
                     WHEN 1 THEN 'killsound' ELSE 'sound' END;
                 ANALYZE;",
            )
        })
        .unwrap();
    }

    fn assert_index_plans(db: &Database, state: &str) {
        let cursor = StoreCursor { key: 5, gb_id: 9 };
        for kind in [
            StoreKind::Sounds,
            StoreKind::Crosshairs,
            StoreKind::GameBananaHuds,
        ] {
            for sort in [
                StoreSort::MostLiked,
                StoreSort::MostViewed,
                StoreSort::Newest,
            ] {
                for after in [None, Some(cursor.clone())] {
                    let mut q = StoreQuery::new(sort, 60);
                    q.after = after;
                    let (sql, params) = cards_sql(kind, &q, false).unwrap();
                    let plan = plan(db, &sql, &params);
                    assert!(plan.contains("USING"), "{state} {kind:?} {sort:?}: {plan}");
                    assert!(
                        !plan.contains("TEMP B-TREE"),
                        "{state} {kind:?} {sort:?}: {plan}"
                    );
                }
            }
        }
        let q = StoreQuery::new(StoreSort::MostLiked, 60).with_category("hitsound");
        let (sql, params) = cards_sql(StoreKind::Sounds, &q, false).unwrap();
        let plan = plan(db, &sql, &params);
        assert!(
            plan.contains("idx_store_sounds_cat_likes"),
            "{state}: {plan}"
        );
        assert!(!plan.contains("TEMP B-TREE"), "{state}: {plan}");
    }

    #[test]
    fn every_sort_pages_through_an_index_without_a_temp_sort() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Database::open(&DataDir::at(tmp.path().join("data"))).unwrap();
        // Empty is a fresh install before its first sync; seeded is a synced store.
        assert_index_plans(&db, "empty");
        seed(&db);
        assert_index_plans(&db, "seeded");
        let q = StoreQuery::new(StoreSort::MostLiked, 60);
        assert!(cards_sql(StoreKind::CuratedHuds, &q, false).is_none());
    }

    #[test]
    fn the_bundled_sqlite_has_the_json_functions() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Database::open(&DataDir::at(tmp.path().join("data"))).unwrap();
        let n: i64 = db
            .read(|c| {
                c.query_row("SELECT COUNT(*) FROM json_each('[\"a\",\"b\"]')", [], |r| {
                    r.get(0)
                })
            })
            .unwrap();
        assert_eq!(n, 2);
    }

    // A tag filter cannot use an index either, so like search it reads the table once.
    #[test]
    fn a_tag_page_scans_the_table_once_instead_of_walking_a_sort_index() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Database::open(&DataDir::at(tmp.path().join("data"))).unwrap();
        seed(&db);
        let cursor = StoreCursor { key: 5, gb_id: 9 };
        for kind in [
            StoreKind::Sounds,
            StoreKind::Crosshairs,
            StoreKind::GameBananaHuds,
        ] {
            for sort in [
                StoreSort::MostLiked,
                StoreSort::MostViewed,
                StoreSort::Newest,
            ] {
                for after in [None, Some(cursor.clone())] {
                    for category in [None, Some("hitsound")] {
                        let mut q = StoreQuery::new(sort, 60).with_tag("Pack");
                        q.after = after.clone();
                        q.category = category.map(str::to_owned);
                        let (sql, params) = cards_sql(kind, &q, false).unwrap();
                        let plan = plan(&db, &sql, &params);
                        let at = format!("{kind:?} {sort:?} after={after:?} category={category:?}");
                        assert!(plan.contains("SCAN s"), "{at}: {plan}");
                        assert!(!plan.contains("SCAN s USING"), "{at}: {plan}");
                        assert!(!plan.contains("SEARCH s"), "{at}: {plan}");
                    }
                }
            }
        }
    }

    // The favorites list is read by its primary key prefix, not scanned.
    #[test]
    fn a_favorites_page_reads_the_favorites_by_primary_key() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Database::open(&DataDir::at(tmp.path().join("data"))).unwrap();
        seed(&db);
        let q = StoreQuery::new(StoreSort::MostLiked, 60).with_favorites_only(true);
        let (sql, params) = cards_sql(StoreKind::Sounds, &q, false).unwrap();
        let plan = plan(&db, &sql, &params);
        assert!(plan.contains("store_favorites"), "{plan}");
        assert!(!plan.contains("SCAN store_favorites"), "{plan}");
    }

    #[test]
    #[ignore = "timing; run by hand and record the numbers in docs/research"]
    fn favorites_page_latency_against_search() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Database::open(&DataDir::at(tmp.path().join("data"))).unwrap();
        db.write(|c| {
            c.execute_batch(
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 20000)
                 INSERT INTO store_sounds (gb_id, name, author, like_count, view_count, date_added, fetched_at)
                 SELECT i, 'sound ' || i, 'author ' || (i % 300), i % 97, i % 1009, i * 7, 'x' FROM n;
                 WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 200)
                 INSERT INTO store_favorites (kind, source, item_key, name, added_at)
                 SELECT 'sounds', 'gb', CAST(i * 97 AS TEXT), 'sound ' || (i * 97), i FROM n;
                 ANALYZE;",
            )
        })
        .unwrap();
        let time = |q: &StoreQuery| {
            let (sql, params) = cards_sql(StoreKind::Sounds, q, false).unwrap();
            let start = std::time::Instant::now();
            for _ in 0..50 {
                db.read(|c| {
                    let mut stmt = c.prepare(&sql)?;
                    let rows = stmt.query_map(rusqlite::params_from_iter(&params), |_| Ok(()))?;
                    Ok(rows.count())
                })
                .unwrap();
            }
            (start.elapsed() / 50, plan(&db, &sql, &params))
        };
        let search = StoreQuery::new(StoreSort::MostLiked, 60).with_search("sound 1");
        let favorites = StoreQuery::new(StoreSort::MostLiked, 60).with_favorites_only(true);
        let (s, s_plan) = time(&search);
        let (f, f_plan) = time(&favorites);
        println!(
            "20000 sounds, 200 favorites: search {s:?} [{s_plan}], favorites {f:?} [{f_plan}]"
        );
        assert!(f <= s * 2, "favorites {f:?} against search {s:?}");
    }

    // A LIKE filter cannot use an index, so walking a sort index for it visits every row
    // through a table lookup when the term is rare; one sequential scan bounds the work.
    #[test]
    fn a_search_page_scans_the_table_once_instead_of_walking_a_sort_index() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Database::open(&DataDir::at(tmp.path().join("data"))).unwrap();
        seed(&db);
        let cursor = StoreCursor { key: 5, gb_id: 9 };
        for kind in [
            StoreKind::Sounds,
            StoreKind::Crosshairs,
            StoreKind::GameBananaHuds,
        ] {
            for sort in [
                StoreSort::MostLiked,
                StoreSort::MostViewed,
                StoreSort::Newest,
            ] {
                for after in [None, Some(cursor.clone())] {
                    for category in [None, Some("hitsound")] {
                        let mut q = StoreQuery::new(sort, 60).with_search("zq");
                        q.after = after.clone();
                        q.category = category.map(str::to_owned);
                        let (sql, params) = cards_sql(kind, &q, false).unwrap();
                        let plan = plan(&db, &sql, &params);
                        assert!(
                            plan.contains("SCAN s"),
                            "{kind:?} {sort:?} after={after:?} category={category:?}: {plan}"
                        );
                        assert!(
                            !plan.contains("SCAN s USING"),
                            "{kind:?} {sort:?} after={after:?} category={category:?}: {plan}"
                        );
                        assert!(
                            !plan.contains("SEARCH s"),
                            "{kind:?} {sort:?} after={after:?} category={category:?}: {plan}"
                        );
                    }
                }
            }
        }
    }
}
