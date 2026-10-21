-- Schema version 4: the per-world protection switch. With protection on, a world's map data goes to
-- the clients as captured, so the hub's official protection holds (column owners, protected cells,
-- hard blocks; docs/research/protocol-map/mining.md section 2); off, troved sends it opened so that
-- every block can be mined. On by default: the official state.

ALTER TABLE worlds ADD COLUMN protection INTEGER NOT NULL DEFAULT 1 CHECK (protection IN (0, 1));
