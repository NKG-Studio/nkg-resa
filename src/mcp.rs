use std::io::{self, BufRead, Read, Write};

use serde_json::{Value, json};

use crate::library::Library;

mod schema;
#[cfg(test)]
mod tests;
mod tools;

const VERSION: &str = "2025-11-25";
const MAX_FRAME: u64 = 8 * 1024 * 1024;

#[derive(Default)]
struct Session {
    version: Option<&'static str>,
    ready: bool,
}

pub fn serve(library: Library) -> io::Result<()> {
    run(library, io::stdin().lock(), io::stdout().lock())
}

fn run(mut library: Library, mut input: impl BufRead, mut output: impl Write) -> io::Result<()> {
    let mut session = Session::default();
    let mut line = Vec::new();
    loop {
        line.clear();
        let size = input
            .by_ref()
            .take(MAX_FRAME + 1)
            .read_until(b'\n', &mut line)?;
        if size == 0 {
            return Ok(());
        }
        let reply = if size as u64 > MAX_FRAME {
            if !line.ends_with(b"\n") {
                input.skip_until(b'\n')?;
            }
            failure(Value::Null, -32600, "Request exceeds 8 MiB")
        } else {
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            match serde_json::from_slice(&line) {
                Ok(Value::Array(batch))
                    if session.version == Some("2025-03-26") && !batch.is_empty() =>
                {
                    // Keep only one result in memory, even for batches of file reads.
                    let mut started = false;
                    for message in batch {
                        if let Some(reply) = session.handle(&mut library, message) {
                            output.write_all(if started { b"," } else { b"[" })?;
                            serde_json::to_writer(&mut output, &reply)?;
                            started = true;
                        }
                    }
                    if started {
                        output.write_all(b"]\n")?;
                        output.flush()?;
                    }
                    continue;
                }
                Ok(message) => match session.handle(&mut library, message) {
                    Some(reply) => reply,
                    None => continue,
                },
                Err(_) => failure(Value::Null, -32700, "Parse error"),
            }
        };
        serde_json::to_writer(&mut output, &reply)?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
}

fn failure(id: Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0", "id":id, "error":{"code":code, "message":message}})
}

impl Session {
    fn handle(&mut self, library: &mut Library, mut request: Value) -> Option<Value> {
        let invalid = || Some(failure(Value::Null, -32600, "Invalid Request"));
        if request["jsonrpc"] != "2.0" {
            return invalid();
        }
        let Some(method) = request["method"].as_str() else {
            // Responses from clients must not trigger a response loop.
            if request.get("id").is_some()
                && (request.get("result").is_some() || request.get("error").is_some())
            {
                return None;
            }
            return invalid();
        };
        let Some(id) = request.get("id") else {
            if method == "notifications/initialized" && self.version.is_some() {
                self.ready = true;
            }
            // A notification can never invoke a tool, including a destructive one.
            return None;
        };
        if !(id.is_string() || id.is_i64() || id.is_u64()) {
            return invalid();
        }
        let id = id.clone();
        let mut params = request
            .as_object_mut()?
            .remove("params")
            .unwrap_or_else(|| json!({}));
        let bad_params = |message: &str| Some(failure(id.clone(), -32602, message));
        let Some(fields) = params.as_object_mut() else {
            return bad_params("Expected a params object");
        };
        fields.remove("_meta");
        let result = match request["method"].as_str()? {
            "ping" => json!({}),
            "initialize" if self.version.is_none() => {
                let Some(requested) = params["protocolVersion"].as_str() else {
                    return bad_params("Expected protocolVersion");
                };
                if !params["capabilities"].is_object()
                    || !params["clientInfo"]["name"].is_string()
                    || !params["clientInfo"]["version"].is_string()
                {
                    return bad_params(
                        "Expected capabilities and clientInfo with name and version",
                    );
                }
                let version = match requested {
                    "2024-11-05" => "2024-11-05",
                    "2025-03-26" => "2025-03-26",
                    "2025-06-18" => "2025-06-18",
                    _ => VERSION,
                };
                self.version = Some(version);
                json!({
                    "protocolVersion": version,
                    "capabilities": {"tools":{"listChanged":false}},
                    "serverInfo": {"name":env!("CARGO_PKG_NAME"), "version":env!("CARGO_PKG_VERSION")}
                })
            }
            "initialize" => return Some(failure(id, -32600, "Already initialized")),
            "tools/list" | "tools/call" if !self.ready => {
                return Some(failure(id, -32002, "Server not initialized"));
            }
            "tools/list" => {
                if !fields.is_empty() {
                    return bad_params("No tools cursor is available");
                }
                schema::list()
            }
            "tools/call" => {
                if !fields
                    .entry("arguments")
                    .or_insert_with(|| json!({}))
                    .is_object()
                {
                    return bad_params("Expected an arguments object");
                }
                let tool: tools::Tool = match serde_json::from_value(params) {
                    Ok(tool) => tool,
                    Err(error) => return bad_params(&error.to_string()),
                };
                match tool.execute(library) {
                    Ok(data) => {
                        let mut result = json!({"content":[{"type":"text"}], "isError":false});
                        result["content"][0]["text"] = Value::String(data.to_string());
                        if !matches!(self.version, Some("2024-11-05" | "2025-03-26")) {
                            result["structuredContent"] = data;
                        }
                        result
                    }
                    Err(error) => {
                        json!({"content":[{"type":"text", "text":error.to_string()}], "isError":true})
                    }
                }
            }
            _ => return Some(failure(id, -32601, "Method not found")),
        };
        let mut reply = json!({"jsonrpc":"2.0", "id":id});
        reply["result"] = result;
        Some(reply)
    }
}
