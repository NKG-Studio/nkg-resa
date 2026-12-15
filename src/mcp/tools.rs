use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::PathBuf,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::library::{Card, Changes, Edge, Error, Filter, Kind, Library, Node, Placement, Result};

pub(super) const PAGE: usize = 50;
pub(super) const MAX_PAGE: usize = 200;
pub(super) const CHUNK: usize = 48 * 1024;
pub(super) const MAX_CHUNK: usize = 256 * 1024;

#[derive(Deserialize)]
#[serde(
    tag = "name",
    content = "arguments",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub(super) enum Tool {
    ListEdges {
        board: i64,
        #[serde(default)]
        offset: usize,
        limit: Option<usize>,
    },
    ConnectItems(Edge),
    DisconnectItems(Edge),
    SearchItems {
        #[serde(default)]
        filter: Filter,
        #[serde(default)]
        offset: usize,
        limit: Option<usize>,
    },
    ApplySmart {
        id: i64,
        #[serde(default)]
        offset: usize,
        limit: Option<usize>,
    },
    GetItem {
        id: i64,
    },
    ReadFile {
        id: i64,
        #[serde(default)]
        offset: u64,
        length: Option<usize>,
    },
    ImportFile {
        path: PathBuf,
    },
    CreateNote {
        name: String,
        #[serde(default)]
        text: String,
    },
    UpdateItem {
        id: i64,
        name: Option<String>,
        text: Option<String>,
    },
    DeleteItem {
        id: i64,
        confirm: bool,
    },
    ListNodes {
        #[serde(default)]
        offset: usize,
        limit: Option<usize>,
    },
    PutNode(Node),
    DeleteNode {
        id: i64,
        confirm: bool,
    },
    OrganizeItems {
        items: Vec<i64>,
        changes: Changes,
    },
    ListPlacements {
        board: Option<i64>,
        #[serde(default)]
        offset: usize,
        limit: Option<usize>,
    },
    PlaceItems {
        placements: Vec<Placement>,
    },
    UnplaceItems {
        board: i64,
        items: Vec<i64>,
    },
}

impl Tool {
    pub(super) fn execute(self, library: &mut Library) -> Result<Value> {
        match self {
            Self::ListEdges {
                board,
                offset,
                limit,
            } => page("edges", &library.edges(board)?, offset, limit),
            Self::ConnectItems(edge) | Self::DisconnectItems(edge) => {
                let connected = matches!(self, Self::ConnectItems(_));
                library.set_edge(edge, connected)?;
                Ok(json!({"edge":edge,"connected":connected}))
            }
            Self::SearchItems {
                filter,
                offset,
                limit,
            } => {
                let snapshot = library.snapshot()?;
                search_page(library, &snapshot, &filter, offset, limit)
            }
            Self::ApplySmart { id, offset, limit } => {
                let snapshot = library.snapshot()?;
                let filter = library
                    .nodes()?
                    .into_iter()
                    .find(|n| n.id == id && n.kind == Kind::Smart)
                    .and_then(|n| n.filter)
                    .ok_or(Error::Invalid("找不到智能分类"))?;
                search_page(library, &snapshot, &filter, offset, limit)
            }
            Self::GetItem { id } => {
                let snapshot = library.snapshot()?;
                item(library, &snapshot, id, true)
            }
            Self::ReadFile { id, offset, length } => {
                read_file(library, id, offset, length.unwrap_or(CHUNK))
            }
            Self::ImportFile { path } => {
                if !path.is_absolute() {
                    return Err(Error::Invalid("导入需要绝对路径"));
                }
                card(library.import_path(&path)?)
            }
            Self::CreateNote { name, text } => card(library.add_note(name, text)?),
            Self::UpdateItem { id, name, text } => {
                if name.is_none() && text.is_none() {
                    return Err(Error::Invalid("至少提供 name 或 text"));
                }
                let item = library.patch(id, name, text)?;
                let mut result = json!({"id":id, "kind":item.kind, "name":item.name});
                result["text"] = Value::String(item.text);
                Ok(result)
            }
            Self::DeleteNode { confirm: false, .. } | Self::DeleteItem { confirm: false, .. } => {
                Err(Error::Invalid("删除需要显式指定 confirm: true"))
            }
            Self::DeleteItem { id, .. } => {
                library.delete(id)?;
                Ok(json!({"deleted":id}))
            }
            Self::ListNodes { offset, limit } => page("nodes", &library.nodes()?, offset, limit),
            Self::PutNode(node) => Ok(serde_json::to_value(library.put_node(node)?)?),
            Self::DeleteNode { id, .. } => {
                library.delete_node(id)?;
                Ok(json!({"deleted":id}))
            }
            Self::OrganizeItems { items, changes } => {
                if items.is_empty()
                    || (changes.favorite.is_none()
                        && changes.add.is_empty()
                        && changes.remove.is_empty()
                        && !changes.replace_folders)
                {
                    return Err(Error::Invalid("请指定素材 ID 和要修改的属性"));
                }
                library.organize(&items, &changes)?;
                Ok(json!({"items":items}))
            }
            Self::ListPlacements {
                board,
                offset,
                limit,
            } => page("placements", &library.placements(board)?, offset, limit),
            Self::PlaceItems { placements } => {
                if placements.is_empty() {
                    return Err(Error::Invalid("请指定要放置的素材"));
                }
                library.place(&placements)?;
                Ok(json!({"placed":placements.len()}))
            }
            Self::UnplaceItems { board, items } => {
                if items.is_empty() {
                    return Err(Error::Invalid("请指定要移除的素材"));
                }
                library.unplace(board, &items)?;
                Ok(json!({"board":board,"items":items}))
            }
        }
    }
}

fn window<T>(rows: &[T], offset: usize, limit: Option<usize>) -> Result<(&[T], Option<usize>)> {
    let limit = limit.unwrap_or(PAGE);
    if !(1..=MAX_PAGE).contains(&limit) {
        return Err(Error::Invalid("limit 应为 1–200"));
    }
    let start = offset.min(rows.len());
    let end = (start + limit).min(rows.len());
    Ok((&rows[start..end], (end < rows.len()).then_some(end)))
}

fn page<T: Serialize>(key: &str, rows: &[T], offset: usize, limit: Option<usize>) -> Result<Value> {
    let (slice, next) = window(rows, offset, limit)?;
    Ok(json!({(key):slice,"total":rows.len(),"next_offset":next}))
}

fn search_page(
    library: &Library,
    snapshot: &rusqlite::Transaction<'_>,
    filter: &Filter,
    offset: usize,
    limit: Option<usize>,
) -> Result<Value> {
    let ids = library.filter_ids(filter)?;
    let (slice, next) = window(&ids, offset, limit)?;
    let items = slice
        .iter()
        .map(|&id| item(library, snapshot, id, false))
        .collect::<Result<Vec<_>>>()?;
    let mut result = json!({"total":ids.len(),"next_offset":next});
    result["items"] = Value::Array(items);
    Ok(result)
}

fn card(card: Card) -> Result<Value> {
    let mut data = json!({"id":card.item.id});
    data["kind"] = Value::String(card.item.kind);
    data["name"] = Value::String(card.item.name);
    data["text"] = Value::String(card.item.text);
    data["path"] = serde_json::to_value(card.path)?;
    Ok(data)
}

// Read metadata only for this page, under the same snapshot as the filtered IDs.
fn item(
    library: &Library,
    snapshot: &rusqlite::Transaction<'_>,
    id: i64,
    detail: bool,
) -> Result<Value> {
    let mut entry = library.get(id)?;
    let cut = if detail {
        None
    } else {
        entry.item.text.char_indices().nth(320).map(|(i, _)| i)
    };
    if let Some(index) = cut {
        entry.item.text.truncate(index);
    }
    let mut data = card(entry)?;
    let (favorite, created): (bool, i64) = snapshot
        .prepare_cached("SELECT favorite,created FROM item_meta WHERE item=?")?
        .query_row([id], |row| Ok((row.get(0)?, row.get(1)?)))?;
    data["favorite"] = Value::Bool(favorite);
    data["created"] = created.into();
    data["links"] = Value::Array(
        snapshot
            .prepare_cached("SELECT node FROM links WHERE item=? ORDER BY node")?
            .query_map([id], |row| Ok(Value::from(row.get::<_, i64>(0)?)))?
            .collect::<rusqlite::Result<_>>()?,
    );
    if detail {
        let placements = snapshot
            .prepare_cached(
                "SELECT board,x,y,width,yaw,pitch FROM placements WHERE item=? ORDER BY board",
            )?
            .query_map([id], |row| {
                Ok(Placement {
                    board: row.get(0)?,
                    item: id,
                    x: row.get(1)?,
                    y: row.get(2)?,
                    width: row.get(3)?,
                    angles: [row.get(4)?, row.get(5)?],
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        data["placements"] = serde_json::to_value(placements)?;
    } else {
        data["truncated"] = Value::Bool(cut.is_some());
    }
    Ok(data)
}

fn read_file(library: &Library, id: i64, offset: u64, length: usize) -> Result<Value> {
    if !(1..=MAX_CHUNK).contains(&length) {
        return Err(Error::Invalid("length 应为 1–262144 字节"));
    }
    let path = library
        .get(id)?
        .path
        .ok_or(Error::Invalid("便签没有文件，请使用 get_item"))?;
    if !path.symlink_metadata()?.is_file() {
        return Err(Error::Invalid("素材文件不是普通文件"));
    }
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let remaining = size
        .checked_sub(offset)
        .ok_or(Error::Invalid("offset 超出文件范围"))?;
    let mut bytes = vec![0; remaining.min(length as u64) as usize];
    file.seek(SeekFrom::Start(offset))?;
    file.read_exact(&mut bytes)?;
    let end = offset + bytes.len() as u64;
    let mut result = json!({"id":id,"size":size,"offset":offset,"length":bytes.len(),"next_offset":(end<size).then_some(end)});
    result["base64"] = Value::String(STANDARD.encode(bytes));
    Ok(result)
}
