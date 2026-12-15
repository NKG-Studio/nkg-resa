use std::{fs, path::PathBuf};

use axum::body::to_bytes;
use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};
use tower::ServiceExt;

use super::*;

const HOST: &str = "127.0.0.1:37123";

fn app(dir: &TempDir) -> Router {
    let library = Library::open(dir.path().into()).unwrap();
    router(library, HOST, "/session")
}

async fn send(app: &Router, method: &str, path: &str, body: impl Into<Body>) -> Response {
    let req = Request::builder()
        .method(method)
        .uri(format!("/session/{path}"))
        .header(header::HOST, HOST)
        .header(header::ORIGIN, format!("http://{HOST}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(body.into())
        .unwrap();
    app.clone().oneshot(req).await.unwrap()
}

async fn json_body(response: Response) -> Value {
    let status = response.status();
    let data = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    assert!(
        status.is_success(),
        "{status}: {}",
        String::from_utf8_lossy(&data)
    );
    serde_json::from_slice(&data).unwrap()
}

fn export(dir: &TempDir, query: &str) -> Value {
    let library = Library::open(dir.path().into()).unwrap();
    let mut data = Vec::new();
    library.write_json(query, &mut data, true).unwrap();
    serde_json::from_slice(&data).unwrap()
}

#[tokio::test]
async fn requires_session_and_local_authority_before_mutation() {
    let dir = tempdir().unwrap();
    let app = app(&dir);
    for (path, host, origin, expected) in [
        ("/api/notes", HOST, None, StatusCode::NOT_FOUND),
        (
            "/session/api/notes",
            "evil.invalid",
            None,
            StatusCode::FORBIDDEN,
        ),
        (
            "/session/api/notes",
            HOST,
            Some("http://127.0.0.1:80"),
            StatusCode::FORBIDDEN,
        ),
        (
            "/session/api/notes",
            HOST,
            Some("null"),
            StatusCode::FORBIDDEN,
        ),
    ] {
        let mut req = Request::builder()
            .method("POST")
            .uri(path)
            .header(header::HOST, host)
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(origin) = origin {
            req = req.header(header::ORIGIN, origin);
        }
        let body = Body::from(r#"{"text":"foreign","x":1,"y":2}"#);
        let res = app.clone().oneshot(req.body(body).unwrap()).await.unwrap();
        assert_eq!(res.status(), expected);
    }
    assert_eq!(export(&dir, ""), json!([]));
}

#[tokio::test]
async fn short_chinese_combines_with_quoted_literals_and_tracks_edits() {
    let dir = tempdir().unwrap();
    let server = app(&dir);
    let note = json!({"text":"\n\n森林/湖泊\nLowPoly A\"B 50%_", "x":-0.25, "y":20});
    let mut item = json_body(send(&server, "POST", "api/notes", note.to_string()).await).await;
    let id = item["id"].as_i64().unwrap();
    assert_eq!(item["name"], "森林／湖泊");
    assert!(item.get("path").is_none());
    assert_eq!(export(&dir, "林 湖泊 lowpoly a\"b 50%_ note")[0]["id"], id);
    assert_eq!(export(&dir, "森林 低模"), json!([]));
    assert_eq!(export(&dir, "森林 OR"), json!([]));
    let target = format!("api/items/{id}");
    item["text"] = json!("冰川与海岸");
    item["name"] = json!("海边");
    item["kind"] = json!("model");
    item["x"] = json!(-15.75);
    let saved = json_body(send(&server, "PUT", &target, item.to_string()).await).await;
    assert_eq!(saved["kind"], "note");
    assert_eq!(export(&dir, "LowPoly"), json!([]));
    let restored = export(&dir, "冰川与海");
    assert_eq!(restored[0]["x"], -15.75);
    assert_eq!(restored[0].get("path"), Some(&Value::Null));
    assert_eq!(
        send(&server, "DELETE", &target, "").await.status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(export(&dir, "海岸"), json!([]));
    assert_eq!(
        send(&server, "PUT", &target, item.to_string())
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn shared_original_survives_rename_and_first_deletion() {
    let dir = tempdir().unwrap();
    let server = app(&dir);
    let original = "v 0 1 2\nv 0 0 1\n";
    for name in ["one.OBJ", "two.obj"] {
        let path = format!("api/items?x=1&y=-2&name={name}");
        let item = json_body(send(&server, "POST", &path, original).await).await;
        assert_eq!(item["kind"], "model");
    }
    let rows = export(&dir, "obj");
    let path = PathBuf::from(rows[0]["path"].as_str().unwrap());
    assert!(path.is_absolute());
    assert_eq!(rows[0]["path"], rows[1]["path"]);
    let first = format!("api/items/{}", rows[0]["id"]);
    let second = format!("api/items/{}", rows[1]["id"]);
    let get = format!("api/files/{}", rows[1]["id"]);
    let mut edit = rows[1].clone();
    edit["name"] = json!("模型.html");
    let updated = json_body(send(&server, "PUT", &second, edit.to_string()).await).await;
    assert_eq!(updated["kind"], "model");
    assert!(
        send(&server, "DELETE", &first, "")
            .await
            .status()
            .is_success()
    );
    let response = send(&server, "GET", &get, "").await;
    assert_eq!(response.headers()[header::CONTENT_TYPE], "model/obj");
    assert_eq!(to_bytes(response.into_body(), 256).await.unwrap(), original);
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    assert!(
        send(&server, "DELETE", &second, "")
            .await
            .status()
            .is_success()
    );
    assert!(!path.exists());
    assert_eq!(
        send(&server, "GET", &get, "").await.status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn rejects_empty_and_unsafe_imports_and_contains_active_content() {
    let dir = tempdir().unwrap();
    let server = app(&dir);
    for (args, data) in [
        ("x=1&y=2&name=test.jpg", ""),
        ("x=0&y=2&name=..%2Fevil", "x"),
        ("x=NaN&y=2&name=test.png", "x"),
    ] {
        let response = send(&server, "POST", &format!("api/items?{args}"), data).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }
    assert_eq!(export(&dir, ""), json!([]));
    let target = "api/items?x=0&y=0&name=unsafe.svg";
    let item = json_body(send(&server, "POST", target, "<svg onload='alert(1)'/>").await).await;
    let response = send(&server, "GET", &format!("api/files/{}", item["id"]), "").await;
    let headers = response.headers();
    assert_eq!(headers[header::CONTENT_TYPE], "application/octet-stream");
    assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert!(
        headers[header::CONTENT_DISPOSITION]
            .to_str()
            .unwrap()
            .starts_with("attachment;")
    );
}
