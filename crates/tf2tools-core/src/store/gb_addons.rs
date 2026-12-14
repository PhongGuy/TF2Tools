//! The synced GameBanana add-on catalogue: index parsers for the section walks and the
//! newest-first top-up, the upserts that file rows under a section, and the stored
//! category tree of each section.

use rusqlite::{Connection, params};
use serde_json::Value;

use super::addon_api;
use super::addon_catalog::{AddonCard, AddonSort};
use super::addon_sections::AddonSection;
use super::gamebanana::{self, IndexPage, Records, TF2_GAME_ID, int};
use super::gb_maps;
use super::sync::{self, Confirm, Walk, database};
use super::{StoreClient, SyncOutcome, SyncPart, SyncProgress};
use crate::error::SyncError;
use crate::timestamp;

pub(crate) const ADDONS_TABLE: &str = "store_gb_addons";
pub(crate) const ADDONS_PAGE_SIZE: u32 = addon_api::INDEX_PAGE_SIZE;

/// The section walks in sync order, smallest first, with their meta keys.
pub(super) const WALKS: [(AddonSection, &str); 5] = [
    (AddonSection::ALL[3], "gb_addons_textures"),
    (AddonSection::ALL[4], "gb_addons_gamefiles"),
    (AddonSection::ALL[1], "gb_addons_effects"),
    (AddonSection::ALL[2], "gb_addons_guis"),
    (AddonSection::ALL[0], "gb_addons_skins"),
];

/// The most newest-first pages one top-up reads.
pub(crate) const TOP_UP_PAGES: u32 = 5;

/// How many levels below a section root the category refresh reads.
const TREE_DEPTH: u32 = 3;

/// One `store_gb_addons` row before its rank is known.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AddonRow {
    pub(crate) section: AddonSection,
    pub(crate) card: AddonCard,
    pub(crate) view_count: i64,
    pub(crate) date_modified: i64,
}

/// A section walk's page: every record with an id, filed under `section` whatever its root.
pub(crate) fn parse_section_index(
    section: AddonSection,
    body: &[u8],
) -> Result<IndexPage, serde_json::Error> {
    gamebanana::index_page(body, |records| {
        Records::Addons(
            records
                .iter()
                .filter_map(|record| parse_row(record, |_| Some(section)))
                .collect(),
        )
    })
}

/// A newest-first page of the whole game: only records whose root is one of
/// `AddonSection::ALL`, filed by root.
pub(crate) fn parse_newest_index(body: &[u8]) -> Result<IndexPage, serde_json::Error> {
    gamebanana::index_page(body, |records| {
        Records::Addons(
            records
                .iter()
                .filter_map(|record| {
                    parse_row(record, |root| {
                        let root = root?;
                        AddonSection::ALL
                            .into_iter()
                            .find(|s| s.root_category() == root)
                    })
                })
                .collect(),
        )
    })
}

/// Parses one record, filing it under the section `file` picks from its root category;
/// None when the record has no id or `file` declines it.
fn parse_row(
    record: &Value,
    file: impl FnOnce(Option<u32>) -> Option<AddonSection>,
) -> Option<AddonRow> {
    let parsed = addon_api::parse_record(record)?;
    Some(AddonRow {
        section: file(parsed.root_category)?,
        card: parsed.card,
        view_count: int(&record["_nViewCount"]),
        date_modified: int(&record["_tsDateModified"]),
    })
}

/// Every column but the rank, which each upsert supplies its own way as `?13`.
const INSERT: &str = "INSERT INTO store_gb_addons (gb_id, section, name, author, thumbnail_url,
         like_count, view_count, date_added, date_modified, category_id, category_name,
         obsolete, download_rank, mature, profile_url, tags_json, fetched_at)
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, {rank}, ?14, ?15, ?16, ?17)
     ON CONFLICT(gb_id) DO UPDATE SET section = excluded.section, name = excluded.name,
         author = excluded.author, thumbnail_url = excluded.thumbnail_url,
         like_count = excluded.like_count, view_count = excluded.view_count,
         date_added = excluded.date_added, date_modified = excluded.date_modified,
         category_id = excluded.category_id, category_name = excluded.category_name,
         obsolete = excluded.obsolete, mature = excluded.mature,
         profile_url = excluded.profile_url, tags_json = excluded.tags_json,
         fetched_at = excluded.fetched_at{rank_update}";

/// Runs `INSERT` for `row`, with `rank` as `?13`. An id past i64 would be no add-on of
/// TF2's, so it is skipped.
fn bind(
    stmt: &mut rusqlite::Statement<'_>,
    row: &AddonRow,
    rank: Option<i64>,
    fetched_at: &str,
) -> rusqlite::Result<()> {
    let Ok(gb_id) = i64::try_from(row.card.id.get()) else {
        return Ok(());
    };
    let c = &row.card;
    let tags = serde_json::to_string(&c.tags).unwrap_or_else(|_| "[]".to_owned());
    stmt.execute(params![
        gb_id,
        row.section.key(),
        c.name,
        c.author,
        c.thumbnail_url,
        c.like_count,
        row.view_count,
        c.date_added,
        row.date_modified,
        c.category_id,
        c.category_name,
        c.obsolete,
        rank,
        c.mature,
        c.profile_url,
        tags,
        fetched_at
    ])?;
    Ok(())
}

/// Upserts a walk page: rank = (page - 1) * 50 + position + 1; section, details and
/// fetched_at overwritten.
pub(crate) fn upsert_ranked(
    conn: &Connection,
    rows: &[AddonRow],
    page: u32,
    fetched_at: &str,
) -> rusqlite::Result<()> {
    let sql = INSERT
        .replace("{rank}", "?13")
        .replace("{rank_update}", ", download_rank = excluded.download_rank");
    let mut stmt = conn.prepare(&sql)?;
    let first = i64::from(page.saturating_sub(1)) * i64::from(addon_api::INDEX_PAGE_SIZE) + 1;
    for (position, row) in (0_i64..).zip(rows) {
        bind(&mut stmt, row, Some(first + position), fetched_at)?;
    }
    Ok(())
}

/// Upserts top-up rows in order. A new id takes rank MAX(rank in its section) + 1 (1 in an
/// empty section); a known id gets section, details and fetched_at but keeps its rank.
/// Returns whether `rows` is non-empty and every id was already stored, and how many were new.
pub(crate) fn upsert_newest(
    conn: &Connection,
    rows: &[AddonRow],
    fetched_at: &str,
) -> rusqlite::Result<(bool, u32)> {
    // The rank is computed in the INSERT, so consecutive new rows of a section count up;
    // a conflicting row never reaches the rank, since the update leaves it out.
    let sql = INSERT
        .replace(
            "{rank}",
            "(SELECT COALESCE(MAX(download_rank), 0) + 1 FROM store_gb_addons WHERE section = ?2)",
        )
        .replace("{rank_update}", "");
    let mut stmt = conn.prepare(&sql)?;
    let mut known =
        conn.prepare("SELECT EXISTS(SELECT 1 FROM store_gb_addons WHERE gb_id = ?1)")?;
    let mut new = 0_u32;
    for row in rows {
        let Ok(gb_id) = i64::try_from(row.card.id.get()) else {
            continue;
        };
        if !known.query_row([gb_id], |r| r.get::<_, bool>(0))? {
            new = new.saturating_add(1);
        }
        bind(&mut stmt, row, None, fetched_at)?;
    }
    Ok((!rows.is_empty() && new == 0, new))
}

/// One category of a section's tree and its parent, the section root for a first level.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TreeRow {
    pub(crate) id: u32,
    pub(crate) name: String,
    pub(crate) parent: u32,
}

/// Replaces `section`'s stored categories with `rows`, leaving other sections' rows.
pub(crate) fn replace_section_categories(
    conn: &Connection,
    section: AddonSection,
    rows: &[TreeRow],
) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM store_gb_addon_categories WHERE section = ?1",
        [section.key()],
    )?;
    let mut stmt = conn.prepare(
        "INSERT OR REPLACE INTO store_gb_addon_categories (category_id, name, parent_id, section)
         VALUES (?1, ?2, ?3, ?4)",
    )?;
    for row in rows {
        stmt.execute(params![row.id, row.name, row.parent, section.key()])?;
    }
    Ok(())
}

/// One section's most-downloaded listing, checkpointed under `key` and owning only its own
/// rows of the shared table, so the five walks never prune one another.
fn walk(section: AddonSection, key: &'static str) -> Walk {
    Walk {
        key,
        table: ADDONS_TABLE,
        page_size: ADDONS_PAGE_SIZE,
        page_limit: Box::new(|config, total| config.gb_addons_page_limit(total)),
        url: Box::new(move |endpoints, page| {
            Some(addon_api::index_url(
                endpoints.gamebanana(),
                section.root_category(),
                AddonSort::MostDownloaded,
                page,
            ))
        }),
        parse: Box::new(move |body| parse_section_index(section, body)),
        confirm: Confirm::CountOrRepeatedEnd,
        page_meta: None,
        scope: Some(("section", section.key())),
    }
}

/// Runs each section walk that is stale, forced or checkpointed, in `WALKS` order. A fresh
/// walk first refreshes its section's tree; the first failing walk ends the run. When every
/// walk succeeds, the newest-first top-up runs last; its failure is logged and the walks'
/// outcome kept. The run is fresh only when no walk ran and the top-up found no new id.
pub(crate) async fn sync(
    client: &StoreClient,
    force: bool,
    progress: &(dyn Fn(SyncProgress) + Send + Sync),
) -> Result<SyncOutcome, SyncError> {
    let mut walked = false;
    let mut fetched = 0_u32;
    let steps = u32::try_from(WALKS.len()).unwrap_or(u32::MAX);
    for (step, (section, key)) in (1..).zip(WALKS) {
        let walk = walk(section, key);
        let Some(start) = sync::begin(client, &walk, force, false)? else {
            continue;
        };
        if !start.resumed {
            refresh_categories(client, section).await?;
        }
        // Each walk counts against its own section's total, so its ticks name the section
        // and its fixed place among the walks, fresh ones skipped or not.
        let part = SyncPart::new(section, step, steps);
        let outcome = sync::run(client, &walk, start, &|p| progress(p.in_part(part))).await?;
        walked = true;
        fetched = fetched.saturating_add(outcome.fetched);
    }
    // The top-up is best-effort: a failure here must not discard the walks that succeeded.
    let new_ids = top_up(client).await.unwrap_or_else(|error| {
        tracing::warn!(%error, "the add-on top-up failed; it retries next run");
        0
    });
    fetched = fetched.saturating_add(new_ids);
    let rows: i64 = client
        .db
        .read(|conn| {
            conn.query_row(&format!("SELECT COUNT(*) FROM {ADDONS_TABLE}"), [], |r| {
                r.get(0)
            })
        })
        .map_err(database)?;
    Ok(SyncOutcome {
        fresh: !walked && new_ids == 0,
        fetched,
        rows: u64::try_from(rows).unwrap_or(0),
        rate_limited: 0,
    })
}

/// The whole game's Mod Index, newest first, 50 a page, no category filter.
pub(crate) fn newest_url(base: &str, page: u32) -> String {
    format!(
        "{base}/Mod/Index?_nPage={page}&_nPerpage={ADDONS_PAGE_SIZE}\
         &_aFilters[Generic_Game]={TF2_GAME_ID}&_sSort=Generic_Newest"
    )
}

/// Reads newest-first pages into the catalogue until a page whose section rows are all
/// known (a page with none does not count), the listing's last page, or `TOP_UP_PAGES`.
/// Returns how many ids were new; known ids are updated but not counted. Does nothing
/// (Ok(0), no request) while any section walk holds a checkpoint.
pub(crate) async fn top_up(client: &StoreClient) -> Result<u32, SyncError> {
    // A walk left mid-listing finishes first, so appended ranks never interleave with a
    // walk's own; the first run after it tops up.
    let checkpointed = client
        .db
        .read(|conn| {
            for (_, key) in WALKS {
                if sync::read_session(conn, key)?.is_some() {
                    return Ok(true);
                }
            }
            Ok(false)
        })
        .map_err(database)?;
    if checkpointed {
        return Ok(0);
    }
    // A throwaway walk lends `fetch_page` its URL and parser; `full_seen` makes an empty
    // page an answer rather than a retry, since a page of maps parses empty.
    let walk = Walk {
        key: "gb_addons_topup",
        table: ADDONS_TABLE,
        page_size: ADDONS_PAGE_SIZE,
        page_limit: Box::new(|_, _| TOP_UP_PAGES),
        url: Box::new(|endpoints, page| Some(newest_url(endpoints.gamebanana(), page))),
        parse: Box::new(parse_newest_index),
        confirm: Confirm::CountOrRepeatedEnd,
        page_meta: None,
        scope: None,
    };
    let mut new_ids = 0_u32;
    for page in 1..=TOP_UP_PAGES {
        let index = sync::fetch_page(client, &walk, page, true).await?;
        let Records::Addons(rows) = index.records else {
            break;
        };
        let (all_known, new) = client
            .db
            .write(|conn| {
                let tx = conn.transaction()?;
                let upserted = upsert_newest(&tx, &rows, &timestamp::now())?;
                tx.commit()?;
                Ok(upserted)
            })
            .map_err(database)?;
        new_ids = new_ids.saturating_add(new);
        if all_known || !index.more {
            break;
        }
    }
    Ok(new_ids)
}

/// Reads `section`'s tree up to `TREE_DEPTH` levels below its root and stores it in one
/// transaction; an empty root reply or a failed call leaves the stored tree in place.
async fn refresh_categories(client: &StoreClient, section: AddonSection) -> Result<(), SyncError> {
    let root = section.root_category();
    let first = gb_maps::fetch_categories(client, root).await?;
    if first.is_empty() {
        tracing::warn!(
            section = section.key(),
            "GameBanana listed no categories; the stored tree is kept"
        );
        return Ok(());
    }
    // Each pending entry is a parent, its fetched children and their depth below the root;
    // only a child that reports children of its own costs another request.
    let mut tree = Vec::new();
    let mut pending = vec![(root, first, 1)];
    while let Some((parent, rows, depth)) = pending.pop() {
        for row in rows {
            if row.children > 0 && depth < TREE_DEPTH {
                let children = gb_maps::fetch_categories(client, row.id).await?;
                pending.push((row.id, children, depth + 1));
            }
            tree.push(TreeRow {
                id: row.id,
                name: row.name,
                parent,
            });
        }
    }
    client
        .db
        .write(|conn| {
            let tx = conn.transaction()?;
            replace_section_categories(&tx, section, &tree)?;
            tx.commit()
        })
        .map_err(database)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Database;
    use crate::paths::DataDir;
    use serde_json::{Value, json};

    const SKINS: AddonSection = AddonSection::ALL[0];
    const GUIS: AddonSection = AddonSection::ALL[2];
    const TEXTURES: AddonSection = AddonSection::ALL[3];

    #[test]
    fn each_walk_key_is_its_sections_key() {
        for (section, key) in WALKS {
            assert_eq!(key, format!("gb_addons_{}", section.key()));
        }
    }

    fn record(id: u64, root: u32, sub: Option<u32>) -> Value {
        let mut r = json!({"_idRow": id, "_sModelName": "Mod", "_sName": format!("addon_{id}"),
            "_sProfileUrl": format!("https://gamebanana.com/mods/{id}"), "_tsDateAdded": 1000 + id,
            "_tsDateModified": 2000 + id, "_nLikeCount": 3, "_nViewCount": 40, "_bIsObsolete": false,
            "_sInitialVisibility": "show", "_bHasContentRatings": false, "_aSubmitter": {"_sName": "vex"},
            "_aTags": ["Pack"],
            "_aRootCategory": {"_sName": "Root", "_sProfileUrl": format!("https://gamebanana.com/mods/cats/{root}")}});
        if let Some(sub) = sub {
            r["_aSubCategory"] = json!({"_sName": format!("Cat {sub}"),
                "_sProfileUrl": format!("https://gamebanana.com/mods/cats/{sub}")});
        }
        r
    }

    fn body(records: Vec<Value>) -> Vec<u8> {
        json!({"_aMetadata": {"_nRecordCount": 120, "_bIsComplete": false}, "_aRecords": records})
            .to_string()
            .into_bytes()
    }

    fn rows(page: IndexPage) -> Vec<AddonRow> {
        match page.records {
            Records::Addons(rows) => rows,
            other @ (Records::Sounds(_) | Records::Mods(_) | Records::Maps(_)) => {
                panic!("{other:?}")
            }
        }
    }

    fn db(tmp: &tempfile::TempDir) -> Database {
        Database::open(&DataDir::at(tmp.path().join("data"))).unwrap()
    }

    /// (gb_id, section, rank, name) in id order.
    fn stored(db: &Database) -> Vec<(i64, String, i64, String)> {
        db.read(|c| {
            let mut s = c.prepare(
                "SELECT gb_id, section, download_rank, name FROM store_gb_addons ORDER BY gb_id",
            )?;
            let rows = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
            rows.collect()
        })
        .unwrap()
    }

    #[test]
    fn a_section_page_files_every_record_under_its_section_with_counts_and_tags() {
        let mut mature = record(2, 7951, None);
        mature["_sInitialVisibility"] = "warn".into();
        let page = parse_section_index(
            SKINS,
            &body(vec![
                record(1, 7951, Some(8001)),
                mature,
                record(3, 1644, None),
                json!({"_idRow": 0}),
            ]),
        )
        .unwrap();
        assert_eq!((page.total, page.more), (120, true));
        let rows = rows(page);
        assert_eq!(rows.len(), 3, "an odd root still counts toward the walk");
        assert!(rows.iter().all(|r| r.section == SKINS));
        let first = &rows[0];
        assert_eq!((first.view_count, first.date_modified), (40, 2001));
        assert_eq!(first.card.category_id, Some(8001));
        assert_eq!(first.card.tags, ["Pack"]);
        assert!(rows[1].card.mature);
    }

    #[test]
    fn a_newest_page_keeps_the_five_sections_and_files_each_by_its_root() {
        let mut rootless = record(5, 7951, None);
        rootless["_aRootCategory"] = Value::Null;
        let page = parse_newest_index(&body(vec![
            record(1, 7951, None),
            record(2, 5371, None),
            record(3, 1644, Some(1649)),
            record(4, 587, None),
            rootless,
        ]))
        .unwrap();
        let got: Vec<(u64, &str)> = rows(page)
            .iter()
            .map(|r| (r.card.id.get(), r.section.key()))
            .collect();
        assert_eq!(got, [(1, "skins"), (3, "guis"), (4, "textures")]);
    }

    #[test]
    fn a_ranked_upsert_ranks_by_page_position_and_moves_a_recategorised_item() {
        let tmp = tempfile::tempdir().unwrap();
        let db = db(&tmp);
        let page = rows(
            parse_section_index(
                SKINS,
                &body(vec![record(1, 7951, None), record(2, 7951, None)]),
            )
            .unwrap(),
        );
        db.write(|c| upsert_ranked(c, &page, 2, "t1")).unwrap();
        assert_eq!(
            stored(&db),
            [
                (1, "skins".to_owned(), 51, "addon_1".to_owned()),
                (2, "skins".to_owned(), 52, "addon_2".to_owned())
            ]
        );
        let tags: String = db
            .read(|c| {
                c.query_row(
                    "SELECT tags_json FROM store_gb_addons WHERE gb_id = 1",
                    [],
                    |r| r.get(0),
                )
            })
            .unwrap();
        assert_eq!(tags, r#"["Pack"]"#);
        let moved = rows(parse_section_index(GUIS, &body(vec![record(2, 1644, None)])).unwrap());
        db.write(|c| upsert_ranked(c, &moved, 1, "t2")).unwrap();
        assert_eq!(
            stored(&db)[1],
            (2, "guis".to_owned(), 1, "addon_2".to_owned())
        );
    }

    #[test]
    fn a_newest_upsert_appends_new_ids_per_section_and_keeps_known_ranks() {
        let tmp = tempfile::tempdir().unwrap();
        let db = db(&tmp);
        db.write(|c| {
            c.execute_batch(
                "INSERT INTO store_gb_addons (gb_id, section, name, download_rank, fetched_at) VALUES
                    (1, 'skins', 'old', 7, 't0'), (9, 'skins', 'x', 40, 't0');",
            )
        })
        .unwrap();
        let page = rows(
            parse_newest_index(&body(vec![
                record(20, 7951, None),
                record(1, 7951, None),
                record(21, 7951, None),
                record(22, 587, None),
            ]))
            .unwrap(),
        );
        let (all_known, new) = db.write(|c| upsert_newest(c, &page, "t1")).unwrap();
        assert!(!all_known);
        assert_eq!(new, 3, "20, 21 and 22 are new; 1 is known");
        assert_eq!(
            stored(&db),
            [
                (1, "skins".to_owned(), 7, "addon_1".to_owned()),
                (9, "skins".to_owned(), 40, "x".to_owned()),
                (20, "skins".to_owned(), 41, "addon_20".to_owned()),
                (21, "skins".to_owned(), 42, "addon_21".to_owned()),
                (22, "textures".to_owned(), 1, "addon_22".to_owned()),
            ]
        );
        let again = rows(
            parse_newest_index(&body(vec![record(20, 7951, None), record(22, 1644, None)]))
                .unwrap(),
        );
        assert_eq!(
            db.write(|c| upsert_newest(c, &again, "t2")).unwrap(),
            (true, 0)
        );
        assert_eq!(
            stored(&db)[4],
            (22, "guis".to_owned(), 1, "addon_22".to_owned()),
            "rank kept, section moved"
        );
        assert_eq!(
            db.write(|c| upsert_newest(c, &[], "t3")).unwrap(),
            (false, 0),
            "an empty page is not all known"
        );
    }

    #[test]
    fn replacing_a_sections_tree_leaves_the_other_sections() {
        let tmp = tempfile::tempdir().unwrap();
        let db = db(&tmp);
        let tree = |rows: &[(u32, &str, u32)]| -> Vec<TreeRow> {
            rows.iter()
                .map(|&(id, name, parent)| TreeRow {
                    id,
                    name: name.to_owned(),
                    parent,
                })
                .collect()
        };
        db.write(|c| {
            replace_section_categories(
                c,
                SKINS,
                &tree(&[(7962, "Scout", 7951), (8001, "Scattergun", 7962)]),
            )?;
            replace_section_categories(c, TEXTURES, &tree(&[(600, "Walls", 587)]))?;
            replace_section_categories(c, SKINS, &tree(&[(7960, "Soldier", 7951)]))
        })
        .unwrap();
        let got: Vec<(u32, String, u32, String)> = db
            .read(|c| {
                let mut s = c.prepare(
                    "SELECT category_id, name, parent_id, section FROM store_gb_addon_categories ORDER BY category_id",
                )?;
                let rows = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
                rows.collect()
            })
            .unwrap();
        assert_eq!(
            got,
            [
                (600, "Walls".to_owned(), 587, "textures".to_owned()),
                (7960, "Soldier".to_owned(), 7951, "skins".to_owned())
            ]
        );
    }

    #[tokio::test]
    async fn the_top_up_does_nothing_while_a_section_walk_holds_a_checkpoint() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = DataDir::at(tmp.path().join("data"));
        let client = StoreClient::new(
            Database::open(&dir).unwrap(),
            dir,
            crate::store::Endpoints::loopback("http://127.0.0.1:1"),
        );
        client
            .db
            .write(|c| {
                crate::store::sync::set_meta(c, "gb_addons_guis_sync_page", "3")?;
                crate::store::sync::set_meta(
                    c,
                    "gb_addons_guis_sync_start",
                    "2026-12-01T00:00:00.000000+00:00",
                )?;
                crate::store::sync::set_meta(c, "gb_addons_guis_sync_fetched", "100")
            })
            .unwrap();
        assert_eq!(top_up(&client).await.unwrap(), 0);
    }
}
