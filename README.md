# kite-ext-json

Kite 的 **JSON 编辑器**扩展（复刻 uTools「JSON 编辑器」），原生 Rust + GPUI 实现，无 WebView、无第三方 JSON 依赖。

![JSON 编辑器截图](docs/screenshot.png)

按 `Ctrl + D` 可分离为独立窗口：

![JSON 编辑器独立窗口](docs/detached.png)

## 扩展功能

### JSON 编辑器（关键字 `json`）

输入 `json`（或 `jsoneditor`、`json编辑器`、`json格式化`、`格式化json`、`jsonformat`、`json工具`、`jsongj`、`gj`）回车进入：

- **原生文本编辑器**：行号、代码折叠（行号右侧箭头可折叠/展开，底部可一键折叠全部 / 展开全部）、语法高亮
  （Key / 字符串 / 数字 / `true`/`false`/`null`）、选区高亮、光标、点击定位光标、鼠标滚轮滚动、
  方向键 / `Shift`+方向键 / `Home` / `End` / `Delete`、`Ctrl+A/C/V/X`；
- **底部工具条**（图标按钮，紧凑无圆角）：`{}` 重新格式化、折叠全部、展开全部、去除注释、压缩 JSON 并复制、
  压缩转义 JSON 并复制、JSON 转 XML 并复制、JSON 转 TypeScript 并复制，操作结果与解析错误（带行列号）
  以右下角提示条显示；
- **JS 过滤**：底部灰色输入区输入过滤表达式，结果实时显示在上方（只读预览），支持
  - 路径：`.key.subkey`、`.[0][1]`、`.items[1].val`、`["key"]`
  - 数组方法：`.items.map(x => x.name)`、`.items.filter(x => x.active == true)`、`.length`、`.keys()`、`.values()`
  - 比较条件：`==`、`!=`、`>`、`>=`、`<`、`<=`
- **自动带入内容**：在关键字后直接跟 JSON（`json {"a":1}`）或剪贴板中已有合法 JSON 时，会自动解析并格式化；
  解析失败时保留原文并给出错误位置。

### URL Params 转 JSON（关键字 `urlparams2json`）

输入 `urlparams2json`（或 `urlparams`、`url参数转json`、`query2json` 等）回车进入，粘贴或输入
`a=1&b=hello+world&user[name]=kite&list[]=x&list[]=y` 形式的 URL 参数后自动转换为 JSON：

- 支持嵌套 key（`user[name]`、`a[b][0][]`）与重复 key（自动合并为数组）；
- 支持 `+` 作为空格与 UTF-8 百分号解码。

## 安装

从本仓库的 [Releases](https://github.com/kite-official/kite-ext-json/releases) 下载最新的
`kite-ext-json-windows-x64.zip`，解压得到 `kite_ext_json.dll`，放到 `kite.exe` 同级目录的
`extensions\` 下（或 `%APPDATA%\Kite\extensions\`）：

```text
kite.exe
extensions/
  kite_ext_json.dll
```

打开 Kite 输入 `json` 即可看到「JSON 编辑器」扩展，回车打开。
扩展 DLL 需要与 Kite 启动器来自同一构建渠道（同一 `kite-sdk` / `gpui` / 工具链，CI 已自动保证）。
键盘/文本输入通过扩展导出的 `kite_extension_input_v1` 转发到扩展，需要支持该约定的 Kite 启动器。

## 本地开发

本地联调时把本仓库放进 Kite 源码的 `extensions/` 目录下构建，确保产物与启动器 ABI 一致：

```powershell
git clone https://github.com/kite-official/kite.git ..\kite
# 将本仓库放到 ..\kite\extensions\kite-ext-json（或直接在该目录开发）
cd ..\kite
cargo test -p kite-ext-json
cargo build --workspace
# 运行 target\debug\kite.exe；扩展 DLL 位于同一 target 目录
```

也可以直接推送到 GitHub 让 Actions 构建（推荐）。仓库自带的 `.github/workflows/release.yml` 调用
[kite-build-actions](https://github.com/kite-official/kite-build-actions) 的 `build-extension.yml`：
检出 `kite_ref` 指定的 Kite 工作区 → 拷入扩展 → 运行 `cargo test` / `cargo build --release` →
打包 `kite-ext-json-windows-x64.zip` 并在推送 `v*` 标签时创建 Release。

## 目录结构

```text
Cargo.toml                      包名、cdylib 目标、kite-sdk 路径依赖（../../crates/kite-sdk）
src/lib.rs                      手写 JSON 解析/格式化/转义、去注释、XML / TypeScript 转换、折叠计算、
                                URL 参数解析、JS 过滤子集、语法高亮与 GPUI 编辑器、矢量图标绘制、
                                export_extension!、kite_extension_input_v1、单元测试
.github/workflows/release.yml   调用 kite-build-actions 构建并发布 DLL
README.md
LICENSE
```

## 许可

MIT
