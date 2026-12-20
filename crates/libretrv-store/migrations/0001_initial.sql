-- Schema version 1: accounts and their import state, imported profiles (characters, inventory,
-- collections, cornerstones), worlds, protected areas, chunk edits, profile snapshots and the audit log.
--
-- Conventions, enforced by libretrv-store:
--   * timestamps are RFC 3339 UTC text with a fixed six-digit fraction, so text order is time order;
--   * booleans are INTEGER 0/1; JSON columns hold compact JSON text;
--   * profile tables carry modified_locally: gameplay writes set it to 1, imports set it to 0, and the
--     admin re-import merge policy reads it.
-- No ticket, signature, password or session token is ever stored in any table.

CREATE TABLE accounts (
    id                  INTEGER PRIMARY KEY,
    glyph_account_id    TEXT    NOT NULL UNIQUE CHECK (length(glyph_account_id) > 0),
    display_name        TEXT,
    allowed             INTEGER NOT NULL DEFAULT 1 CHECK (allowed IN (0, 1)),
    import_state        TEXT    NOT NULL DEFAULT 'never'
                                CHECK (import_state IN ('never', 'armed', 'staged', 'imported')),
    -- Kind of the last applied import; NULL until the first import has been applied.
    import_kind         TEXT    CHECK (import_kind IN ('first', 'reimport')),
    -- Kind of the import waiting in import_staging; set exactly while import_state = 'staged'.
    staged_kind         TEXT    CHECK (staged_kind IN ('first', 'reimport')),
    imported_at         TEXT,
    imported_from_build TEXT,
    created_at          TEXT    NOT NULL,
    CHECK ((import_state = 'staged') = (staged_kind IS NOT NULL)),
    CHECK ((import_kind IS NULL) = (imported_at IS NULL)),
    -- Nothing has been applied yet exactly while the account is 'never' or 'staged' as a first import.
    CHECK ((imported_at IS NULL) = (import_state = 'never' OR staged_kind IS 'first'))
) STRICT;

CREATE TABLE characters (
    account_id       INTEGER NOT NULL REFERENCES accounts (id),
    class_id         INTEGER NOT NULL CHECK (class_id >= 0),
    level            INTEGER NOT NULL CHECK (level >= 0),
    xp               INTEGER NOT NULL CHECK (xp >= 0),
    prestige         INTEGER NOT NULL DEFAULT 0 CHECK (prestige >= 0),
    gear_json        TEXT    CHECK (gear_json IS NULL OR json_valid(gear_json)),
    modified_locally INTEGER NOT NULL DEFAULT 0 CHECK (modified_locally IN (0, 1)),
    PRIMARY KEY (account_id, class_id)
) STRICT;

CREATE TABLE inventory (
    account_id       INTEGER NOT NULL REFERENCES accounts (id),
    slot             INTEGER NOT NULL CHECK (slot >= 0),
    -- NULL marks a slot emptied in play: the row stays, so a merge cannot resurrect the item.
    item_blob        BLOB,
    modified_locally INTEGER NOT NULL DEFAULT 0 CHECK (modified_locally IN (0, 1)),
    PRIMARY KEY (account_id, slot)
) STRICT;

CREATE TABLE collections (
    account_id       INTEGER NOT NULL REFERENCES accounts (id),
    kind             TEXT    NOT NULL CHECK (length(kind) > 0),
    key              TEXT    NOT NULL CHECK (length(key) > 0),
    unlocked_at      TEXT,
    modified_locally INTEGER NOT NULL DEFAULT 0 CHECK (modified_locally IN (0, 1)),
    PRIMARY KEY (account_id, kind, key)
) STRICT;

CREATE TABLE profile_meta (
    account_id       INTEGER PRIMARY KEY REFERENCES accounts (id),
    active_class_id  INTEGER CHECK (active_class_id >= 0),
    extra_json       TEXT    CHECK (extra_json IS NULL OR json_valid(extra_json)),
    modified_locally INTEGER NOT NULL DEFAULT 0 CHECK (modified_locally IN (0, 1))
) STRICT;

CREATE TABLE cornerstones (
    account_id    INTEGER NOT NULL REFERENCES accounts (id),
    revision      INTEGER NOT NULL CHECK (revision > 0),
    voxel_blob    BLOB    NOT NULL,
    fixtures_json TEXT    CHECK (fixtures_json IS NULL OR json_valid(fixtures_json)),
    saved_at      TEXT    NOT NULL,
    PRIMARY KEY (account_id, revision)
) STRICT;

CREATE TABLE worlds (
    id         INTEGER PRIMARY KEY,
    name       TEXT    NOT NULL UNIQUE CHECK (length(name) > 0),
    kind       TEXT    NOT NULL CHECK (kind IN ('hub', 'adventure', 'cornerstone')),
    seed       INTEGER,
    profile_id TEXT,
    created_at TEXT    NOT NULL
) STRICT;

CREATE TABLE protected_areas (
    id         INTEGER PRIMARY KEY,
    world_id   INTEGER NOT NULL REFERENCES worlds (id),
    min_x      INTEGER NOT NULL,
    min_y      INTEGER NOT NULL,
    min_z      INTEGER NOT NULL,
    max_x      INTEGER NOT NULL,
    max_y      INTEGER NOT NULL,
    max_z      INTEGER NOT NULL,
    label      TEXT,
    created_at TEXT    NOT NULL,
    -- Bounds are inclusive on every axis.
    CHECK (min_x <= max_x AND min_y <= max_y AND min_z <= max_z)
) STRICT;

CREATE INDEX protected_areas_by_world ON protected_areas (world_id);

CREATE TABLE chunk_edits (
    world_id   INTEGER NOT NULL REFERENCES worlds (id),
    cx         INTEGER NOT NULL,
    cy         INTEGER NOT NULL,
    cz         INTEGER NOT NULL,
    edit_blob  BLOB    NOT NULL,
    rev        INTEGER NOT NULL CHECK (rev > 0),
    updated_at TEXT    NOT NULL,
    PRIMARY KEY (world_id, cx, cy, cz)
) STRICT;

CREATE TABLE import_staging (
    id           INTEGER PRIMARY KEY,
    account_id   INTEGER NOT NULL REFERENCES accounts (id),
    table_name   TEXT    NOT NULL
                         CHECK (table_name IN ('characters', 'inventory', 'collections', 'profile_meta', 'cornerstones')),
    row_json     TEXT    NOT NULL CHECK (json_valid(row_json)),
    captured_at  TEXT    NOT NULL,
    source_build TEXT
) STRICT;

CREATE INDEX import_staging_by_account ON import_staging (account_id);

CREATE TABLE profile_snapshots (
    id            INTEGER PRIMARY KEY,
    account_id    INTEGER NOT NULL REFERENCES accounts (id),
    taken_at      TEXT    NOT NULL,
    reason        TEXT    NOT NULL,
    snapshot_json TEXT    NOT NULL CHECK (json_valid(snapshot_json))
) STRICT;

CREATE INDEX profile_snapshots_by_account ON profile_snapshots (account_id, id);

CREATE TABLE audit_log (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    ts          TEXT    NOT NULL,
    actor_kind  TEXT    NOT NULL CHECK (actor_kind IN ('admin', 'server')),
    actor_uid   INTEGER,
    actor_pid   INTEGER NOT NULL,
    action      TEXT    NOT NULL CHECK (length(action) > 0),
    target      TEXT,
    before_hash TEXT,
    after_hash  TEXT,
    note        TEXT,
    -- Admin actors are identified by SO_PEERCRED uid; the server has none.
    CHECK ((actor_kind = 'admin') = (actor_uid IS NOT NULL))
) STRICT;

CREATE TRIGGER audit_log_no_update BEFORE UPDATE ON audit_log
BEGIN
    SELECT RAISE(ABORT, 'audit_log is append-only');
END;

CREATE TRIGGER audit_log_no_delete BEFORE DELETE ON audit_log
BEGIN
    SELECT RAISE(ABORT, 'audit_log is append-only');
END;

-- INSERT OR REPLACE / REPLACE deletes a conflicting row without firing delete triggers (unless
-- recursive_triggers is on), so an insert may never reuse an existing id.
CREATE TRIGGER audit_log_no_replace BEFORE INSERT ON audit_log
WHEN NEW.id IN (SELECT id FROM audit_log)
BEGIN
    SELECT RAISE(ABORT, 'audit_log is append-only');
END;
