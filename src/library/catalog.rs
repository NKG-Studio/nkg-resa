use super::*;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Filter {
    pub query: String,
    pub kind: String,
    pub folder: Option<i64>,
    pub tags: Vec<i64>,
    pub favorite: bool,
    pub unfiled: bool,
    pub days: Option<u32>,
    pub board: Option<i64>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Folder,
    Group,
    Tag,
    Smart,
    Board,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    #[serde(default)]
    pub id: i64,
    pub kind: Kind,
    pub name: String,
    #[serde(default)]
    pub parent: Option<i64>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub filter: Option<Filter>,
}
#[derive(Default, Serialize, Deserialize, Clone)]
#[serde(default, deny_unknown_fields)]
pub struct Changes {
    pub favorite: Option<bool>,
    pub add: Vec<i64>,
    pub remove: Vec<i64>,
    pub replace_folders: bool,
}
#[derive(Default, Serialize, Clone)]
pub struct Meta {
    pub favorite: bool,
    pub created: i64,
    pub links: Vec<i64>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Placement {
    pub board: i64,
    pub item: i64,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub angles: [f32; 2],
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Edge {
    pub board: i64,
    pub source: i64,
    pub target: i64,
}

impl Library {
    pub fn edges(&self, board: i64) -> Result<Vec<Edge>> {
        require_node(&self.db, board, Kind::Board)?;
        let mut stmt = self.db.prepare_cached(
            "SELECT source,target FROM edges WHERE board=? ORDER BY source,target",
        )?;
        Ok(stmt
            .query_map([board], |r| {
                Ok(Edge {
                    board,
                    source: r.get(0)?,
                    target: r.get(1)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub fn set_edge(&self, e: Edge, connected: bool) -> Result<()> {
        if e.source == e.target {
            return Err(Error::Invalid("不能连接卡片自身"));
        }
        let sql = if connected {
            "INSERT INTO edges(board,source,target) VALUES(?,?,?) ON CONFLICT DO NOTHING"
        } else {
            "DELETE FROM edges WHERE board=? AND source=? AND target=?"
        };
        self.db.execute(sql, params![e.board, e.source, e.target])?;
        Ok(())
    }
}

impl Kind {
    fn key(&self) -> &'static str {
        match self {
            Self::Folder => "folder",
            Self::Group => "group",
            Self::Tag => "tag",
            Self::Smart => "smart",
            Self::Board => "board",
        }
    }
}

fn require_node(db: &Connection, id: i64, kind: Kind) -> Result<()> {
    if !db
        .prepare_cached("SELECT 1 FROM nodes WHERE id=? AND kind=?")?
        .exists(params![id, kind.key()])?
    {
        return Err(Error::Invalid("节点不存在或类型不符"));
    }
    Ok(())
}

impl Filter {
    fn validate(&self, db: &Connection) -> Result<()> {
        if !matches!(self.kind.as_str(), "" | "image" | "model" | "note" | "file") {
            return Err(Error::Invalid("未知素材类型"));
        }
        if self.days == Some(0) {
            return Err(Error::Invalid("最近天数必须大于 0"));
        }
        if let Some(folder) = self.folder {
            if self.unfiled {
                return Err(Error::Invalid("不能同时指定分类和未分类"));
            }
            require_node(db, folder, Kind::Folder)?;
        }
        if let Some(board) = self.board {
            require_node(db, board, Kind::Board)?;
        }
        for &tag in &self.tags {
            require_node(db, tag, Kind::Tag)?;
        }
        Search::parse(&self.query)?;
        Ok(())
    }
}

impl Library {
    pub fn nodes(&self) -> Result<Vec<Node>> {
        let mut stmt = self
            .db
            .prepare("SELECT id,kind,name,parent,color,filter FROM nodes ORDER BY id")?;
        let mut rows = stmt.query([])?;
        let mut nodes = Vec::new();
        while let Some(row) = rows.next()? {
            let kind = match row.get_ref(1)?.as_str().map_err(rusqlite::Error::from)? {
                "folder" => Kind::Folder,
                "group" => Kind::Group,
                "tag" => Kind::Tag,
                "smart" => Kind::Smart,
                "board" => Kind::Board,
                _ => return Err(Error::Invalid("未知节点类型")),
            };
            let filter = row
                .get_ref(5)?
                .as_str_or_null()
                .map_err(rusqlite::Error::from)?
                .map(serde_json::from_str)
                .transpose()?;
            nodes.push(Node {
                id: row.get(0)?,
                kind,
                name: row.get(2)?,
                parent: row.get(3)?,
                color: row.get(4)?,
                filter,
            });
        }
        Ok(nodes)
    }

    pub fn put_node(&mut self, mut node: Node) -> Result<Node> {
        node.name = clean_name(node.name)?;
        if node.color.as_deref().is_some_and(|color| {
            color.len() != 7
                || !color.starts_with('#')
                || !color[1..].bytes().all(|b| b.is_ascii_hexdigit())
        }) {
            return Err(Error::Invalid("颜色应为 #RRGGBB"));
        }
        if (node.kind == Kind::Smart) != node.filter.is_some() {
            return Err(Error::Invalid("只有智能分类需要筛选条件"));
        }
        // Validate and persist references under the same writer lock as deletion.
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(filter) = &node.filter {
            filter.validate(&tx)?;
        }
        let filter = node
            .filter
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        if node.id == 0 {
            node.id = tx.query_row(
                "INSERT INTO nodes(kind,name,parent,color,filter) VALUES (?,?,?,?,?) RETURNING id",
                params![node.kind.key(), node.name, node.parent, node.color, filter],
                |row| row.get(0),
            )?;
        } else if tx.execute(
            "UPDATE nodes SET kind=?,name=?,parent=?,color=?,filter=? WHERE id=?",
            params![
                node.kind.key(),
                node.name,
                node.parent,
                node.color,
                filter,
                node.id
            ],
        )? == 0
        {
            return Err(Error::NotFound);
        }
        tx.commit()?;
        Ok(node)
    }

    pub fn delete_node(&mut self, id: i64) -> Result<()> {
        if self.db.execute("DELETE FROM nodes WHERE id=?", [id])? == 0 {
            return Err(Error::NotFound);
        }
        Ok(())
    }

    pub fn organize(&mut self, items: &[i64], changes: &Changes) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        {
            if !changes.remove.is_empty() {
                let additions: HashSet<_> = changes.add.iter().copied().collect();
                if changes.remove.iter().any(|id| additions.contains(id)) {
                    return Err(Error::Invalid("不能同时添加和移除同一关联"));
                }
            }
            let mut valid =
                tx.prepare("SELECT 1 FROM nodes WHERE id=? AND kind IN ('folder','tag')")?;
            for &node in changes.add.iter().chain(&changes.remove) {
                if !valid.exists([node])? {
                    return Err(Error::Invalid("关联目标必须是已有分类或标签"));
                }
            }
            let mut exists = tx.prepare("SELECT 1 FROM item_meta WHERE item=?")?;
            let mut favorite = tx.prepare("UPDATE item_meta SET favorite=? WHERE item=?")?;
            let mut clear=tx.prepare("DELETE FROM links WHERE item=? AND EXISTS (SELECT 1 FROM nodes WHERE id=links.node AND kind='folder')")?;
            let mut remove = tx.prepare("DELETE FROM links WHERE item=? AND node=?")?;
            let mut add =
                tx.prepare("INSERT INTO links(item,node) VALUES (?,?) ON CONFLICT DO NOTHING")?;
            for &item in items {
                let found = match changes.favorite {
                    Some(value) => favorite.execute(params![value, item])? != 0,
                    None => exists.exists([item])?,
                };
                if !found {
                    return Err(Error::NotFound);
                }
                if changes.replace_folders {
                    clear.execute([item])?;
                }
                for &node in &changes.remove {
                    remove.execute([item, node])?;
                }
                for &node in &changes.add {
                    add.execute([item, node])?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn metadata(&self) -> Result<HashMap<i64, Meta>> {
        let mut stmt = self.db.prepare(
            "SELECT m.item,m.favorite,m.created,l.node FROM item_meta m
            LEFT JOIN links l ON l.item=m.item ORDER BY m.item,l.node",
        )?;
        let mut rows = stmt.query([])?;
        let mut map = HashMap::new();
        while let Some(row) = rows.next()? {
            let meta = map.entry(row.get(0)?).or_insert(Meta {
                favorite: row.get(1)?,
                created: row.get(2)?,
                links: Vec::new(),
            });
            if let Some(node) = row.get(3)? {
                meta.links.push(node);
            }
        }
        Ok(map)
    }

    pub fn placements(&self, board: Option<i64>) -> Result<Vec<Placement>> {
        let mut stmt = self.db.prepare(if board.is_some() {
            "SELECT board,item,x,y,width,yaw,pitch FROM placements WHERE board=? ORDER BY item"
        } else {
            "SELECT board,item,x,y,width,yaw,pitch FROM placements ORDER BY board,item"
        })?;
        if let Some(id) = board {
            require_node(&self.db, id, Kind::Board)?;
        }
        let rows = stmt.query_map(rusqlite::params_from_iter(board), |row| {
            Ok(Placement {
                board: row.get(0)?,
                item: row.get(1)?,
                x: row.get(2)?,
                y: row.get(3)?,
                width: row.get(4)?,
                angles: [row.get(5)?, row.get(6)?],
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn board_cards(&self, board: i64) -> Result<Vec<(Card, [f32; 2])>> {
        require_node(&self.db, board, Kind::Board)?;
        let mut stmt = self.db.prepare(
            "SELECT i.id,i.kind,i.name,i.text,p.x,p.y,p.width,i.asset,p.yaw,p.pitch
            FROM placements p JOIN items i ON i.id=p.item WHERE p.board=? ORDER BY p.item",
        )?;
        let mut rows = stmt.query([board])?;
        let mut cards = Vec::new();
        while let Some(row) = rows.next()? {
            cards.push((self.read_card(row)?, [row.get(8)?, row.get(9)?]));
        }
        Ok(cards)
    }

    pub fn place(&mut self, placements: &[Placement]) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        {
            let mut save=tx.prepare("INSERT INTO placements(board,item,x,y,width,yaw,pitch) VALUES (?,?,?,?,?,?,?)
                ON CONFLICT(board,item) DO UPDATE SET x=excluded.x,y=excluded.y,width=excluded.width,
                yaw=excluded.yaw,pitch=excluded.pitch")?;
            for p in placements {
                position(p.x, p.y)?;
                if !(80.0..=4096.0).contains(&p.width) {
                    return Err(Error::Invalid("宽度范围为 80 到 4096"));
                }
                if !p.angles.iter().all(|angle| angle.is_finite()) {
                    return Err(Error::Invalid("模型视角无效"));
                }
                save.execute(params![
                    p.board,
                    p.item,
                    p.x,
                    p.y,
                    p.width,
                    p.angles[0],
                    p.angles[1]
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn unplace(&mut self, board: i64, items: &[i64]) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        {
            let mut remove = tx.prepare("DELETE FROM placements WHERE board=? AND item=?")?;
            for &item in items {
                if remove.execute([board, item])? == 0 {
                    return Err(Error::NotFound);
                }
            }
        }
        tx.commit()?;
        Ok(())
    }
}

// All inputs are sorted and unique. Intersect in place instead of building a
// hash set of the whole library for each condition.
fn intersect(ids: &mut Option<Vec<i64>>, next: Vec<i64>) {
    let Some(ids) = ids else {
        *ids = Some(next);
        return;
    };
    let mut remaining = next.as_slice();
    ids.retain(|id| {
        while remaining.first().is_some_and(|n| n < id) {
            remaining = &remaining[1..];
        }
        remaining.first() == Some(id)
    });
}

impl Library {
    fn matching_ids(&self, sql: &str, args: impl rusqlite::Params) -> Result<Vec<i64>> {
        let mut stmt = self.db.prepare_cached(sql)?;
        Ok(stmt
            .query_map(args, |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn filter_ids(&self, filter: &Filter) -> Result<Vec<i64>> {
        filter.validate(&self.db)?;
        let mut ids = None;
        if let Some(board) = filter.board {
            ids = Some(self.matching_ids(
                "SELECT item FROM placements WHERE board=? ORDER BY item",
                [board],
            )?);
        }
        if let Some(folder) = filter.folder {
            intersect(
                &mut ids,
                self.matching_ids(
                    "WITH RECURSIVE subtree(id) AS (
                SELECT ? UNION ALL SELECT n.id FROM nodes n JOIN subtree s ON n.parent=s.id
            ) SELECT DISTINCT item FROM links WHERE node IN subtree ORDER BY item",
                    [folder],
                )?,
            );
        }
        for &tag in &filter.tags {
            intersect(
                &mut ids,
                self.matching_ids("SELECT item FROM links WHERE node=? ORDER BY item", [tag])?,
            );
        }
        if filter.favorite || filter.days.is_some() {
            intersect(
                &mut ids,
                self.matching_ids(
                    "SELECT item FROM item_meta WHERE favorite>=?1
                AND (?2 IS NULL OR created>=unixepoch()-?2*86400) ORDER BY item",
                    params![filter.favorite, filter.days],
                )?,
            );
        }
        if filter.unfiled {
            intersect(
                &mut ids,
                self.matching_ids(
                    "SELECT item FROM item_meta WHERE item NOT IN (
                SELECT l.item FROM links l JOIN nodes n ON n.id=l.node WHERE n.kind='folder'
            ) ORDER BY item",
                    [],
                )?,
            );
        }
        if !filter.kind.is_empty() {
            intersect(
                &mut ids,
                self.matching_ids(
                    "SELECT id FROM items WHERE kind=? ORDER BY id",
                    [&filter.kind],
                )?,
            );
        }
        if !filter.query.trim().is_empty() && ids.as_ref().is_none_or(|v| !v.is_empty()) {
            self.intersect_search(&mut ids, &filter.query)?;
        }
        match ids {
            Some(ids) => Ok(ids),
            None => self.search_ids(""),
        }
    }

    fn intersect_search(&self, ids: &mut Option<Vec<i64>>, query: &str) -> Result<()> {
        // Fold Unicode in Rust: SQLite lower() only handles ASCII. A word can
        // match either asset text or any ancestor of a linked node/board.
        let mut stmt = self
            .db
            .prepare("SELECT id,name FROM nodes WHERE kind<>'smart'")?;
        let names = stmt
            .query_map([], |row| {
                let name = row.get_ref(1)?.as_str()?.to_lowercase();
                Ok((row.get::<_, i64>(0)?, name))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut plain = String::new();
        let mut matched = Vec::new();
        for word in query.split_whitespace() {
            let folded = word.to_lowercase();
            matched.clear();
            matched.extend(
                names
                    .iter()
                    .filter_map(|(id, name)| name.contains(&folded).then_some(*id)),
            );
            if matched.is_empty() {
                // Keep unrelated words in one FTS query / short-word scan.
                plain.push_str(word);
                plain.push(' ');
                continue;
            }
            let mut hits=self.matching_ids("WITH RECURSIVE related(id) AS (
                    SELECT value FROM json_each(?) UNION SELECT n.id FROM nodes n JOIN related r ON n.parent=r.id
                ) SELECT item FROM links WHERE node IN related
                UNION SELECT item FROM placements WHERE board IN related ORDER BY item",[serde_json::to_string(&matched)?])?;
            hits.extend(self.search_ids(word)?);
            hits.sort_unstable();
            hits.dedup();
            intersect(ids, hits);
            if ids.as_ref().is_some_and(Vec::is_empty) {
                return Ok(());
            }
        }
        if !plain.is_empty() {
            intersect(ids, self.search_ids(plain.trim_end())?);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn node(kind: Kind, name: &str, parent: Option<i64>) -> Node {
        Node {
            id: 0,
            kind,
            name: name.into(),
            parent,
            color: None,
            filter: None,
        }
    }

    fn placement(board: i64, item: i64) -> Placement {
        Placement {
            board,
            item,
            x: 12.5,
            y: -10.,
            width: 220.,
            angles: [0.1, 0.2],
        }
    }

    #[test]
    fn legacy_canvas_is_copied_once_even_if_first_board_is_removed() -> Result<()> {
        let dir = tempdir()?;
        let old = Connection::open(dir.path().join("library.sqlite3"))?;
        old.execute_batch(include_str!("../schema.sql"))?;
        old.execute(
            "INSERT INTO items(kind,name,text,x,y,width) VALUES ('note','旧版','',-3.5,7,283)",
            [],
        )?;
        drop(old);
        let open = || Library::open(dir.path().into());
        let mut db = open()?;
        let first = db.nodes()?[0].id;
        let old = db.board_cards(first)?;
        let item = &old[0].0.item;
        assert_eq!((item.x, item.y, item.width), (-3.5, 7., 283.));
        db.unplace(first, &[item.id])?;
        let new = db.add_note("新版".into(), String::new())?.item;
        drop(db);
        let mut db = open()?;
        assert!(db.placements(None)?.is_empty());
        let meta = db.metadata()?;
        assert!(meta[&item.id].created > 0 && meta[&new.id].links.is_empty());
        let keep = db.put_node(node(Kind::Board, "新画布", None))?;
        db.delete_node(first)?;
        assert!(db.delete_node(keep.id).is_err());
        drop(db);
        let db = open()?;
        assert_eq!(db.nodes()?[0].id, keep.id);
        assert!(db.placements(None)?.is_empty());
        Ok(())
    }

    #[test]
    fn hierarchy_and_smart_references_survive_failed_edits() -> Result<()> {
        let dir = tempdir()?;
        let mut db = Library::open(dir.path().into())?;
        let root = db.put_node(node(Kind::Folder, "项目", None))?;
        let sub = db.put_node(node(Kind::Folder, "场景", Some(root.id)))?;
        let leaf = db.put_node(node(Kind::Folder, "森林", Some(sub.id)))?;
        assert!(
            db.put_node(Node {
                parent: Some(leaf.id),
                ..root.clone()
            })
            .is_err()
        );
        assert!(
            db.put_node(Node {
                kind: Kind::Group,
                ..root.clone()
            })
            .is_err()
        );
        assert!(db.put_node(node(Kind::Tag, "错位", Some(sub.id))).is_err());
        let mut smart = node(Kind::Smart, "本周场景", None);
        assert!(db.put_node(smart.clone()).is_err());
        smart.filter = Some(Filter {
            tags: vec![leaf.id],
            ..Default::default()
        });
        assert!(db.put_node(smart.clone()).is_err());
        smart.filter = Some(Filter {
            folder: Some(sub.id),
            days: Some(7),
            ..Default::default()
        });
        let smart = db.put_node(smart)?;
        assert!(db.delete_node(sub.id).is_err());
        assert_eq!(
            db.nodes()?
                .iter()
                .find(|n| n.id == smart.id)
                .unwrap()
                .filter,
            smart.filter
        );
        db.delete_node(smart.id)?;
        db.delete_node(sub.id)?;
        assert_eq!(
            db.nodes()?.iter().find(|n| n.id == leaf.id).unwrap().parent,
            None
        );
        Ok(())
    }

    #[test]
    fn search_matches_mixed_words_and_tracks_live_hierarchy() -> Result<()> {
        let dir = tempdir()?;
        let mut db = Library::open(dir.path().into())?;
        let board = db.put_node(node(Kind::Board, "场景图", None))?.id;
        let root = db.put_node(node(Kind::Folder, "Épique", None))?.id;
        let sub = db.put_node(node(Kind::Folder, "森林", Some(root)))?.id;
        let group = db.put_node(node(Kind::Group, "风格", None))?;
        let tag = db.put_node(node(Kind::Tag, "LowPoly", Some(group.id)))?.id;
        let other = db.put_node(node(Kind::Tag, "插画", None))?.id;
        let a = db.add_note("红杉".into(), "Ranger".into())?.item.id;
        let b = db.add_note("红杉".into(), "Ranger 风格".into())?.item.id;
        db.organize(
            &[a, b],
            &Changes {
                favorite: Some(true),
                add: vec![sub, tag],
                ..Default::default()
            },
        )?;
        db.organize(
            &[a],
            &Changes {
                add: vec![other],
                ..Default::default()
            },
        )?;
        db.place(&[placement(board, b), placement(board, a)])?;
        let mut filter = Filter {
            query: "Rang 红 épique LowPoly 场景图 风格".into(),
            kind: "note".into(),
            folder: Some(root),
            tags: vec![tag, other],
            favorite: true,
            days: Some(1),
            board: Some(board),
            ..Default::default()
        };
        assert_eq!(db.filter_ids(&filter)?, [a]);
        filter.tags.pop();
        assert_eq!(db.filter_ids(&filter)?, [a, b]);
        db.put_node(Node {
            name: "类型".into(),
            ..group
        })?;
        assert_eq!(db.filter_ids(&filter)?, [b]);
        db.organize(
            &[a],
            &Changes {
                replace_folders: true,
                ..Default::default()
            },
        )?;
        assert_eq!(
            db.filter_ids(&Filter {
                unfiled: true,
                tags: vec![tag],
                ..Default::default()
            })?,
            [a]
        );
        db.delete_node(tag)?;
        assert_eq!(db.metadata()?[&a].links, [other]);
        Ok(())
    }

    #[test]
    fn invalid_batches_roll_back_and_board_references_are_independent() -> Result<()> {
        let dir = tempdir()?;
        let mut db = Library::open(dir.path().into())?;
        let a = db.nodes()?[0].id;
        let b = db.put_node(node(Kind::Board, "B", None))?.id;
        let tag = db.put_node(node(Kind::Tag, "测试", None))?.id;
        let id = db.add_note("测试".into(), String::new())?.item.id;
        let changes = Changes {
            favorite: Some(true),
            add: vec![tag],
            ..Default::default()
        };
        assert!(db.organize(&[id, id + 1], &changes).is_err());
        let meta = db.metadata()?;
        assert!(!meta[&id].favorite && meta[&id].links.is_empty());
        db.place(&[placement(a, id), placement(b, id)])?;
        let changed = Placement {
            angles: [1., 0.],
            x: 72.,
            ..placement(a, id)
        };
        assert!(db.place(&[changed.clone(), placement(tag, id)]).is_err());
        assert_eq!(db.placements(Some(a))?[0].x, 12.5);
        db.place(&[changed])?;
        assert!(db.unplace(a, &[id, id + 1]).is_err());
        assert_eq!(db.board_cards(a)?[0].1, [1., 0.]);
        assert_eq!(db.board_cards(b)?[0].1, [0.1, 0.2]);
        db.delete_node(a)?;
        assert_eq!(db.placements(None)?[0].board, b);
        db.organize(&[id], &changes)?;
        db.delete(id)?;
        assert!(db.placements(None)?.is_empty());
        assert!(db.metadata()?.is_empty());
        Ok(())
    }
}
