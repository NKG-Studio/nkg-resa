use std::{io, net::Ipv4Addr, sync::Arc};

use axum::{
    Json, Router,
    body::{Body, HttpBody},
    extract::{Path, Query, Request, State},
    http::{HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post, put},
};
use http_body_util::BodyExt;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Deserialize;
use tokio::{
    fs::File,
    io::{AsyncWriteExt, BufWriter},
    net::TcpListener,
    sync::Mutex,
};
use tokio_util::io::ReaderStream;

use crate::library::{Error, Import, Item, Library, Note, Result};

const MAX_FILE: u64 = 1 << 30;
const POLICY: &str = concat!(
    "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; ",
    "img-src 'self' blob: data:; connect-src 'self' blob: data:; worker-src 'self' blob:; ",
    "font-src 'self' data:; frame-ancestors 'none'; base-uri 'none'; form-action 'none'"
);

pub async fn serve(library: Library, open: bool) -> io::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let host = listener.local_addr()?.to_string();
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes)?;
    let prefix = format!("/{:032x}", u128::from_ne_bytes(bytes));
    let url = format!("http://{host}{prefix}/");
    let app = router(library, &host, &prefix);
    println!("{url}");
    if open {
        let _launcher = tokio::task::spawn_blocking(move || {
            if let Err(error) = crate::launch(&url) {
                eprintln!("无法启动浏览器，请手动打开上面的地址：{error}");
            }
        });
    }
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            if let Err(error) = tokio::signal::ctrl_c().await {
                eprintln!("无法监听退出信号：{error}");
            }
        })
        .await
}

fn router(library: Library, host: &str, prefix: &str) -> Router {
    let routes = Router::new()
        .route("/app.js", get(script))
        .route("/logo.webp", get(logo))
        .route("/api/items", get(items).post(upload))
        .route("/api/items/{id}", put(update).delete(delete))
        .route("/api/notes", post(note))
        .route("/api/files/{id}", get(file))
        .with_state(Store(Arc::new(Mutex::new(library))));
    Router::new()
        .route(&format!("{prefix}/"), get(index))
        .nest(prefix, routes)
        .fallback(|| async { (StatusCode::NOT_FOUND, "地址不存在") })
        .layer(middleware::from_fn_with_state(
            Arc::new(format!("http://{host}")),
            restrict,
        ))
}

async fn restrict(State(origin): State<Arc<String>>, request: Request, next: Next) -> Response {
    let headers = request.headers();
    let hosts = headers.get_all(header::HOST);
    let mut hosts = hosts.iter();
    let host = &origin["http://".len()..];
    if hosts.next().is_none_or(|value| value != host)
        || hosts.next().is_some()
        || headers
            .get_all(header::ORIGIN)
            .iter()
            .any(|v| v != origin.as_str())
        || headers
            .get("sec-fetch-site")
            .is_some_and(|v| v != "same-origin" && v != "none")
    {
        return (StatusCode::FORBIDDEN, "只允许从本机应用访问").into_response();
    }
    let mut response = next.run(request).await;
    let out = response.headers_mut();
    out.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    out.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    out.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
    out.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(POLICY),
    );
    out.insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
    response
}

async fn index() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        include_bytes!("../ui/index.html"),
    )
}

async fn script() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_bytes!("../ui/app.js"),
    )
}

async fn logo() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "image/webp")],
        include_bytes!("../ui/logo.webp"),
    )
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let status = match self {
            Error::Invalid(_) => StatusCode::BAD_REQUEST,
            Error::NotFound => StatusCode::NOT_FOUND,
            Error::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            _ => {
                eprintln!("{self}");
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "素材库读写失败，请检查目录权限和可用空间",
                )
                    .into_response();
            }
        };
        (status, self.to_string()).into_response()
    }
}

#[derive(Clone)]
struct Store(Arc<Mutex<Library>>);

impl Store {
    // Queue briefly on the async side rather than occupying a blocking thread per waiter.
    async fn run<T: Send + 'static>(
        self,
        operation: impl FnOnce(&mut Library) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let mut library = self.0.lock_owned().await;
        tokio::task::spawn_blocking(move || operation(&mut library)).await?
    }
}

#[derive(Deserialize)]
struct Search {
    #[serde(default)]
    q: String,
}

async fn items(
    State(store): State<Store>,
    Query(search): Query<Search>,
) -> Result<impl IntoResponse> {
    let json = store
        .run(move |library| {
            let mut data = Vec::new();
            library.write_json(&search.q, &mut data, false)?;
            Ok(data)
        })
        .await?;
    Ok(([(header::CONTENT_TYPE, "application/json")], json))
}

async fn note(State(store): State<Store>, Json(note): Json<Note>) -> Result<Json<Item>> {
    store.run(move |library| library.note(note)).await.map(Json)
}

async fn upload(
    State(store): State<Store>,
    Query(file): Query<Import>,
    mut body: Body,
) -> Result<Json<Item>> {
    let file = file.validate()?;
    if body.size_hint().lower() > MAX_FILE {
        return Err(Error::TooLarge);
    }
    let temp = store.clone().run(|library| library.stage()).await?;
    let (handle, path) = temp.into_parts();
    let mut writer = BufWriter::with_capacity(256 * 1024, File::from_std(handle));
    let mut size = 0;
    let mut hash = blake3::Hasher::new();
    while let Some(frame) = body.frame().await {
        let frame = frame.map_err(|_| Error::Invalid("上传中断"))?;
        if let Some(data) = frame.data_ref() {
            size += data.len() as u64;
            if size > MAX_FILE {
                return Err(Error::TooLarge);
            }
            hash.update(data);
            writer.write_all(data).await?;
        }
    }
    if size == 0 {
        return Err(Error::Invalid("不能导入空文件"));
    }
    writer.flush().await?;
    writer.get_ref().sync_all().await?;
    drop(writer);
    let digest = hash.finalize();
    store
        .run(move |library| library.import(file, digest, path))
        .await
        .map(Json)
}

async fn update(
    State(store): State<Store>,
    Path(id): Path<i64>,
    Json(item): Json<Item>,
) -> Result<Json<Item>> {
    if item.id != id {
        return Err(Error::Invalid("条目编号不一致"));
    }
    store
        .run(move |library| library.update(item))
        .await
        .map(Json)
}

async fn delete(State(store): State<Store>, Path(id): Path<i64>) -> Result<StatusCode> {
    store.run(move |library| library.delete(id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn file(State(store): State<Store>, Path(id): Path<i64>) -> Result<Response> {
    let asset = store.run(move |library| library.asset(id)).await?;
    let handle = match File::open(asset.path).await {
        Ok(handle) => handle,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Err(Error::NotFound),
        Err(err) => return Err(err.into()),
    };
    let len = handle.metadata().await?.len();
    let mut response = Response::new(Body::from_stream(ReaderStream::with_capacity(
        handle,
        128 * 1024,
    )));
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(asset.mime));
    headers.insert(header::CONTENT_LENGTH, len.into());
    // Never let user-provided HTML or SVG execute under the app's origin.
    let mode = if asset.mime.starts_with("image/") {
        "inline"
    } else {
        "attachment"
    };
    let name = utf8_percent_encode(&asset.name, NON_ALPHANUMERIC);
    let disposition = format!("{mode}; filename*=UTF-8''{name}");
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&disposition).expect("percent-encoded filename is ASCII"),
    );
    Ok(response)
}

#[cfg(test)]
mod tests;
