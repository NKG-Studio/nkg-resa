PRAGMA journal_mode = WAL;
BEGIN IMMEDIATE;

CREATE TABLE IF NOT EXISTS items (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL CHECK (kind IN ('image', 'model', 'file', 'note')),
    name TEXT NOT NULL,
    text TEXT NOT NULL,
    x REAL NOT NULL,
    y REAL NOT NULL,
    width REAL NOT NULL,
    asset TEXT CHECK ((kind = 'note') = (asset IS NULL))
) STRICT;
CREATE INDEX IF NOT EXISTS by_asset ON items(asset) WHERE asset IS NOT NULL;

-- Keep the source text in one place. Moving cards must not reindex their text.
CREATE VIRTUAL TABLE IF NOT EXISTS terms USING fts5(
    name, text, kind, content='items', content_rowid='id', tokenize='trigram'
);
CREATE TRIGGER IF NOT EXISTS terms_insert AFTER INSERT ON items BEGIN
    INSERT INTO terms(rowid, name, text, kind) VALUES (new.id, new.name, new.text, new.kind);
END;
CREATE TRIGGER IF NOT EXISTS terms_update AFTER UPDATE OF name, text ON items
WHEN old.name <> new.name OR old.text <> new.text BEGIN
    INSERT INTO terms(terms, rowid, name, text, kind)
        VALUES ('delete', old.id, old.name, old.text, old.kind);
    INSERT INTO terms(rowid, name, text, kind) VALUES (new.id, new.name, new.text, new.kind);
END;

-- A crash after committing a deletion must not leave an untracked asset.
CREATE TABLE IF NOT EXISTS pending_deletes (asset TEXT PRIMARY KEY) STRICT;
CREATE TRIGGER IF NOT EXISTS items_delete AFTER DELETE ON items BEGIN
    INSERT INTO terms(terms, rowid, name, text, kind)
        VALUES ('delete', old.id, old.name, old.text, old.kind);
    INSERT OR IGNORE INTO pending_deletes(asset)
        SELECT old.asset WHERE old.asset IS NOT NULL
        AND NOT EXISTS (SELECT 1 FROM items WHERE asset = old.asset);
END;
COMMIT;
