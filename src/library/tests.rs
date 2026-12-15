use serde_json::{Value, json};
use tempfile::tempdir;

use super::*;

fn export(library: &Library, query: &str) -> Value {
    let mut data = Vec::new();
    library.write_json(query, &mut data).unwrap();
    serde_json::from_slice(&data).unwrap()
}

#[test]
fn short_chinese_combines_with_quoted_literals_and_tracks_edits() {
    let dir = tempdir().unwrap();
    let mut library = Library::open(dir.path().into()).unwrap();
    let card = library.add_note("便签".into(), String::new()).unwrap();
    let mut item = card.item;
    let id = item.id;
    assert!(card.path.is_none());
    assert!(item.text.is_empty());
    item.text = "\n\n森林/湖泊\nLowPoly A\"B 50%_".into();
    let mut item = library.update(item).unwrap();
    for query in ["林 湖泊 lowpoly a\"b 50%_ note", "lo 森林", "LowPoly"] {
        assert_eq!(library.search_ids(query).unwrap(), [id]);
        assert_eq!(export(&library, query)[0]["id"], id);
    }
    for query in ["森林 低模", "森林 OR", "50%a"] {
        assert!(library.search_ids(query).unwrap().is_empty());
        assert_eq!(export(&library, query), json!([]));
    }
    item.text = "冰川与海岸".into();
    item.name = " 海边 ".into();
    item.kind = "model".into();
    let saved = library.update(item).unwrap();
    assert_eq!(saved.kind, "note");
    assert!(library.search_ids("LowPoly").unwrap().is_empty());
    let reader = Library::open(dir.path().into()).unwrap();
    let restored = export(&reader, "冰川与海");
    assert_eq!(restored[0]["name"], "海边");
    assert_eq!(restored[0]["placements"], json!([]));
    assert_eq!(restored[0].get("path"), Some(&Value::Null));
    library.delete(id).unwrap();
    assert!(reader.search_ids("海岸").unwrap().is_empty());
    assert!(reader.search_ids("冰川与海").unwrap().is_empty());
    assert!(matches!(library.update(saved), Err(Error::NotFound)));
    assert!(matches!(library.delete(id), Err(Error::NotFound)));
}

#[test]
fn shared_original_survives_rename_and_first_deletion() {
    let dir = tempdir().unwrap();
    let mut library = Library::open(dir.path().into()).unwrap();
    let mut importer = Library::open(dir.path().into()).unwrap();
    let original = "v 0 1 2\nv 0 0 1\n".repeat(5000);
    for name in ["one.OBJ", "two.obj"] {
        let source = dir.path().join(name);
        fs::write(&source, &original).unwrap();
        let card = importer.import_path(&source).unwrap();
        assert_eq!(card.item.kind, "model");
        fs::remove_file(source).unwrap();
    }
    let cards = library.cards().unwrap();
    let path = cards[0].path.as_ref().unwrap();
    let key = format!("{}.obj", blake3::hash(original.as_bytes()));
    assert_eq!(path, &dir.path().join("assets").join(key));
    assert_eq!(cards[0].path, cards[1].path);
    let rows = export(&library, "obj");
    assert_eq!(rows[0]["path"], json!(path));
    assert_eq!(rows[0]["path"], rows[1]["path"]);
    let mut edit = cards[1].item.clone();
    edit.kind = "note".into();
    for invalid in ["模型.html", "模型", "../模型.obj", "模型.obj.exe"] {
        edit.name = invalid.into();
        assert!(matches!(
            library.update(edit.clone()),
            Err(Error::Invalid(_))
        ));
    }
    assert_eq!(importer.cards().unwrap()[1].item.name, "two.obj");
    edit.name = "模型.OBJ".into();
    let updated = library.update(edit).unwrap();
    assert_eq!(updated.kind, "model");
    library.delete(cards[0].item.id).unwrap();
    assert_eq!(importer.search_ids("模型 obj").unwrap(), [updated.id]);
    assert_eq!(fs::read_to_string(path).unwrap(), original);
    library.delete(updated.id).unwrap();
    assert!(!path.exists());
}

#[test]
fn rejects_invalid_files_and_notes_without_leaving_assets() {
    let dir = tempdir().unwrap();
    let mut library = Library::open(dir.path().into()).unwrap();
    let source = dir.path().join("test.jpg");
    fs::write(&source, "").unwrap();
    assert!(matches!(
        library.import_path(&source),
        Err(Error::Invalid(_))
    ));
    fs::write(&source, "x").unwrap();
    assert!(matches!(
        library.import_path(dir.path()),
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        library.add_note("便签".into(), "a\0b".into()),
        Err(Error::Invalid(_))
    ));
    assert!(library.cards().unwrap().is_empty());
    assert!(fs::read_dir(&library.assets).unwrap().next().is_none());
    let source = dir.path().join("unsafe.svg");
    fs::write(&source, "<svg onload='alert(1)'/>").unwrap();
    let card = library.import_path(&source).unwrap();
    assert_eq!(card.item.kind, "file");
}

#[test]
fn desktop_and_mcp_preserve_independent_edits_and_board_views() {
    let dir = tempdir().unwrap();
    let mut desktop = Library::open(dir.path().into()).unwrap();
    let id = desktop
        .add_note("旧标题".into(), "初稿".into())
        .unwrap()
        .item
        .id;
    let mut ai = Library::open(dir.path().into()).unwrap();
    let version = desktop.version().unwrap();
    let board = ai
        .nodes()
        .unwrap()
        .into_iter()
        .find(|n| n.kind == Kind::Board)
        .unwrap()
        .id;
    let tag = ai
        .put_node(Node {
            id: 0,
            kind: Kind::Tag,
            name: "硬科幻".into(),
            parent: None,
            color: Some("#ff9135".into()),
            filter: None,
        })
        .unwrap();
    ai.organize(
        &[id],
        &Changes {
            add: vec![tag.id],
            favorite: Some(true),
            ..Default::default()
        },
    )
    .unwrap();
    ai.patch(id, Some("月球车".into()), None).unwrap();
    assert_ne!(desktop.version().unwrap(), version);
    let saved = desktop.patch(id, None, Some("合金外壳".into())).unwrap();
    assert_eq!(saved.name, "月球车");
    desktop
        .place(&[Placement {
            board,
            item: id,
            x: -42.,
            y: 26.,
            width: 180.,
            angles: [0.3, -0.5],
        }])
        .unwrap();
    let rows = export(&ai, "硬科幻 月球车 外壳");
    assert_eq!(rows[0]["favorite"], true);
    assert_eq!(rows[0]["links"][0]["name"], "硬科幻");
    assert_eq!(rows[0]["placements"][0]["x"], -42.);
    ai.unplace(board, &[id]).unwrap();
    assert!(desktop.board_cards(board).unwrap().is_empty());
    assert_eq!(desktop.get(id).unwrap().item.text, "合金外壳");
}

#[test]
fn edges_require_two_placements_and_follow_their_lifetime() {
    let dir = tempdir().unwrap();
    let mut db = Library::open(dir.path().into()).unwrap();
    let board = db.nodes().unwrap()[0].id;
    let note = |s: &str| db.add_note(s.into(), String::new()).unwrap().item.id;
    let source = note("参考");
    let target = note("方案");
    let edge = Edge {
        board,
        source,
        target,
    };
    let place = |item| Placement {
        board,
        item,
        x: 0.,
        y: 0.,
        width: 200.,
        angles: [0.; 2],
    };
    db.place(&[place(source)]).unwrap();
    assert!(db.set_edge(edge, true).is_err());
    assert!(
        db.set_edge(
            Edge {
                target: source,
                ..edge
            },
            true
        )
        .is_err()
    );
    db.place(&[place(target)]).unwrap();
    db.set_edge(edge, true).unwrap();
    db.set_edge(edge, true).unwrap();
    db.place(&[Placement {
        x: 400.,
        ..place(target)
    }])
    .unwrap();
    let reader = Library::open(dir.path().into()).unwrap();
    assert_eq!(reader.edges(board).unwrap(), [edge]);
    db.unplace(board, &[source]).unwrap();
    assert!(reader.edges(board).unwrap().is_empty());
    assert_eq!(reader.get(source).unwrap().item.name, "参考");
}

#[test]
fn extensionless_files_keep_their_display_name_and_storage_suffix() {
    let dir = tempdir().unwrap();
    let mut library = Library::open(dir.path().into()).unwrap();
    let source = dir.path().join("README");
    fs::write(&source, "x").unwrap();
    let card = library.import_path(&source).unwrap();
    assert_eq!(card.item.name, "README");
    let path = card.path.unwrap();
    assert_eq!(path.extension().unwrap(), "bin");
    let mut edit = card.item;
    edit.name = "readme.txt".into();
    assert!(matches!(
        library.update(edit.clone()),
        Err(Error::Invalid(_))
    ));
    edit.name = "说明".into();
    library.update(edit).unwrap();
    assert_eq!(fs::read(path).unwrap(), b"x");
}
