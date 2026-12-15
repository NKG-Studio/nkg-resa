![NKG Resa 概念图：图片、3D 模型与便签混排在无限画布上](docs/assets/concept.webp)

# NKG Resa

把参考图和模型拖到同一张画布上，双击空白处记下想法。比如给一张照片写上「火星车，轮胎纹理」，过几个月搜「轮胎」就能找到它，AI 也能从命令行拿到对应的本地文件路径。

## 启动

安装 Rust 稳定版和 Node.js 22，在仓库根目录运行：

```sh
npm ci
npm run build
cargo run --release --locked
```

生成的 `target/release/nkg-resa`（Windows 下是 `nkg-resa.exe`）已包含界面，运行时不用 Node.js。Rust 程序只监听本机，启动时打开浏览器窗口。手动访问可加 `--no-open`，在终端按 Ctrl+C 停止服务。

## 画布

- 拖动空白处平移，滚轮围绕指针缩放。`Ctrl+0` 查看全部，`Ctrl+K` 搜索。
- 拖动卡片标题移动素材，选中后拖右下角改变尺寸。
- 在模型上拖动旋转，双击复位。模型用自包含的 GLB 或 OBJ，外部贴图请先打包进 GLB。

## 让 AI 查素材

```sh
nkg-resa search "火星车 轮胎"
nkg-resa export
```

两条命令都输出 JSON 数组。`search` 在名称、文字和类型里找同时包含所有关键词的条目，`export` 列出整个库。`path` 指向库内副本，便签的 `path` 为 `null`。索引按文字匹配，不会自动识别图片内容。把导出结果交给外部服务前，先检查便签和本地路径。

Windows 默认把库放在 `%LOCALAPPDATA%\nkg-resa`。用 `nkg-resa --data-dir D:/Art` 指定其他位置，检索时也用同一个目录，如 `nkg-resa --data-dir D:/Art search "轮胎"`。备份时先退出程序，再复制整个库目录。
