use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize, Serializer, ser::SerializeSeq};
use tempfile::TempPath;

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
    #[error("后台任务失败：{0}")]
    Task(#[from] tokio::task::JoinError),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Serialize, Deserialize)]
pub struct Item<S = String> {
    pub id: i64,
    kind: S,
    name: S,
    text: S,
    x: f64,
    y: f64,
    width: f64,
}

#[derive(Serialize)]
struct Export<'a> {
    #[serde(flatten)]
    item: Item<&'a str>,
    path: Option<PathBuf>,
}

#[derive(Deserialize)]
pub struct Note {
    text: String,
    x: f64,
    y: f64,
}

#[derive(Deserialize)]
pub struct Import {
    name: String,
    x: f64,
    y: f64,
}

pub struct Asset {
    pub path: PathBuf,
    pub name: String,
    pub mime: &'static str,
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

fn format_for(ext: &str) -> (&'static str, f64, &'static str) {
    match ext {
        "png" => ("image", 320., "image/png"),
        "jpg" | "jpeg" => ("image", 320., "image/jpeg"),
        "webp" => ("image", 320., "image/webp"),
        "gif" => ("image", 320., "image/gif"),
        "bmp" => ("image", 320., "image/bmp"),
        "avif" => ("image", 320., "image/avif"),
        "glb" => ("model", 360., "model/gltf-binary"),
        "obj" => ("model", 360., "model/obj"),
        _ => ("file", 240., "application/octet-stream"),
    }
}

// The client supplies a display name, never a storage path. Check persisted keys too.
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

impl Import {
    pub fn validate(mut self) -> Result<Self> {
        position(self.x, self.y)?;
        self.name = clean_name(self.name)?;
        Ok(self)
    }
}

impl Library {
    pub fn open(root: PathBuf) -> Result<Self> {
        let assets = root.join("assets");
        fs::create_dir_all(&assets)?;
        let db = Connection::open(root.join("library.sqlite3"))?;
        db.execute_batch(include_str!("schema.sql"))?;
        let mut library = Self { db, assets };
        library.collect_unused()?;
        Ok(library)
    }

    pub fn stage(&self) -> Result<tempfile::NamedTempFile> {
        Ok(tempfile::NamedTempFile::new_in(&self.assets)?)
    }

    pub fn import(&mut self, file: Import, hash: blake3::Hash, temp: TempPath) -> Result<Item> {
        let ext = Path::new(&file.name)
            .extension()
            .and_then(|s| s.to_str())
            .filter(|s| valid_extension(s))
            .unwrap_or("bin")
            .to_ascii_lowercase();
        let (kind, width, _) = format_for(&ext);
        let key = format!("{hash}.{ext}");
        let path = self.assets.join(&key);
        // Serialize publication with other instances importing or releasing this same asset.
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let id = tx.query_row(
            "INSERT INTO items(kind,name,text,x,y,width,asset) VALUES (?,?, '',?,?,?,?) RETURNING id",
            params![kind, file.name, file.x, file.y, width, key],
            |row| row.get(0),
        )?;
        tx.execute("DELETE FROM pending_deletes WHERE asset=?", [&key])?;
        match temp.persist_noclobber(&path) {
            Ok(()) => (),
            Err(err) if err.error.kind() == io::ErrorKind::AlreadyExists => {
                let stored = path.symlink_metadata()?;
                if !stored.is_file() || stored.len() != err.path.metadata()?.len() {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, "已有素材损坏").into());
                }
            }
            Err(err) => return Err(err.error.into()),
        }
        tx.commit()?;
        Ok(Item {
            id,
            kind: kind.into(),
            name: file.name,
            text: String::new(),
            x: file.x,
            y: file.y,
            width,
        })
    }

    pub fn note(&self, note: Note) -> Result<Item> {
        position(note.x, note.y)?;
        validate_text(&note.text)?;
        let name: String = note
            .text
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("便签")
            .chars()
            .take(32)
            .map(|c| match c {
                '/' => '／',
                '\\' => '＼',
                c if c.is_control() => ' ',
                c => c,
            })
            .collect();
        let width = 260.;
        let id = self.db.query_row(
            "INSERT INTO items(kind,name,text,x,y,width) VALUES ('note',?,?,?,?,?) RETURNING id",
            params![name, note.text, note.x, note.y, width],
            |row| row.get(0),
        )?;
        Ok(Item {
            id,
            kind: "note".into(),
            name,
            text: note.text,
            x: note.x,
            y: note.y,
            width,
        })
    }

    pub fn update(&self, mut item: Item) -> Result<Item> {
        position(item.x, item.y)?;
        if !(80.0..=4096.0).contains(&item.width) {
            return Err(Error::Invalid("宽度范围为 80 到 4096"));
        }
        item.name = clean_name(item.name)?;
        validate_text(&item.text)?;
        item.kind = self
            .db
            .query_row(
                "UPDATE items SET name=?,text=?,x=?,y=?,width=? WHERE id=? RETURNING kind",
                params![item.name, item.text, item.x, item.y, item.width, item.id],
                |row| row.get(0),
            )
            .optional()?
            .ok_or(Error::NotFound)?;
        Ok(item)
    }

    pub fn asset(&self, id: i64) -> Result<Asset> {
        let (key, name): (String, String) = self
            .db
            .query_row(
                "SELECT asset,name FROM items WHERE id=? AND asset IS NOT NULL",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .ok_or(Error::NotFound)?;
        let path = asset_path(&self.assets, &key)?;
        let (_, _, mime) = format_for(
            path.extension()
                .and_then(|s| s.to_str())
                .unwrap_or_default(),
        );
        Ok(Asset { path, name, mime })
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

    // Serialize borrowed SQLite values one row at a time, including for a full CLI export.
    pub fn write_json(&self, query: &str, out: impl Write, paths: bool) -> Result<()> {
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
        let mut stmt = self.db.prepare(if indexed.is_empty() {
            "SELECT id,kind,name,text,x,y,width,asset FROM items ORDER BY id"
        } else {
            "SELECT id,kind,name,text,x,y,width,asset FROM items
             WHERE id IN (SELECT rowid FROM terms WHERE terms MATCH ?) ORDER BY id"
        })?;
        let mut rows = if indexed.is_empty() {
            stmt.query([])?
        } else {
            stmt.query([indexed])?
        };
        let mut json = serde_json::Serializer::new(out);
        let mut seq = json.serialize_seq(None)?;
        while let Some(row) = rows.next()? {
            let item = Item {
                id: row.get(0)?,
                kind: row.get_ref(1)?.as_str().map_err(rusqlite::Error::from)?,
                name: row.get_ref(2)?.as_str().map_err(rusqlite::Error::from)?,
                text: row.get_ref(3)?.as_str().map_err(rusqlite::Error::from)?,
                x: row.get(4)?,
                y: row.get(5)?,
                width: row.get(6)?,
            };
            // Trigram MATCH has no hits for one- and two-character Chinese keywords.
            if !short.iter().all(|(word, fold)| {
                [item.kind, item.name, item.text]
                    .iter()
                    .any(|s| s.contains(word) || (*fold && s.to_lowercase().contains(word)))
            }) {
                continue;
            }
            if paths {
                let key = row
                    .get_ref(7)?
                    .as_str_or_null()
                    .map_err(rusqlite::Error::from)?;
                let path = key.map(|k| asset_path(&self.assets, k)).transpose()?;
                seq.serialize_element(&Export { item, path })?;
            } else {
                seq.serialize_element(&item)?;
            }
        }
        seq.end()?;
        Ok(())
    }
}
