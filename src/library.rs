use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Serialize, Serializer, ser::SerializeSeq};
use tempfile::{NamedTempFile, TempPath};

mod catalog;
pub use catalog::*;

const MAX_FILE: u64 = 1 << 30;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Invalid(&'static str),
    #[error("找不到条目或文件")]
    NotFound,
    #[error("文件超过 1 GiB")]
    TooLarge,
    #[error("文件读写失败：{0}")]
    Io(#[from] io::Error),
    #[error("素材库访问失败：{0}")]
    Database(#[from] rusqlite::Error),
    #[error("JSON 输出失败：{0}")]
    Json(#[from] serde_json::Error),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Clone, Serialize)]
pub struct Item {
    pub id: i64,
    pub kind: String,
    pub name: String,
    pub text: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
}

pub struct Card {
    pub item: Item,
    pub path: Option<PathBuf>,
}

#[derive(Serialize)]
struct Export<'a> {
    id: i64,
    kind: &'a str,
    name: &'a str,
    text: &'a str,
    path: Option<PathBuf>,
    favorite: bool,
    created: i64,
    links: Vec<&'a Node>,
    placements: &'a [Placement],
}

struct Search {
    indexed: String,
    short: Vec<(String, bool)>,
}

pub struct Library {
    db: Connection,
    assets: PathBuf,
}

fn position(x: f64, y: f64) -> Result<()> {
    if !x.is_finite() || !y.is_finite() {
        return Err(Error::Invalid("画布坐标无效"));
    }
    Ok(())
}

fn validate_text(text: &str) -> Result<()> {
    if text.contains('\0') || text.chars().count() > 100_000 {
        return Err(Error::Invalid("正文不能含空字符，最多 100000 字"));
    }
    Ok(())
}

fn clean_name(name: String) -> Result<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 255 {
        return Err(Error::Invalid("名称长度应为 1 到 255 个字符"));
    }
    if trimmed.contains(['/', '\\']) || trimmed.contains(char::is_control) {
        return Err(Error::Invalid("名称不能含路径分隔符或控制字符"));
    }
    if trimmed.len() == name.len() {
        Ok(name)
    } else {
        Ok(trimmed.to_owned())
    }
}

fn valid_extension(ext: &str) -> bool {
    (1..=24).contains(&ext.len()) && ext.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn extension(name: &str) -> &str {
    Path::new(name)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
}

fn format_for(ext: &str) -> (&'static str, f64) {
    match ext {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "avif" => ("image", 320.),
        "glb" | "obj" => ("model", 360.),
        _ => ("file", 240.),
    }
}

// Only validated content keys, never display names, may resolve to a storage path.
fn asset_path(dir: &Path, key: &str) -> Result<PathBuf> {
    if let Some((hash, ext)) = key.split_once('.')
        && hash.len() == 64
        && hash.bytes().all(|b| b.is_ascii_hexdigit())
        && valid_extension(ext)
    {
        return Ok(dir.join(key));
    }
    Err(io::Error::new(io::ErrorKind::InvalidData, "素材库中的文件标识无效").into())
}

fn stage(source: &Path, assets: &Path) -> Result<(TempPath, blake3::Hash, u64)> {
    let metadata = source.metadata()?;
    if !metadata.is_file() {
        return Err(Error::Invalid("只能导入普通文件"));
    }
    if metadata.len() > MAX_FILE {
        return Err(Error::TooLarge);
    }
    let mut file = fs::File::open(source)?;
    let mut temp = NamedTempFile::new_in(assets)?;
    let mut hash = blake3::Hasher::new();
    let mut size = 0;
    let mut buffer = [0; 64 * 1024];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        // The source may grow while it is being copied.
        size += n as u64;
        if size > MAX_FILE {
            return Err(Error::TooLarge);
        }
        hash.update(&buffer[..n]);
        temp.write_all(&buffer[..n])?;
    }
    if size == 0 {
        return Err(Error::Invalid("不能导入空文件"));
    }
    temp.as_file().sync_all()?;
    Ok((temp.into_temp_path(), hash.finalize(), size))
}

impl Library {
    pub fn open(root: PathBuf) -> Result<Self> {
        let assets = root.join("assets");
        fs::create_dir_all(&assets)?;
        let db = Connection::open(root.join("library.sqlite3"))?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        db.pragma_update(None, "foreign_keys", true)?;
        db.execute_batch(include_str!("schema.sql"))?;
        db.execute_batch(include_str!("catalog.sql"))?;
        let mut library = Self { db, assets };
        library.collect_unused()?;
        Ok(library)
    }

    pub fn snapshot(&self) -> Result<rusqlite::Transaction<'_>> {
        Ok(self.db.unchecked_transaction()?)
    }

    pub fn patch(&self, id: i64, name: Option<String>, text: Option<String>) -> Result<Item> {
        if name.is_none() && text.is_none() {
            return Err(Error::Invalid("请提供名称或正文"));
        }
        let tx = rusqlite::Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;
        let mut item = self.get(id)?.item;
        if let Some(name) = name {
            item.name = name;
        }
        if let Some(text) = text {
            item.text = text;
        }
        let updated = self.update(item)?;
        tx.commit()?;
        Ok(updated)
    }

    pub fn version(&self) -> Result<i64> {
        Ok(self
            .db
            .query_row("PRAGMA data_version", [], |row| row.get(0))?)
    }

    pub fn import_path(&mut self, path: &Path) -> Result<Card> {
        let (x, y) = (0., 0.);
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(Error::Invalid("文件名无效"))?;
        let name = clean_name(name.to_owned())?;
        let ext = extension(&name);
        let ext = if valid_extension(ext) { ext } else { "bin" }.to_ascii_lowercase();
        let (kind, width) = format_for(&ext);
        let (temp, hash, size) = stage(path, &self.assets)?;
        let key = format!("{hash}.{ext}");
        let path = self.assets.join(&key);
        // Serialize publication with other instances importing or releasing this same asset.
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let id = tx.query_row(
            "INSERT INTO items(kind,name,text,x,y,width,asset) VALUES (?,?, '',?,?,?,?) RETURNING id",
            params![kind, name, x, y, width, key],
            |row| row.get(0),
        )?;
        tx.execute("DELETE FROM pending_deletes WHERE asset=?", [&key])?;
        match temp.persist_noclobber(&path) {
            Ok(()) => (),
            Err(err) if err.error.kind() == io::ErrorKind::AlreadyExists => {
                let stored = path.symlink_metadata()?;
                if !stored.is_file() || stored.len() != size {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, "已有素材损坏").into());
                }
            }
            Err(err) => return Err(err.error.into()),
        }
        tx.commit()?;
        Ok(Card {
            item: Item {
                id,
                kind: kind.into(),
                name,
                text: String::new(),
                x,
                y,
                width,
            },
            path: Some(path),
        })
    }

    pub fn add_note(&self, name: String, text: String) -> Result<Card> {
        let name = clean_name(name)?;
        validate_text(&text)?;
        let (x, y, width) = (0., 0., 260.);
        let id = self.db.query_row(
            "INSERT INTO items(kind,name,text,x,y,width) VALUES ('note',?,?,0,0,?) RETURNING id",
            params![name, text, width],
            |row| row.get(0),
        )?;
        Ok(Card {
            item: Item {
                id,
                kind: "note".into(),
                name,
                text,
                x,
                y,
                width,
            },
            path: None,
        })
    }

    pub fn update(&self, mut item: Item) -> Result<Item> {
        item.name = clean_name(item.name)?;
        validate_text(&item.text)?;
        let previous: Option<String> = self
            .db
            .query_row(
                "SELECT name FROM items WHERE id=? AND asset IS NOT NULL AND name<>?",
                params![item.id, item.name],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(name) = previous
            && !extension(&name).eq_ignore_ascii_case(extension(&item.name))
        {
            return Err(Error::Invalid("不能更改素材的文件扩展名"));
        }
        item.kind = self
            .db
            .query_row(
                "UPDATE items SET name=?,text=? WHERE id=? RETURNING kind",
                params![item.name, item.text, item.id],
                |row| row.get(0),
            )
            .optional()?
            .ok_or(Error::NotFound)?;
        Ok(item)
    }

    pub fn delete(&mut self, id: i64) -> Result<()> {
        if self.db.execute("DELETE FROM items WHERE id=?", [id])? == 0 {
            return Err(Error::NotFound);
        }
        // The row is already gone. An in-use file may need to wait for the next launch.
        if let Err(err) = self.collect_unused() {
            eprintln!("清理素材失败：{err}");
        }
        Ok(())
    }

    fn collect_unused(&mut self) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let keys = tx
            .prepare("SELECT asset FROM pending_deletes")?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for key in keys {
            let path = asset_path(&self.assets, &key)?;
            match fs::remove_file(path) {
                Ok(()) => (),
                Err(err) if err.kind() == io::ErrorKind::NotFound => (),
                Err(err) => {
                    eprintln!("清理素材 {key} 失败：{err}");
                    continue;
                }
            }
            tx.execute("DELETE FROM pending_deletes WHERE asset=?", [&key])?;
        }
        tx.commit()?;
        Ok(())
    }

    fn read_card(&self, row: &rusqlite::Row<'_>) -> Result<Card> {
        let key = row
            .get_ref(7)?
            .as_str_or_null()
            .map_err(rusqlite::Error::from)?;
        Ok(Card {
            item: Item {
                id: row.get(0)?,
                kind: row.get(1)?,
                name: row.get(2)?,
                text: row.get(3)?,
                x: row.get(4)?,
                y: row.get(5)?,
                width: row.get(6)?,
            },
            path: key.map(|k| asset_path(&self.assets, k)).transpose()?,
        })
    }
    pub fn get(&self, id: i64) -> Result<Card> {
        let mut stmt = self
            .db
            .prepare_cached("SELECT id,kind,name,text,0,0,width,asset FROM items WHERE id=?")?;
        let mut rows = stmt.query([id])?;
        self.read_card(rows.next()?.ok_or(Error::NotFound)?)
    }
    pub fn cards(&self) -> Result<Vec<Card>> {
        let mut stmt = self
            .db
            .prepare("SELECT id,kind,name,text,0,0,width,asset FROM items ORDER BY id")?;
        let mut rows = stmt.query([])?;
        let mut cards = Vec::new();
        while let Some(row) = rows.next()? {
            cards.push(self.read_card(row)?);
        }
        Ok(cards)
    }

    pub fn search_ids(&self, query: &str) -> Result<Vec<i64>> {
        let search = Search::parse(query)?;
        // Stay on the index when no short terms require inspecting the actual text.
        if search.short.is_empty() {
            let mut stmt = self.db.prepare(if search.indexed.is_empty() {
                "SELECT id FROM items ORDER BY id"
            } else {
                "SELECT rowid FROM terms WHERE terms MATCH ? ORDER BY rowid"
            })?;
            let mut rows = search.query(&mut stmt)?;
            let mut ids = Vec::new();
            while let Some(row) = rows.next()? {
                ids.push(row.get(0)?);
            }
            return Ok(ids);
        }
        let mut stmt=self.db.prepare(if search.indexed.is_empty(){
            "SELECT id,kind,name,text FROM items ORDER BY id"
        }else{
            "SELECT id,kind,name,text FROM items WHERE id IN (SELECT rowid FROM terms WHERE terms MATCH ?) ORDER BY id"
        })?;
        let mut rows = search.query(&mut stmt)?;
        let mut ids = Vec::new();
        while let Some(row) = rows.next()? {
            let field = |i: usize| row.get_ref(i)?.as_str().map_err(rusqlite::Error::from);
            let fields = [field(1)?, field(2)?, field(3)?];
            if search.short.iter().all(|(word, fold)| {
                fields
                    .iter()
                    .any(|s| s.contains(word) || (*fold && s.to_lowercase().contains(word)))
            }) {
                ids.push(row.get(0)?);
            }
        }
        Ok(ids)
    }

    // Serialize borrowed SQLite values one row at a time, including for a full CLI export.
    pub fn write_json(&self, query: &str, out: impl Write) -> Result<()> {
        use std::collections::HashMap;
        let snapshot = self.snapshot()?;
        let ids = if query.trim().is_empty() {
            None
        } else {
            Some(self.filter_ids(&Filter {
                query: query.into(),
                ..Default::default()
            })?)
        };
        let nodes: HashMap<_, _> = self.nodes()?.into_iter().map(|n| (n.id, n)).collect();
        let mut json = serde_json::Serializer::new(out);
        let mut seq = json.serialize_seq(None)?;
        {
            let mut links = self
                .db
                .prepare("SELECT node FROM links WHERE item=? ORDER BY node")?;
            let mut positions = self.db.prepare(
                "SELECT board,x,y,width,yaw,pitch FROM placements WHERE item=? ORDER BY board",
            )?;
            let mut placements = Vec::new();
            let mut emit = |row: &rusqlite::Row<'_>| -> Result<()> {
                let id = row.get(0)?;
                let field = |i: usize| row.get_ref(i)?.as_str().map_err(rusqlite::Error::from);
                let key = row
                    .get_ref(4)?
                    .as_str_or_null()
                    .map_err(rusqlite::Error::from)?;
                let path = key.map(|k| asset_path(&self.assets, k)).transpose()?;
                let links = links
                    .query_map([id], |r| r.get::<_, i64>(0))?
                    .map(|n| nodes.get(&n?).ok_or(Error::NotFound))
                    .collect::<Result<Vec<_>>>()?;
                placements.clear();
                let mut refs = positions.query([id])?;
                while let Some(r) = refs.next()? {
                    placements.push(Placement {
                        board: r.get(0)?,
                        item: id,
                        x: r.get(1)?,
                        y: r.get(2)?,
                        width: r.get(3)?,
                        angles: [r.get(4)?, r.get(5)?],
                    });
                }
                seq.serialize_element(&Export {
                    id,
                    kind: field(1)?,
                    name: field(2)?,
                    text: field(3)?,
                    path,
                    favorite: row.get(5)?,
                    created: row.get(6)?,
                    links,
                    placements: &placements,
                })?;
                Ok(())
            };
            let sql = "SELECT id,kind,name,text,asset,favorite,created FROM items JOIN item_meta ON item=id";
            if let Some(ids) = ids {
                let mut stmt = self.db.prepare(&format!("{sql} WHERE id=?"))?;
                for id in ids {
                    let mut rows = stmt.query([id])?;
                    emit(rows.next()?.ok_or(Error::NotFound)?)?;
                }
            } else {
                let mut stmt = self.db.prepare(&format!("{sql} ORDER BY id"))?;
                let mut rows = stmt.query([])?;
                while let Some(row) = rows.next()? {
                    emit(row)?;
                }
            }
        }
        seq.end()?;
        snapshot.commit()?;
        Ok(())
    }
}

impl Search {
    fn parse(query: &str) -> Result<Self> {
        if query.len() > 4096 || query.contains('\0') {
            return Err(Error::Invalid("搜索内容过长或含空字符"));
        }
        let mut indexed = String::new();
        let mut short = Vec::new();
        for term in query.split_whitespace() {
            if term.chars().nth(2).is_none() {
                let fold = term.chars().any(|c| c.is_lowercase() || c.is_uppercase());
                short.push((term.to_lowercase(), fold));
            } else {
                // Quote every term: punctuation and FTS operators are user text.
                indexed.push('"');
                if term.contains('"') {
                    indexed.push_str(&term.replace('"', "\"\""));
                } else {
                    indexed.push_str(term);
                }
                indexed.push_str("\" ");
            }
        }
        Ok(Self { indexed, short })
    }

    fn query<'a>(
        &self,
        stmt: &'a mut rusqlite::Statement<'_>,
    ) -> rusqlite::Result<rusqlite::Rows<'a>> {
        if self.indexed.is_empty() {
            stmt.query([])
        } else {
            stmt.query([&self.indexed])
        }
    }
}

#[cfg(test)]
mod tests;
