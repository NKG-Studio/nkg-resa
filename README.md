![NKG Resa 概念图：图片、3D 模型与便签混排在无限画布上](docs/assets/concept.webp)

# NKG Resa

在本地无限画布上整理图片、3D 模型和便签。按名称、备注和类型搜索素材，也可以让 AI 通过命令行读取结果。搜索只匹配文字，不识别图片内容。

## 安装与使用

安装 Rust 稳定版和 Node.js 22，在仓库根目录运行：

```sh
npm ci
npm run build
cargo run --release --locked
```

程序会打开浏览器窗口。在终端按 `Ctrl+C` 停止服务。

- 拖入图片、OBJ 或自包含的 GLB。拖动模型可旋转，双击复位。
- 拖动空白处平移，滚轮缩放，双击空白处新建便签。`Ctrl+0` 查看全部，`Ctrl+K` 搜索。
- 在 `target/release` 目录运行 `./nkg-resa search "火星车 轮胎"` 查找同时包含两个词的条目，或运行 `./nkg-resa export` 导出全库 JSON。结果包含本地文件路径。

Windows 默认库在 `%LOCALAPPDATA%\nkg-resa`。指定其他库时，启动和检索都用同一个 `--data-dir`。
