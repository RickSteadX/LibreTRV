//! Schema migrations, tracked with `PRAGMA user_version`.

use rusqlite::Connection;
use tracing::info;

use crate::error::{Result, StoreError};

struct Migration {
    version: u32,
    file: &'static str,
    sql: &'static str,
}

macro_rules! migration {
    ($version:literal, $file:literal) => {
        Migration {
            version: $version,
            file: $file,
            sql: include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations/", $file)),
        }
    };
}

const MIGRATIONS: &[Migration] = &[
    migration!(1, "0001_initial.sql"),
    migration!(2, "0002_world_pvp.sql"),
    migration!(3, "0003_placed_objects.sql"),
    migration!(4, "0004_world_protection.sql"),
    migration!(5, "0005_items.sql"),
    migration!(6, "0006_world_tiers.sql"),
    migration!(7, "0007_chest_items.sql"),
    migration!(8, "0008_world_dungeons.sql"),
    migration!(9, "0009_dead_residents.sql"),
    migration!(10, "0010_object_items.sql"),
    migration!(11, "0011_cornerstone_slots.sql"),
    migration!(12, "0012_run_worlds.sql"),
    migration!(13, "0013_world_lifetimes.sql"),
    migration!(14, "0014_tower_arrivals.sql"),
    migration!(15, "0015_shop.sql"),
    migration!(16, "0016_claims.sql"),
    migration!(17, "0017_metrics.sql"),
    migration!(18, "0018_collections_earned.sql"),
    migration!(19, "0019_clubs.sql"),
    migration!(20, "0020_club_zones.sql"),
    migration!(21, "0021_club_chests.sql"),
    migration!(22, "0022_trading_market.sql"),
    migration!(23, "0023_sky_realm.sql"),
    migration!(24, "0024_minigame.sql"),
    migration!(25, "0025_geode_hub.sql"),
    migration!(26, "0026_auth.sql"),
    migration!(27, "0027_tutorial.sql"),
    migration!(28, "0028_signup.sql"),
    migration!(29, "0029_club_zone_builders.sql"),
    migration!(30, "0030_club_fixture_auto_pay.sql"),
    migration!(31, "0031_club_progress.sql"),
    migration!(32, "0032_club_fixtures.sql"),
    migration!(33, "0033_club_heroes.sql"),
    migration!(34, "0034_club_gaps.sql"),
    migration!(35, "0035_world_terraforms.sql"),
    migration!(36, "0036_friends.sql"),
    migration!(37, "0037_moderation.sql"),
    migration!(38, "0038_titles.sql"),
    migration!(39, "0039_renames.sql"),
    migration!(40, "0040_world_garden.sql"),
    migration!(41, "0041_moderation_record.sql"),
    migration!(42, "0042_world_likes.sql"),
    migration!(43, "0043_item_ledger.sql"),
    migration!(44, "0044_codes.sql"),
    migration!(45, "0045_club_world_text_id.sql"),
    migration!(46, "0046_contest_standings.sql"),
    migration!(47, "0047_delve_world.sql"),
    migration!(48, "0048_geode_cave.sql"),
    migration!(49, "0049_board_scores_by_account.sql"),
    migration!(50, "0050_object_tilts.sql"),
];

/// Schema version produced by the newest embedded migration.
pub(crate) fn latest_version() -> u32 {
    MIGRATIONS.last().map_or(0, |migration| migration.version)
}

/// Current `user_version` of the database.
pub(crate) fn current_version(conn: &Connection) -> Result<u32> {
    Ok(conn.pragma_query_value(None, "user_version", |row| row.get(0))?)
}

/// Brings the schema up to [`latest_version`] and returns it.
pub(crate) fn run(conn: &mut Connection) -> Result<u32> {
    let found = current_version(conn)?;
    let supported = latest_version();
    if found > supported {
        return Err(StoreError::SchemaTooNew { found, supported });
    }
    for migration in MIGRATIONS
        .iter()
        .filter(|migration| migration.version > found)
    {
        let tx = conn.transaction()?;
        tx.execute_batch(migration.sql)?;
        tx.pragma_update(None, "user_version", migration.version)?;
        let violations: i64 =
            tx.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |row| {
                row.get(0)
            })?;
        if violations > 0 {
            return Err(StoreError::MigrationIntegrity {
                version: migration.version,
                violations,
            });
        }
        tx.commit()?;
        info!(
            version = migration.version,
            file = migration.file,
            "applied schema migration"
        );
    }
    Ok(supported)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Store;

    #[test]
    fn migrations_are_contiguous() {
        for (index, migration) in MIGRATIONS.iter().enumerate() {
            let expected = u32::try_from(index + 1).unwrap();
            assert_eq!(migration.version, expected);
            assert!(
                migration.file.starts_with(&format!("{expected:04}_"))
                    && migration.file.ends_with(".sql"),
                "{} does not match NNNN_name.sql for version {expected}",
                migration.file
            );
        }
    }

    #[test]
    fn embeds_every_sql_file() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
        let mut on_disk: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.ends_with(".sql"))
            .collect();
        on_disk.sort();
        let embedded: Vec<&str> = MIGRATIONS.iter().map(|migration| migration.file).collect();
        assert_eq!(on_disk, embedded);
    }

    #[test]
    fn fresh_db_reaches_latest() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(store.schema_version().unwrap(), latest_version());
        let mut tables: Vec<String> = store
            .conn
            .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        tables.sort();
        assert_eq!(
            tables,
            [
                "account_entitlements",
                "account_logins",
                "account_notes",
                "accounts",
                "address_bans",
                "audit_log",
                "auth_codes",
                "auth_settings",
                "auth_tickets",
                "board_scores",
                "characters",
                "chest_items",
                "chunk_edits",
                "claims",
                "club_accounts",
                "club_blocks",
                "club_chest_items",
                "club_donations",
                "club_fixtures",
                "club_heroes",
                "club_log",
                "club_members",
                "club_ranks",
                "club_vaults",
                "club_zone_builders",
                "club_zones",
                "clubs",
                "code_redemptions",
                "collections",
                "contest_standings",
                "cornerstone_slots",
                "cornerstones",
                "dead_residents",
                "friends",
                "import_staging",
                "inventory",
                "item_ledger",
                "items",
                "lb_state",
                "login_addresses",
                "market_listings",
                "market_log",
                "name_colours",
                "placed_objects",
                "player_metrics",
                "profile_meta",
                "profile_snapshots",
                "protected_areas",
                "referrals",
                "sanctions",
                "server_settings",
                "spam_reports",
                "titles",
                "tower_arrivals",
                "trade_log",
                "wallet_ledger",
                "wallets",
                "world_dungeons",
                "world_garden",
                "world_likes",
                "world_terraforms",
                "worlds",
            ]
        );
        let mut triggers: Vec<String> = store
            .conn
            .prepare(
                "SELECT name FROM sqlite_schema WHERE type = 'trigger' AND tbl_name = 'audit_log' ORDER BY name",
            )
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        triggers.sort();
        assert_eq!(
            triggers,
            [
                "audit_log_no_delete",
                "audit_log_no_replace",
                "audit_log_no_update"
            ]
        );
    }

    #[test]
    fn old_world_keeps_protection() {
        let mut conn = Connection::open_in_memory().unwrap();
        for migration in MIGRATIONS.iter().filter(|migration| migration.version <= 3) {
            conn.execute_batch(migration.sql).unwrap();
            conn.pragma_update(None, "user_version", migration.version)
                .unwrap();
        }
        conn.execute(
            "INSERT INTO worlds (name, kind, created_at) VALUES ('hub', 'hub', '2026-10-21T00:00:00Z')",
            [],
        )
        .unwrap();
        assert_eq!(run(&mut conn).unwrap(), latest_version());
        let protection: i64 = conn
            .query_row(
                "SELECT protection FROM worlds WHERE name = 'hub'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(protection, 1, "the official state");
        assert!(
            conn.execute("UPDATE worlds SET protection = 2", [])
                .is_err(),
            "a switch is 0 or 1"
        );
    }

    /// Version 50 turns the objects players placed by the building tool's count, and no other.
    #[test]
    fn old_objects_face_as_placed() {
        let mut conn = Connection::open_in_memory().unwrap();
        for migration in MIGRATIONS
            .iter()
            .filter(|migration| migration.version <= 49)
        {
            conn.execute_batch(migration.sql).unwrap();
            conn.pragma_update(None, "user_version", migration.version)
                .unwrap();
        }
        conn.execute(
            "INSERT INTO worlds (name, kind, created_at) VALUES ('hub', 'hub', '2026-10-21T00:00:00Z')",
            [],
        )
        .unwrap();
        for (x, item) in [(0, Some("placeable/zq")), (4, None)] {
            for turns in 0..4 {
                conn.execute(
                    "INSERT INTO placed_objects (world_id, path, x, y, z, rotation, created_at, item)
                     VALUES (1, 'placeable/zq', ?1, 0, 0, ?2, '2026-10-21T00:00:00Z', ?3)",
                    rusqlite::params![x + turns, turns, item],
                )
                .unwrap();
            }
        }
        assert_eq!(run(&mut conn).unwrap(), latest_version());
        let turned: Vec<(u8, u8)> = conn
            .prepare("SELECT rotation, tilt FROM placed_objects ORDER BY x")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let rotations: Vec<u8> = turned.iter().map(|&(rotation, _)| rotation).collect();
        assert_eq!(rotations, [2, 1, 0, 3, 0, 1, 2, 3]);
        assert!(turned.iter().all(|&(_, tilt)| tilt == 0));
    }

    #[test]
    fn old_store_gains_items_table() {
        let mut conn = Connection::open_in_memory().unwrap();
        for migration in MIGRATIONS.iter().filter(|migration| migration.version <= 4) {
            conn.execute_batch(migration.sql).unwrap();
            conn.pragma_update(None, "user_version", migration.version)
                .unwrap();
        }
        conn.execute(
            "INSERT INTO accounts (glyph_account_id, created_at) VALUES ('test-glyph-0001', '2026-10-21T00:00:00Z')",
            [],
        )
        .unwrap();
        assert_eq!(run(&mut conn).unwrap(), latest_version());
        let rows: i64 = conn
            .query_row("SELECT count(*) FROM items", [], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 0);
        let insert = |count: i64, prefab: &str| {
            conn.execute(
                "INSERT INTO items (account_id, container, slot, prefab, count) VALUES (1, 203, 0, ?1, ?2)",
                rusqlite::params![prefab, count],
            )
        };
        assert!(insert(0, "item/zq").is_err(), "a count is at least 1");
        assert!(insert(1, "").is_err(), "a prefab is named");
        insert(1, "item/zq").unwrap();
    }

    #[test]
    fn old_worlds_get_no_tier() {
        let mut conn = Connection::open_in_memory().unwrap();
        for migration in MIGRATIONS.iter().filter(|migration| migration.version <= 5) {
            conn.execute_batch(migration.sql).unwrap();
            conn.pragma_update(None, "user_version", migration.version)
                .unwrap();
        }
        conn.execute(
            "INSERT INTO worlds (name, kind, seed, created_at) VALUES ('zq-old', 'adventure', 7, '2026-10-21T00:00:00Z')",
            [],
        )
        .unwrap();
        assert_eq!(run(&mut conn).unwrap(), latest_version());
        let (tier, recipe): (Option<i64>, Option<i64>) = conn
            .query_row(
                "SELECT tier, recipe FROM worlds WHERE name = 'zq-old'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!((tier, recipe), (None, None));
        let insert = |name: &str, tier: i64, recipe: i64| {
            conn.execute(
                "INSERT INTO worlds (name, kind, seed, created_at, tier, recipe) VALUES (?1, 'adventure', 1, '2026-10-26T00:00:00Z', ?2, ?3)",
                rusqlite::params![name, tier, recipe],
            )
        };
        assert!(insert("zq-a", 16, 1).is_err(), "a tier is 0 to 15");
        assert!(
            insert("zq-b", 3, 0).is_err(),
            "a recipe version is at least 1"
        );
        insert("zq-c", 3, 1).unwrap();
        insert("zq-d", 3, 1).unwrap();
        insert("zq-e", 15, 1).unwrap();
    }

    #[test]
    fn old_worlds_survive_kind_widening() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        for migration in MIGRATIONS
            .iter()
            .filter(|migration| migration.version <= 11)
        {
            conn.execute_batch(migration.sql).unwrap();
            conn.pragma_update(None, "user_version", migration.version)
                .unwrap();
        }
        conn.execute_batch(
            "INSERT INTO worlds (name, kind, created_at) VALUES ('zq-hub', 'hub', '2026-10-21T00:00:00Z');
             INSERT INTO protected_areas (world_id, min_x, min_y, min_z, max_x, max_y, max_z, created_at)
                 VALUES (1, 0, 0, 0, 1, 1, 1, '2026-10-21T00:00:00Z');",
        )
        .unwrap();
        assert_eq!(run(&mut conn).unwrap(), latest_version());
        let counts = "SELECT (SELECT count(*) FROM worlds), (SELECT count(*) FROM protected_areas)";
        let counts = conn.query_row(counts, [], |row| Ok((row.get(0)?, row.get(1)?)));
        assert_eq!(counts.unwrap(), (1i64, 1i64));
        conn.execute(
            "INSERT INTO worlds (name, kind, created_at) VALUES ('zq-run', 'run', '2026-11-02T00:00:00Z')",
            [],
        )
        .unwrap();
        assert!(
            conn.execute("DELETE FROM worlds WHERE name = 'zq-hub'", [])
                .is_err(),
            "its area still names it"
        );
    }

    #[test]
    fn v17_drops_removed_collectables() {
        let conn = Connection::open_in_memory().unwrap();
        for migration in MIGRATIONS.iter().filter(|m| m.version <= 17) {
            conn.execute_batch(migration.sql).unwrap();
            conn.pragma_update(None, "user_version", migration.version)
                .unwrap();
        }
        conn.execute_batch(
            r#"INSERT INTO accounts (glyph_account_id, created_at) VALUES ('test-glyph-0018', '2026-11-23T00:00:00Z');
               INSERT INTO profile_meta (account_id, extra_json)
                   VALUES (1, '{"collections_removed": ["collections/mount/zq"], "privilege": 0}');"#,
        )
        .unwrap();
        let mut store = Store::init(conn, crate::StoreOptions::default()).unwrap();
        let extra: String = (store.conn)
            .query_row("SELECT extra_json FROM profile_meta", [], |row| row.get(0))
            .unwrap();
        assert_eq!(extra, r#"{"privilege":0}"#);
        let marker = "migration18_collections_earned";
        assert!(store.profile().has_marker(marker).unwrap());
        let account = crate::AccountId(1);
        let work = crate::MarkerWork {
            rows: vec![(account, "mount".into(), "collections/mount/zq".into())],
            ..Default::default()
        };
        assert!(store.profile().take_marker(marker, &work).unwrap());
        assert!(!store.profile().take_marker(marker, &work).unwrap());
        assert!(!store.profile().has_marker(marker).unwrap());
        let rows = store.profile().collection_rows(account).unwrap();
        assert_eq!(rows, [("mount".into(), "collections/mount/zq".into())]);
    }

    #[test]
    fn v18_never_reuses_world_id() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        for migration in MIGRATIONS.iter().filter(|m| m.version <= 18) {
            conn.execute_batch(migration.sql).unwrap();
            conn.pragma_update(None, "user_version", migration.version)
                .unwrap();
        }
        conn.execute_batch(
            "INSERT INTO worlds (name, kind, created_at) VALUES ('zq-hub', 'hub', '2026-11-25T00:00:00Z');
             INSERT INTO worlds (name, kind, created_at) VALUES ('zq-run', 'run', '2026-11-25T00:00:00Z');
             DELETE FROM worlds WHERE name = 'zq-run';",
        )
        .unwrap();
        assert_eq!(run(&mut conn).unwrap(), latest_version());
        conn.execute(
            "INSERT INTO worlds (name, kind, created_at) VALUES ('zq-club', 'club', '2026-11-25T00:00:00Z')",
            [],
        )
        .unwrap();
        assert_eq!(conn.last_insert_rowid(), 3, "id 2 went with its run");
    }

    /// 0047 widens the kinds with 'delve' and keeps the likes, which would cascade on the drop.
    #[test]
    fn v46_keeps_likes_adds_delves() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        for migration in MIGRATIONS.iter().filter(|m| m.version <= 46) {
            conn.execute_batch(migration.sql).unwrap();
            conn.pragma_update(None, "user_version", migration.version)
                .unwrap();
        }
        conn.execute_batch(
            "INSERT INTO accounts (glyph_account_id, created_at) VALUES ('test-glyph-0047', '2026-12-08T00:00:00Z');
             INSERT INTO worlds (name, kind, created_at, overflow) VALUES ('zq-club', 'club', '2026-12-08T00:00:00Z', 1);
             INSERT INTO world_likes (account_id, world_id, liked_at) VALUES (1, 1, 7);",
        )
        .unwrap();
        assert_eq!(run(&mut conn).unwrap(), latest_version());
        let kept =
            "SELECT (SELECT count(*) FROM world_likes), (SELECT overflow FROM worlds WHERE id = 1)";
        let kept = conn.query_row(kept, [], |row| Ok((row.get(0)?, row.get(1)?)));
        assert_eq!(kept.unwrap(), (1i64, 1i64));
        conn.execute(
            "INSERT INTO worlds (name, kind, created_at) VALUES ('zq-delve', 'delve', '2026-12-08T00:00:00Z')",
            [],
        )
        .unwrap();
    }

    /// 0048 widens the kinds with 'geode_cave' and keeps the worlds, their likes and the id mark.
    #[test]
    fn v47_keeps_worlds_adds_geodes() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        for migration in MIGRATIONS.iter().filter(|m| m.version <= 47) {
            conn.execute_batch(migration.sql).unwrap();
            conn.pragma_update(None, "user_version", migration.version)
                .unwrap();
        }
        conn.execute_batch(
            "INSERT INTO accounts (glyph_account_id, created_at) VALUES ('test-glyph-0048', '2026-12-12T00:00:00Z');
             INSERT INTO worlds (name, kind, created_at, overflow) VALUES ('zq-club', 'club', '2026-12-12T00:00:00Z', 1);
             INSERT INTO worlds (name, kind, created_at) VALUES ('zq-delve', 'delve', '2026-12-12T00:00:00Z');
             INSERT INTO worlds (name, kind, created_at) VALUES ('zq-run', 'run', '2026-12-12T00:00:00Z');
             DELETE FROM worlds WHERE name = 'zq-run';
             INSERT INTO world_likes (account_id, world_id, liked_at) VALUES (1, 1, 7);",
        )
        .unwrap();
        assert_eq!(run(&mut conn).unwrap(), latest_version());
        let kept = "SELECT (SELECT count(*) FROM worlds), (SELECT count(*) FROM world_likes),
                           (SELECT overflow FROM worlds WHERE id = 1)";
        let kept = conn.query_row(kept, [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)));
        assert_eq!(kept.unwrap(), (2i64, 1i64, 1i64));
        conn.execute(
            "INSERT INTO worlds (name, kind, created_at) VALUES ('geode_cave_a-1', 'geode_cave', '2026-12-12T00:00:00Z')",
            [],
        )
        .unwrap();
        assert_eq!(conn.last_insert_rowid(), 4, "id 3 went with its run");
    }

    #[test]
    fn rerunning_is_a_no_op() {
        let mut store = Store::open_in_memory().unwrap();
        assert_eq!(run(&mut store.conn).unwrap(), latest_version());
        assert_eq!(current_version(&store.conn).unwrap(), latest_version());
    }

    #[test]
    fn newer_schema_is_refused() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "user_version", latest_version() + 1)
            .unwrap();
        let err = run(&mut conn).unwrap_err();
        assert!(matches!(err, StoreError::SchemaTooNew { found, supported }
            if found == latest_version() + 1 && supported == latest_version()));
    }
}
