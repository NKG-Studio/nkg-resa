BEGIN IMMEDIATE;

CREATE TABLE IF NOT EXISTS nodes (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL CHECK (kind IN ('folder','group','tag','smart','board')),
    name TEXT NOT NULL CHECK (length(trim(name)) BETWEEN 1 AND 255),
    parent INTEGER REFERENCES nodes(id) ON DELETE SET NULL,
    color TEXT CHECK (length(color)=7 AND substr(color,1,1)='#'
                      AND substr(color,2) NOT GLOB '*[^0-9a-fA-F]*'),
    filter TEXT CHECK (json_valid(filter) AND json_type(filter)='object' OR filter IS NULL),
    CHECK ((kind='smart') = (filter IS NOT NULL)),
    CHECK (parent IS NULL OR (parent<>id AND kind IN ('folder','tag')))
) STRICT;
CREATE INDEX IF NOT EXISTS nodes_by_parent ON nodes(parent);
CREATE INDEX IF NOT EXISTS nodes_by_kind ON nodes(kind);

CREATE TRIGGER IF NOT EXISTS nodes_insert BEFORE INSERT ON nodes
WHEN new.parent IS NOT NULL BEGIN
    SELECT RAISE(ABORT,'分类只能放进分类，标签只能放进标签组') WHERE NOT EXISTS (
        SELECT 1 FROM nodes WHERE id=new.parent
        AND kind=CASE new.kind WHEN 'folder' THEN 'folder' WHEN 'tag' THEN 'group' END
    );
END;
CREATE TRIGGER IF NOT EXISTS nodes_update BEFORE UPDATE OF kind,parent ON nodes BEGIN
    SELECT RAISE(ABORT,'不能更改节点类型') WHERE old.kind<>new.kind;
    SELECT RAISE(ABORT,'分类只能放进分类，标签只能放进标签组') WHERE new.parent IS NOT NULL
    AND NOT EXISTS (
        SELECT 1 FROM nodes WHERE id=new.parent
        AND kind=CASE new.kind WHEN 'folder' THEN 'folder' WHEN 'tag' THEN 'group' END
    );
    SELECT RAISE(ABORT,'不能把分类移到自身或子分类下') WHERE new.parent IS NOT NULL AND EXISTS (
        WITH RECURSIVE ancestors(id) AS (
            SELECT new.parent UNION ALL
            SELECT n.parent FROM nodes n JOIN ancestors a ON n.id=a.id WHERE n.parent IS NOT NULL
        ) SELECT 1 FROM ancestors WHERE id=new.id
    );
END;
CREATE TRIGGER IF NOT EXISTS nodes_delete BEFORE DELETE ON nodes BEGIN
    SELECT RAISE(ABORT,'至少保留一张画布') WHERE old.kind='board'
        AND NOT EXISTS (SELECT 1 FROM nodes WHERE kind='board' AND id<>old.id);
    -- Never silently broaden a saved search by dropping a referenced condition.
    SELECT RAISE(ABORT,'请先修改或删除引用该节点的智能分类') WHERE EXISTS (
        SELECT 1 FROM nodes WHERE kind='smart' AND (
            json_extract(filter,'$.folder')=old.id OR json_extract(filter,'$.board')=old.id
            OR old.id IN (SELECT value FROM json_each(filter,'$.tags'))
        )
    );
END;

CREATE TABLE IF NOT EXISTS item_meta (
    item INTEGER PRIMARY KEY REFERENCES items(id) ON DELETE CASCADE,
    favorite INTEGER NOT NULL DEFAULT 0 CHECK (favorite IN (0,1)),
    created INTEGER NOT NULL DEFAULT (unixepoch())
) STRICT;
CREATE TRIGGER IF NOT EXISTS item_meta_insert AFTER INSERT ON items BEGIN
    INSERT INTO item_meta(item) VALUES (new.id);
END;

CREATE TABLE IF NOT EXISTS links (
    item INTEGER NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    node INTEGER NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    PRIMARY KEY (item,node)
) STRICT, WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS links_by_node ON links(node);
CREATE TRIGGER IF NOT EXISTS links_insert BEFORE INSERT ON links BEGIN
    SELECT RAISE(ABORT,'只能关联分类或标签') WHERE NOT EXISTS (
        SELECT 1 FROM nodes WHERE id=new.node AND kind IN ('folder','tag')
    );
END;

CREATE TABLE IF NOT EXISTS placements (
    board INTEGER NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    item INTEGER NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    x REAL NOT NULL,
    y REAL NOT NULL,
    width REAL NOT NULL CHECK (width BETWEEN 80 AND 4096),
    yaw REAL NOT NULL DEFAULT 0.55,
    pitch REAL NOT NULL DEFAULT 0.31,
    PRIMARY KEY (board,item)
) STRICT, WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS placements_by_item ON placements(item);

CREATE TABLE IF NOT EXISTS edges (
    board INTEGER NOT NULL,
    source INTEGER NOT NULL,
    target INTEGER NOT NULL CHECK(target<>source),
    PRIMARY KEY(board,source,target),
    FOREIGN KEY(board,source) REFERENCES placements(board,item) ON DELETE CASCADE,
    FOREIGN KEY(board,target) REFERENCES placements(board,item) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS edges_by_target ON edges(board,target);
CREATE TRIGGER IF NOT EXISTS placements_insert BEFORE INSERT ON placements BEGIN
    SELECT RAISE(ABORT,'画布不存在') WHERE NOT EXISTS (
        SELECT 1 FROM nodes WHERE id=new.board AND kind='board'
    );
END;

-- The last board cannot be deleted. Only the very first board seeds the legacy
-- canvas; neither removing a card nor deleting this particular board resets it.
CREATE TEMP TRIGGER migrate_canvas AFTER INSERT ON main.nodes BEGIN
    INSERT INTO item_meta(item) SELECT id FROM items;
    INSERT INTO placements(board,item,x,y,width) SELECT new.id,id,x,y,width FROM items;
END;
INSERT INTO nodes(kind,name) SELECT 'board','默认画布' WHERE NOT EXISTS (SELECT 1 FROM nodes);
DROP TRIGGER temp.migrate_canvas;
COMMIT;
