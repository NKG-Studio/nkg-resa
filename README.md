![NKG Resa 概念图：图片、3D 模型与便签混排在无限画布上](docs/assets/concept.webp)

# NKG Resa

把图片、3D 模型、文件和便签收在本地素材库里。按项目建多级分类，用彩色标签标记风格和用途。同一份素材可以放进多个分类、多个画布，原文件只存一份。

## 安装

Windows 需要 Rust 稳定版（MSVC）、Visual Studio C++ Build Tools 和 Windows SDK。在仓库根目录执行：

```powershell
cargo build --release --locked
.\target\release\nkg-resa.exe
```

可以单独复制 `nkg-resa.exe` 运行。默认素材库在 `%LOCALAPPDATA%\nkg-resa`。首次打开旧库时，原来的卡片会保留在默认画布上。升级前建议先关闭旧版，备份整个库目录。

## 整理素材

- 把文件拖进素材库。按住 `Ctrl` 多选，按 `Shift` 连选。把选中的素材拖到分类上，也可以批量加标签、收藏或换分类。
- `Ctrl+K` 搜索。用空格分隔多个关键词，比如 `火星车 写实`。把常用的筛选条件保存成智能分类，新素材符合条件就会出现在里面。
- 选中素材后添加到画布。拖空白处平移，滚轮缩放，双击空白处新建便签。拖标题移动卡片，拖右下角调大小。拖动 OBJ 或自包含 GLB 旋转，双击复位。`Ctrl+0` 查看整张画布。
- 每张画布单独保存位置、尺寸和模型朝向。名称、备注和便签正文在各画布间共享。从画布移除只删引用，在素材库删除会移除所有引用。
- 按 `L` 或点击底部斜箭头，从一张卡片拖到另一张画出有向连线。右键点线断开，`Esc` 退出连线模式。移除卡片会清掉当前画布上连到它的线。
- 拖顶部空白处移动窗口，双击最大化或还原，拖边缘调整大小。

## 接入 AI

把下面这项加到支持 stdio 的 MCP 客户端配置中，`command` 换成 EXE 的绝对路径。客户端会启动本地进程，无需打开桌面窗口。

```json
{
  "mcpServers": {
    "nkg-resa": {
      "command": "D:/Apps/nkg-resa.exe",
      "args": ["mcp"]
    }
  }
}
```

如果桌面端用 `nkg-resa.exe --data-dir D:/Art` 打开素材库，MCP 的 `args` 也改成 `["--data-dir", "D:/Art", "mcp"]`。

可以直接让 AI 整理素材：“在 BrickWorld 分类里找带写实标签的载具，建一张载具参考画布，把图片放上排，模型放下排。给缺少备注的素材加上待整理标签。”

AI 可以用 `list_edges` 查看一张画布的连线，用 `connect_items` 和 `disconnect_items` 连接或断开卡片。参数 `board` 是画布 ID，`source` 和 `target` 是画布上两个素材的 ID。
MCP 有读写权限，能读取原文件、导入本机文件、修改和删除素材。只接入可信客户端，建议保留客户端对写入和删除操作的审批。

脚本也可以直接调用 `nkg-resa.exe search "火星车 轮胎"` 或 `nkg-resa.exe export`。两者都输出 JSON，包含文件路径、分类与标签、收藏状态和各画布上的位置与视角。搜索匹配文字和关联名称，不自动识别图片内容。
