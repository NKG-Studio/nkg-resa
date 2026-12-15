use super::*;
use std::fs;

fn init(version: &str) -> Value {
    json!({"jsonrpc":"2.0","id":"start","method":"initialize","params":{
        "protocolVersion":version,"capabilities":{},"clientInfo":{"name":"client","version":"1"}
    }})
}

fn rpc(name: &str, args: Value) -> Value {
    json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":name,"arguments":args}})
}

fn request(library: &mut Library, name: &str, args: Value) -> Value {
    Session {
        version: Some(VERSION),
        ready: true,
    }
    .handle(library, rpc(name, args))
    .unwrap()
}

fn call(library: &mut Library, name: &str, args: Value) -> Value {
    let mut reply = request(library, name, args);
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    reply["result"]["structuredContent"].take()
}

#[test]
fn newline_transport_recovers_and_never_executes_notifications() {
    let dir = tempfile::tempdir().unwrap();
    let library = Library::open(dir.path().to_owned()).unwrap();
    let mut notification = rpc("create_note", json!({"name":"unexpected"}));
    notification.as_object_mut().unwrap().remove("id");
    let mut input = b"broken\r\n".to_vec();
    for message in [
        init("2025-03-26"),
        rpc("create_note", json!({"name":"early"})),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        notification,
        json!({"jsonrpc":"2.0","method":"ping","id":0}),
        rpc("create_note", json!({"name":"中文","text":"a\nb"})),
        rpc("search_items", json!({})),
    ] {
        writeln!(input, "{message}").unwrap();
    }
    let mut output = Vec::new();
    run(library, input.as_slice(), &mut output).unwrap();
    let replies: Vec<Value> = std::str::from_utf8(&output)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(replies.len(), 6);
    assert_eq!(replies[0]["error"]["code"], -32700);
    assert_eq!(replies[1]["id"], "start");
    assert_eq!(replies[1]["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(replies[2]["error"]["code"], -32002);
    assert_eq!(replies[3], json!({"jsonrpc":"2.0","id":0,"result":{}}));
    assert!(replies[5]["result"].get("structuredContent").is_none());
    let data: Value =
        serde_json::from_str(replies[5]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(data["total"], 1);
    assert_eq!(data["items"][0]["text"], "a\nb");
}

#[test]
fn smart_results_follow_metadata_and_placement_changes() {
    let dir = tempfile::tempdir().unwrap();
    let lib = &mut Library::open(dir.path().to_owned()).unwrap();
    let tag = call(
        lib,
        "put_node",
        json!({"kind":"tag","name":"车辆","color":"#FF8822"}),
    );
    let board = call(lib, "put_node", json!({"kind":"board","name":"场景"}));
    let smart = call(
        lib,
        "put_node",
        json!({"kind":"smart","name":"筛选","filter":{"tags":[tag["id"]],"favorite":true,"board":board["id"]}}),
    );
    let note = call(
        lib,
        "create_note",
        json!({"name":"草图","text":"车".repeat(321)}),
    );
    let id = &note["id"];
    call(
        lib,
        "organize_items",
        json!({"items":[id],"changes":{"add":[tag["id"]],"favorite":true}}),
    );
    let args = json!({"id":smart["id"]});
    assert_eq!(call(lib, "apply_smart", args.clone())["total"], 0);
    call(
        lib,
        "place_items",
        json!({"placements":[{"item":id,"board":board["id"],"x":-77,"y":-2,"width":200,"angles":[0,0]}]}),
    );
    let matched = call(lib, "apply_smart", args.clone());
    assert_eq!(&matched["items"][0]["id"], id);
    assert_eq!(matched["items"][0]["truncated"], true);
    let detail = call(lib, "get_item", json!({"id":id}));
    assert_eq!(detail["text"], note["text"]);
    assert_eq!(detail["placements"][0]["x"], -77.0);
    assert_eq!(detail["links"], json!([tag["id"]]));
    call(
        lib,
        "unplace_items",
        json!({"items":[id],"board":board["id"]}),
    );
    assert_eq!(call(lib, "apply_smart", args)["total"], 0);
    let changed = call(lib, "update_item", json!({"id":id,"text":"新正文"}));
    assert_eq!(changed["name"], "草图");
    call(lib, "create_note", json!({"name":"第二张"}));
    let first = call(lib, "search_items", json!({"limit":1}));
    let last = call(
        lib,
        "search_items",
        json!({"offset":first["next_offset"],"limit":1}),
    );
    assert_eq!(first["items"][0]["text"], "新正文");
    assert_eq!(last["items"][0]["name"], "第二张");
    assert!(last["next_offset"].is_null());
}

#[test]
fn file_chunks_use_stored_copy_and_deletion_requires_confirmation() {
    let dir = tempfile::tempdir().unwrap();
    let lib = &mut Library::open(dir.path().to_owned()).unwrap();
    let source = dir.path().join("source.dat");
    fs::write(&source, b"abcde").unwrap();
    assert_eq!(
        request(lib, "import_file", json!({"path":"source.dat"}))["result"]["isError"],
        true
    );
    let file = call(lib, "import_file", json!({"path":source}));
    let id = &file["id"];
    fs::write(&source, b"new").unwrap();
    assert_eq!(
        request(lib, "read_file", json!({"id":id,"path":source}))["error"]["code"],
        -32602
    );
    assert_eq!(
        request(lib, "read_file", json!({"id":id,"length":262145}))["result"]["isError"],
        true
    );
    assert_eq!(
        request(lib, "delete_item", json!({"id":id}))["error"]["code"],
        -32602
    );
    assert_eq!(
        request(lib, "delete_item", json!({"id":id,"confirm":false}))["result"]["isError"],
        true
    );
    let head = call(lib, "read_file", json!({"id":id,"length":3}));
    assert_eq!(head["base64"], "YWJj");
    let tail = call(
        lib,
        "read_file",
        json!({"id":id,"offset":head["next_offset"]}),
    );
    assert_eq!(tail["base64"], "ZGU=");
    assert!(tail["next_offset"].is_null());
    call(lib, "delete_item", json!({"id":id,"confirm":true}));
    assert_eq!(
        request(lib, "get_item", json!({"id":id}))["result"]["isError"],
        true
    );
    assert_eq!(fs::read(&source).unwrap(), b"new");
}
