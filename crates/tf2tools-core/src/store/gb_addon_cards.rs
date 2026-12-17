//! Paged reads of the synced GameBanana add-on catalogue: one sort, optional section,
//! category, tag, search and favorites filters, and a keyset cursor that continues after
//! the last card. HUDs and crosshairs, which have their own stores, never show.

use rusqlite::types::Value;

use super::StoreClient;
use super::addon_catalog::{AddonCard, AddonCategory, rank_of};
use super::addon_sections::AddonSection;
use super::cards::{database, like_pattern, where_clause};
use super::sync::get_meta;
use super::tags::clean_tags_json;
use crate::GbId;
use crate::error::QueryError;

/// The order the catalogue is read in; ties fall back to the newest GameBanana id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum GbAddonSort {
    /// GameBanana's most-downloaded order within each section, top first.
    MostDownloaded,
    /// Most recently added first.
    Newest,
    /// Most liked first.
    MostLiked,
}

/// Where the next page starts; valid only for the query of the page it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GbAddonCursor {
    key: i64,
    gb_id: i64,
}

/// One page request over the add-on catalogue.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct GbAddonQuery {
    /// The section to keep; `None` reads every section.
    pub section: Option<AddonSection>,
    /// A category to keep, with the categories directly below it; `None` keeps all.
    pub category: Option<u32>,
    /// A GameBanana tag the item must carry; blank means no filter.
    pub tag: Option<String>,
    /// Text matched literally and ASCII case-insensitively against name or author; blank
    /// means no filter.
    pub search: Option<String>,
    /// Show add-ons GameBanana rates mature.
    pub mature: bool,
    /// Keep only the player's favorite add-ons.
    pub favorites_only: bool,
    /// The order of the cards.
    pub sort: GbAddonSort,
    /// Continue after this card; `None` reads the first page.
    pub after: Option<GbAddonCursor>,
    /// The most cards to return.
    pub limit: u32,
}

impl GbAddonQuery {
    /// The first page of `limit` cards from every section in `sort` order, unfiltered,
    /// mature add-ons hidden.
    pub fn new(sort: GbAddonSort, limit: u32) -> Self {
        Self {
            section: None,
            category: None,
            tag: None,
            search: None,
            mature: false,
            favorites_only: false,
            sort,
            after: None,
            limit,
        }
    }

    /// Keep only `section`, or every section with `None`.
    pub fn with_section(mut self, section: Option<AddonSection>) -> Self {
        self.section = section;
        self
    }

    /// Keep only `category` and its direct children, or every category with `None`.
    pub fn with_category(mut self, category: Option<u32>) -> Self {
        self.category = category;
        self
    }

    /// Keep only add-ons tagged `tag`.
    pub fn with_tag(mut self, tag: impl Into<String>) -> Self {
        self.tag = Some(tag.into());
        self
    }

    /// Keep only add-ons whose name or author contains `text`.
    pub fn with_search(mut self, text: impl Into<String>) -> Self {
        self.search = Some(text.into());
        self
    }

    /// Show or hide mature add-ons.
    pub fn with_mature(mut self, mature: bool) -> Self {
        self.mature = mature;
        self
    }

    /// Keep only favorites, or every add-on.
    pub fn with_favorites_only(mut self, on: bool) -> Self {
        self.favorites_only = on;
        self
    }

    /// Continue after `cursor`, taken from a card of the same query.
    pub fn with_after(mut self, cursor: GbAddonCursor) -> Self {
        self.after = Some(cursor);
        self
    }
}

/// One grid card: the catalogue's columns and the section the item lives in.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct GbAddonCard {
    /// The add-on as the card draws it.
    pub card: AddonCard,
    /// The section the catalogue files it under.
    pub section: AddonSection,
    /// Pass to `GbAddonQuery::with_after` to read the page after this card.
    pub cursor: GbAddonCursor,
}

impl StoreClient {
    /// One page of the synced add-on catalogue, read through the reader connection.
    /// Blocking.
    pub fn gb_addon_cards(&self, q: &GbAddonQuery) -> Result<Vec<GbAddonCard>, QueryError> {
        let (sql, params) = page_sql(q, false);
        self.db
            .read(|conn| {
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map(rusqlite::params_from_iter(&params), |r| {
                    let raw_id: i64 = r.get(0)?;
                    let section_key: String = r.get(12)?;
                    let section = AddonSection::ALL
                        .into_iter()
                        .find(|s| s.key() == section_key);
                    let (Ok(id), Some(section)) = (u64::try_from(raw_id), section) else {
                        return Ok(None);
                    };
                    let profile_url: String = r.get(10)?;
                    let tags_json: String = r.get(11)?;
                    Ok(Some(GbAddonCard {
                        card: AddonCard {
                            id: GbId::new(id),
                            name: r.get(1)?,
                            author: r.get(2)?,
                            thumbnail_url: r.get(3)?,
                            like_count: r.get(4)?,
                            date_added: r.get(5)?,
                            category_id: r
                                .get::<_, Option<i64>>(6)?
                                .and_then(|c| u32::try_from(c).ok()),
                            category_name: r.get(7)?,
                            obsolete: r.get(8)?,
                            mature: r.get(9)?,
                            profile_url: if profile_url.is_empty() {
                                format!("https://gamebanana.com/mods/{id}")
                            } else {
                                profile_url
                            },
                            tags: clean_tags_json(&tags_json),
                            download_rank: rank_of(r.get(14)?),
                        },
                        section,
                        cursor: GbAddonCursor {
                            key: r.get(13)?,
                            gb_id: raw_id,
                        },
                    }))
                })?;
                rows.filter_map(Result::transpose).collect()
            })
            .map_err(database)
    }

    /// How many cards `q` lists across all its pages; `after` and `limit` are ignored.
    /// Blocking.
    pub fn gb_addon_count(&self, q: &GbAddonQuery) -> Result<u64, QueryError> {
        let (sql, params) = page_sql(q, true);
        let n: i64 = self
            .db
            .read(|conn| conn.query_row(&sql, rusqlite::params_from_iter(&params), |r| r.get(0)))
            .map_err(database)?;
        Ok(u64::try_from(n).unwrap_or(0))
    }

    /// `parent`'s stored child categories, A to Z, without 1649, 1105 or anything below
    /// them; `items` is the synced visible rows in the category or a direct child (mature
    /// included). Empty before the section's first walk. Blocking.
    pub fn gb_addon_categories(&self, parent: u32) -> Result<Vec<AddonCategory>, QueryError> {
        let hidden = hidden_categories();
        let sql = format!(
            "SELECT c.category_id, c.name,
                (SELECT COUNT(*) FROM store_gb_addons a
                 WHERE (a.category_id = c.category_id OR a.category_id IN
                     (SELECT k.category_id FROM store_gb_addon_categories k
                      WHERE k.parent_id = c.category_id))
                   AND a.category_id NOT IN ({hidden}))
             FROM store_gb_addon_categories c
             WHERE c.parent_id = ?1 AND c.category_id NOT IN ({hidden})
             ORDER BY c.name COLLATE NOCASE, c.category_id"
        );
        self.db
            .read(|conn| {
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map([i64::from(parent)], |r| {
                    let id: i64 = r.get(0)?;
                    let name: String = r.get(1)?;
                    let items: i64 = r.get(2)?;
                    Ok(u32::try_from(id).ok().map(|id| AddonCategory {
                        id,
                        name,
                        items: u64::try_from(items).unwrap_or(0),
                    }))
                })?;
                rows.filter_map(Result::transpose).collect()
            })
            .map_err(database)
    }

    /// The sections whose walk has finished at least once, in `AddonSection::ALL` order.
    /// Blocking.
    pub fn gb_addon_sections_synced(&self) -> Result<Vec<AddonSection>, QueryError> {
        self.db
            .read(|conn| {
                let mut synced = Vec::new();
                for section in AddonSection::ALL {
                    let key = format!("gb_addons_{}_last_synced", section.key());
                    if get_meta(conn, &key)?.is_some() {
                        synced.push(section);
                    }
                }
                Ok(synced)
            })
            .map_err(database)
    }
}

/// A subquery listing every category id the add-on store hides: HUDs and crosshairs have
/// their own stores, so their whole stored subtrees stay out.
fn hidden_categories() -> String {
    let roots = AddonSection::ALL
        .iter()
        .flat_map(|s| s.exclude())
        .map(|id| format!("({id})"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "WITH RECURSIVE hidden(id) AS (VALUES {roots} UNION SELECT c.category_id \
         FROM store_gb_addon_categories c JOIN hidden h ON c.parent_id = h.id) \
         SELECT id FROM hidden"
    )
}

/// The page (or, with `count`, the count) query and its parameters. Browsing walks one of
/// migration 29's sort indexes, with or without `section`; a search, tag or favorites
/// filter scans the table once instead.
fn page_sql(q: &GbAddonQuery, count: bool) -> (String, Vec<Value>) {
    let mut filters = vec![format!(
        "(a.category_id IS NULL OR a.category_id NOT IN ({}))",
        hidden_categories()
    )];
    let mut params = Vec::new();
    if let Some(section) = q.section {
        filters.push("a.section = ?".to_owned());
        params.push(Value::Text(section.key().to_owned()));
    }
    if let Some(category) = q.category {
        filters.push(
            "(a.category_id = ? OR a.category_id IN \
             (SELECT category_id FROM store_gb_addon_categories WHERE parent_id = ?))"
                .to_owned(),
        );
        params.push(Value::Integer(i64::from(category)));
        params.push(Value::Integer(i64::from(category)));
    }
    if !q.mature {
        filters.push("a.mature = 0".to_owned());
    }
    let search = q.search.as_deref().filter(|t| !t.trim().is_empty());
    let tag = q.tag.as_deref().filter(|t| !t.trim().is_empty());
    let filtering = search.is_some() || tag.is_some() || q.favorites_only;
    if let Some(text) = search {
        let pattern = like_pattern(text);
        filters.push("(a.name LIKE ? ESCAPE '\\' OR a.author LIKE ? ESCAPE '\\')".to_owned());
        params.push(Value::Text(pattern.clone()));
        params.push(Value::Text(pattern));
    }
    if let Some(tag) = tag {
        filters.push("gb_has_tag(a.tags_json, ?)".to_owned());
        params.push(Value::Text(tag.to_owned()));
    }
    // Favorites keep GameBanana ids as text, so the list is cast back to compare with gb_id.
    if q.favorites_only {
        filters.push(
            "a.gb_id IN (SELECT CAST(item_key AS INTEGER) FROM store_favorites \
             WHERE kind = 'addons' AND source = 'gb')"
                .to_owned(),
        );
    }
    // A filtered page cannot use an index for LIKE or tags, so it scans once and top-N sorts.
    let scan = if filtering { " NOT INDEXED" } else { "" };
    if count {
        let clause = where_clause(&filters);
        return (
            format!("SELECT COUNT(*) FROM store_gb_addons a{scan}{clause}"),
            params,
        );
    }
    // Rank ascends while the id tiebreak descends, so its keyset is the split form; the
    // two descending sorts compare one row value.
    let (key, order) = match q.sort {
        GbAddonSort::MostDownloaded => {
            if let Some(after) = &q.after {
                filters.push(
                    "a.download_rank >= ? AND (a.download_rank > ? OR a.gb_id < ?)".to_owned(),
                );
                params.push(Value::Integer(after.key));
                params.push(Value::Integer(after.key));
                params.push(Value::Integer(after.gb_id));
            }
            ("a.download_rank", "a.download_rank, a.gb_id DESC")
        }
        GbAddonSort::Newest | GbAddonSort::MostLiked => {
            let key = if q.sort == GbAddonSort::Newest {
                "a.date_added"
            } else {
                "a.like_count"
            };
            if let Some(after) = &q.after {
                filters.push(format!("({key}, a.gb_id) < (?, ?)"));
                params.push(Value::Integer(after.key));
                params.push(Value::Integer(after.gb_id));
            }
            let order = if q.sort == GbAddonSort::Newest {
                "a.date_added DESC, a.gb_id DESC"
            } else {
                "a.like_count DESC, a.gb_id DESC"
            };
            (key, order)
        }
    };
    let clause = where_clause(&filters);
    params.push(Value::Integer(i64::from(q.limit)));
    let sql = format!(
        "SELECT a.gb_id, a.name, a.author, a.thumbnail_url, a.like_count, a.date_added,
                a.category_id, a.category_name, a.obsolete, a.mature, a.profile_url,
                a.tags_json, a.section, {key}, a.download_rank
         FROM store_gb_addons a{scan}{clause}
         ORDER BY {order} LIMIT ?"
    );
    (sql, params)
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

    // Browsing walks a sort index with no temp sort, any section or cursor; a search scans once.
    #[test]
    fn browsing_walks_a_sort_index_with_no_temp_sort_and_a_search_scans_once() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Database::open(&DataDir::at(tmp.path().join("data"))).unwrap();
        db.write(|c| {
            c.execute_batch(
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 500)
                 INSERT INTO store_gb_addons (gb_id, section, name, date_added, like_count, category_id,
                     download_rank, mature, fetched_at)
                 SELECT i, CASE i % 5 WHEN 0 THEN 'skins' WHEN 1 THEN 'guis' WHEN 2 THEN 'effects'
                     WHEN 3 THEN 'textures' ELSE 'gamefiles' END, 'addon ' || i, i * 7, i % 13,
                     CASE WHEN i % 4 = 0 THEN NULL ELSE 7000 + i % 9 END, i / 5 + 1, i % 50 = 0, 'x' FROM n;
                 ANALYZE;",
            )
        })
        .unwrap();
        let cursor = GbAddonCursor { key: 5, gb_id: 9 };
        for sort in [
            GbAddonSort::MostDownloaded,
            GbAddonSort::Newest,
            GbAddonSort::MostLiked,
        ] {
            for section in [None, AddonSection::by_key("skins")] {
                for after in [None, Some(cursor.clone())] {
                    let mut q = GbAddonQuery::new(sort, 60).with_section(section);
                    q.after = after;
                    let (sql, params) = page_sql(&q, false);
                    let plan = plan(&db, &sql, &params);
                    assert!(
                        plan.contains(" a USING") && !plan.contains("FOR ORDER BY"),
                        "{q:?}: {plan}"
                    );
                }
            }
            let q = GbAddonQuery::new(sort, 60).with_search("zq");
            let (sql, params) = page_sql(&q, false);
            let plan = plan(&db, &sql, &params);
            assert!(
                plan.contains("SCAN a") && !plan.contains("SCAN a USING"),
                "{q:?}: {plan}"
            );
        }
    }
}
