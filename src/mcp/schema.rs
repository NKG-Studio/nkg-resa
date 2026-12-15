use serde_json::{Value, json};

use super::tools::{CHUNK, MAX_CHUNK, MAX_PAGE, PAGE};

fn object(properties: Value, required: &[&str]) -> Value {
    let mut result = json!({"type":"object", "additionalProperties":false, "required":required});
    result["properties"] = properties;
    result
}

fn paged(mut properties: Value, required: &[&str]) -> Value {
    properties["offset"] = json!({"type":"integer","minimum":0,"default":0});
    properties["limit"] = json!({"type":"integer","minimum":1,"maximum":MAX_PAGE,"default":PAGE});
    object(properties, required)
}

fn tool(name: &str, description: &str, input: Value, read_only: bool, destructive: bool) -> Value {
    let mut entry = json!({
        "name":name, "description":description,
        "annotations":{"readOnlyHint":read_only,"destructiveHint":destructive,"openWorldHint":false}
    });
    entry["inputSchema"] = input;
    entry
}

pub(super) fn list() -> Value {
    let id = json!({"type":"integer","minimum":1});
    let optional_id = json!({"type":["integer","null"],"minimum":1});
    let ids = json!({"type":"array","items":id,"minItems":1});
    let name = json!({"type":"string","minLength":1,"maxLength":255});
    let text = json!({"type":"string","maxLength":100000});
    let filter = object(
        json!({
            "query":{"type":"string", "description":"多个关键词空格分隔，匹配名称、正文、分类、标签和画布；最多 4096 字节。"},
            "kind":{"enum":["", "image","model","file","note"],"type":"string"},
            "folder":optional_id,
            "tags":{"type":"array","items":id,"description":"必须同时具备的标签 ID"},
            "favorite":{"type":"boolean","description":"true 只查收藏"},
            "unfiled":{"type":"boolean","description":"true 只查未归入文件夹的素材"},
            "days":{"type":["integer","null"],"minimum":1,"description":"最近几天添加"},
            "board":optional_id
        }),
        &[],
    );
    let delete = object(
        json!({"id":id,"confirm":{"type":"boolean","const":true}}),
        &["id", "confirm"],
    );
    let changes = object(
        json!({
            "favorite":{"type":"boolean"},
            "add":{"type":"array","items":id},
            "remove":{"type":"array","items":id},
            "replace_folders":{"type":"boolean", "description":"清空旧文件夹关系后再添加，保留标签。"}
        }),
        &[],
    );
    let placement = object(
        json!({
            "board":id,"item":id,"x":{"type":"number"},"y":{"type":"number"},
            "width":{"type":"number","minimum":80,"maximum":4096},
            "angles":{"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2,"description":"[yaw, pitch]，弧度，默认视角可用 [0.55, 0.31]。"}
        }),
        &["board", "item", "x", "y", "width", "angles"],
    );
    let mut update = object(json!({"id":id,"name":name,"text":text}), &["id"]);
    update["anyOf"] = json!([{"required":["name"]},{"required":["text"]}]);
    let mut node = object(
        json!({
            "id":{"type":"integer","minimum":0,"default":0},
            "kind":{"type":"string","enum":["folder","group","tag","smart","board"]},
            "name":name, "parent":optional_id,
            "color":{"type":["string","null"],"pattern":"^#[a-fA-F0-9]{6}$"},
            "filter":{"anyOf":[filter,{"type":"null"}]}
        }),
        &["kind", "name"],
    );
    node["if"] = json!({"properties":{"kind":{"const":"smart"}}});
    node["then"] = json!({"required":["filter"],"properties":{"filter":{"type":"object"}}});
    node["else"] = json!({"properties":{"filter":{"type":"null"}}});
    let edge = object(
        json!({"board":id,"source":id,"target":id}),
        &["board", "source", "target"],
    );
    let tools = vec![
        tool(
            "list_edges",
            "分页查看指定画布中的有向连线，source 和 target 为素材 ID。",
            paged(json!({"board":id}), &["board"]),
            true,
            false,
        ),
        tool(
            "connect_items",
            "从 source 向 target 连线。两个不同素材必须已在同一画布。",
            edge.clone(),
            false,
            false,
        ),
        tool(
            "disconnect_items",
            "移除指定方向的连线，保留卡片。",
            edge,
            false,
            true,
        ),
        tool(
            "search_items",
            "按 ID 升序分页查素材，省略 filter 查全部；文件夹含后代。返回路径、前 320 字、收藏、创建时间（Unix 秒）和 links 节点 ID。下页传 next_offset，null 表示结束。",
            paged(json!({"filter":filter}), &[]),
            true,
            false,
        ),
        tool(
            "apply_smart",
            "用智能分类 ID 动态筛选素材，分页与 search_items 相同，不修改分类。",
            paged(json!({"id":id}), &["id"]),
            true,
            false,
        ),
        tool(
            "get_item",
            "按素材 ID 查看完整正文、库内路径、收藏、创建时间、关联节点 ID 和所有画布位置。",
            object(json!({"id":id}), &["id"]),
            true,
            false,
        ),
        tool(
            "read_file",
            "按素材 ID 读取库内文件。offset 与 length 按字节；每块 base64 独立解码。next_offset 为 null 时结束。便签用 get_item。",
            object(
                json!({
                    "id":id,"offset":{"type":"integer","minimum":0,"default":0},
                    "length":{"type":"integer","minimum":1,"maximum":MAX_CHUNK,"default":CHUNK}
                }),
                &["id"],
            ),
            true,
            false,
        ),
        tool(
            "import_file",
            "从本机绝对路径复制普通文件到库（最大 1 GiB），保留源文件，不放上画布。",
            object(json!({"path":{"type":"string","minLength":1}}), &["path"]),
            false,
            false,
        ),
        tool(
            "create_note",
            "在素材库新建便签，不放上画布。",
            object(json!({"name":name,"text":text}), &["name"]),
            false,
            false,
        ),
        tool(
            "update_item",
            "按 ID 改名称或正文，省略字段保持不变。禁止改扩展名或覆盖文件。",
            update,
            false,
            true,
        ),
        tool(
            "delete_item",
            "仅经用户确认后永久删除库内素材及全部画布引用，最后一个引用删除后库内文件也会被清理。仅从画布移除请用 unplace_items。",
            delete.clone(),
            false,
            true,
        ),
        tool(
            "list_nodes",
            "分页列出文件夹、标签组、标签、智能分类和画布。用节点 ID 解析素材的 links 或查询画布位置。",
            paged(json!({}), &[]),
            true,
            false,
        ),
        tool(
            "put_node",
            "省略 id 或设 0 新建，否则完整更新，未传可选字段将清空。folder 可指定父文件夹；tag 可指定父标签组；smart 须给 filter。",
            node,
            false,
            true,
        ),
        tool(
            "delete_node",
            "仅经用户确认后删除节点。保留素材，子节点移到根级；被智能分类引用的节点和最后一张画布不可删除。",
            delete,
            false,
            true,
        ),
        tool(
            "organize_items",
            "批量修改素材收藏和关联，items 为素材 ID；changes.add/remove 为文件夹或标签 ID。",
            object(
                json!({"items":ids,"changes":changes}),
                &["items", "changes"],
            ),
            false,
            true,
        ),
        tool(
            "list_placements",
            "分页查询画布引用。board 为画布 ID，省略查全部画布。",
            paged(json!({"board":id}), &[]),
            true,
            false,
        ),
        tool(
            "place_items",
            "批量放置素材。按画布 ID 与素材 ID 新增或覆盖位置、宽度和模型视角，不修改其他画布。",
            object(
                json!({"placements":{"type":"array","items":placement,"minItems":1}}),
                &["placements"],
            ),
            false,
            true,
        ),
        tool(
            "unplace_items",
            "从指定画布移除一组素材 ID 的引用，保留素材和其他画布的引用。",
            object(json!({"board":id,"items":ids}), &["board", "items"]),
            false,
            true,
        ),
    ];
    let mut result = json!({});
    result["tools"] = Value::Array(tools);
    result
}
