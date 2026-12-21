# kite-ext-json

Kite 的 **JSON 编辑器**扩展（复刻 uTools「JSON 编辑器」），Rust + CPUI 纯 CPU 立即模式渲染（`kite-sdk` 0.2 / 插件 ABI v1），无 WebView、无第三方 JSON 依赖。

![JSON 编辑器截图](docs/screenshot.png)

## 扩展功能

### JSON 编辑器（关键字 `json`）

输入 `json ` 进入，关键字之后的内容会作为初始数据：

- **多行编辑器**：CPUI `textarea`，等宽字体、不自动换行（超长行可横向滚动）；光标、选区、鼠标点击定位、
  `Shift`+方向键、`Home` / `End`、`Ctrl+A/C/V/X`、撤销 / 重做、右键编辑菜单、IME 与滚动都由 CPUI 提供；
- **语法反馈**：实时解析当前文本。合法时标题右侧显示「JSON 有效」；非法时在标题与状态栏显示错误信息与
  行 / 列号，并用红色背景标出出错行；状态栏实时显示光标行列、总行数与字符数；
- **工具栏**（小按钮，悬停有说明）：
  - **格式化**：按 2 空格缩进重新格式化（替换编辑器内容，光标回到开头）；
  - **去注释**：去掉字符串之外的 `//` 与 `/* */` 注释后格式化；出错时保留去注释后的文本并提示行列号；
  - **压缩并复制**：压缩为单行 JSON 并复制到剪贴板；
  - **转义复制**：压缩后再转义成 JSON 字符串内容（去掉最外层引号）并复制；
  - **转 XML**：按旧版规则把 JSON 转成 XML 并复制（`@attr` 属性、`#text` / `#cdata`、数组同名元素等）；
  - **转 TypeScript**：按 JSON 结构生成 `interface` / `type` 并复制；
  - **从剪贴板导入**：读取剪贴板文本；是合法 JSON 就格式化载入，是 `a=1&b=2` 形式的 URL 参数就转换后载入；
  - **URL 参数 → JSON**：展开输入面板，把 `a=1&b=hello+world&user[name]=kite&list[]=x&list[]=y`
    转换为格式化 JSON（支持嵌套 key、重复 key 合并为数组、`+` 作为空格与 UTF-8 百分号解码）；
  - 复制操作通过 `ctx.copy_text` 写入剪贴板并触发宿主 toast；操作结果与错误同时显示在插件底部状态栏。
- **JS 风格过滤**（保留旧版的纯 Rust 求值器）：在过滤框输入表达式，编辑区切换为只读的格式化结果；
  过滤框有内容时右侧显示清除按钮，清空后恢复编辑。支持
  - 路径：`.key.subkey`、`.[0][1]`、`.items[1].val`、`["key"]`、负下标；
  - 数组方法：`.items.map(x => x.name)`、`.items.filter(x => x.active == true)`、`.length`、`.keys()`、`.values()`；
  - 比较条件：`==`、`!=`、`>`、`>=`、`<`、`<=`（右侧为 JSON 字面量）以及真值判断；
  - 过滤表达式或 JSON 有错时，保留源文本的编辑状态，并在状态栏显示错误原因。

![过滤表达式只读预览](docs/filter.png)

- **自动带入内容**：
  - `json {"a":1}` → 解析并格式化到编辑器（`json [1,2,3]` 同理）；解析失败时保留原文并提示错误位置；
  - `json url a=1&b=2` → 把 `url` 之后的部分当作 URL 参数转换（也接受 `url:` / `url=` 前缀，大小写不敏感）；
  - 关键字后为空时，第一帧尝试读取剪贴板：若其中是合法 JSON（对象或数组）就自动载入并格式化；
  - 以上都没有时载入内置示例 JSON；
  - 编辑器还没被手动修改时，之后在搜索框中继续输入的内容会继续按上面的规则重新载入（方便「回车进入后直接打 JSON」）；
    一旦在编辑器里输入或执行工具栏转换，就不会再用查询覆盖编辑内容。之后仍可随时用「从剪贴板导入」手动载入。

![URL 参数转 JSON](docs/url-params.png)

### 与旧版（GPUI，`kite-sdk` 0.1）的差异

插件 ABI v1 每个 DLL 只有一个关键字，旧的多命令 / 多别名不再支持；编辑器能力也随 CPUI 控件做了简化：

| 旧版 | 0.2.0（CPUI / 插件 ABI v1） |
| --- | --- |
| 关键字 / 别名：`json`、`jsoneditor`、`json编辑器`、`json格式化`、`格式化json`、`jsonformat`、`json工具`、`jsongj`、`gj` | 只有 `KEYWORD = "json"` |
| 独立命令 `urlparams2json`（别名 `urlparams`、`url参数转json`、`query2json` 等） | 合并为 `json url a=1&b=2` 子模式与工具栏「URL 参数 → JSON」面板 |
| 行号、代码折叠、折叠全部 / 展开全部、按 token 的语法高亮（Key / 字符串 / 数字 / 关键字 / 标点） | **已移除**。CPUI 0.4.2 的 `textarea` 不提供按片段设置文字颜色的接口（`highlight` 只能画背景），也没有折叠 / 行号接口；改为纯等宽文本 + 错误行红色背景高亮 |
| 自绘光标、点击定位、选区、滚动、IME 等（`kite_extension_input_v1` / `caret_v1` 事件桥接） | 全部由 CPUI `textarea` 内置，不再导出旧事件符号 |
| 底部图标工具条 + 右下角提示条 | 小按钮工具栏（带文字与 tooltip）+ 底部状态栏（`ctx.copy_text` 同时触发宿主 toast） |
| 过滤结果只读预览 | 保留，仍以只读 `textarea` 展示 |
| 剪贴板自动载入 / 查询自动带入 | 保留；另加「从剪贴板导入」按钮 |
| 去注释、压缩、转义复制、XML / TypeScript 转换、JS 过滤 | 纯逻辑原样保留（`src/json_core.rs`），行为与旧版一致 |

## 安装

从本仓库的 [Releases](https://github.com/kite-official/kite-ext-json/releases) 下载最新的
`kite-ext-json-windows-x64.zip`，解压得到 `kite_ext_json.dll`，放到 `%APPDATA%\Kite\extensions\`
（或 `kite.exe` 同级目录的 `extensions\` 下）；也可以设置环境变量 `KITE_PLUGIN_DIR` 指向 DLL 所在目录
（设置后宿主只扫描该目录，适合本地联调）：

```text
kite.exe
extensions/
  kite_ext_json.dll
```

重启 Kite，在 **设置 → 扩展** 中确认已加载，然后在搜索框输入 `json `（关键字 + 空格）进入。
DLL 必须基于 `kite-sdk` 0.2 与 CPUI 0.4.2 构建；旧版 GPUI 扩展 DLL 无法在新宿主中加载。

## 本地开发

扩展是一个独立的 Cargo 包，依赖同级检出的 Kite 源码提供的 `kite-sdk` 0.2
（路径 `../kite/crates/kite-sdk`），**不再需要**放进 Kite 的 Cargo workspace：

```powershell
# 目录布局：..\kite 是 Kite 源码（包含 crates\kite-sdk），本仓库与它同级
cd D:\...\kite-ext-json
cargo test
cargo build --release
# 产物：target\release\kite_ext_json.dll
```

把 DLL 复制到 `%APPDATA%\Kite\extensions\`，或设置 `KITE_PLUGIN_DIR` 指向含 DLL 的目录后重启 Kite。

也可以用仓库自带的 `.github/workflows/release.yml` 在 GitHub Actions 上构建（`windows-latest`，Rust 1.100.0）：
它检出本仓库与 `kite-official/kite` 的 `main`（提供 `kite-sdk` 0.2 / CPUI 0.4.2），运行 `cargo test` 与
`cargo build --release`，打包 `kite-ext-json-windows-x64.zip`，推送 `v*` 标签时发布到 Releases。

`Cargo.lock` 随仓库提交，并把 `cpui-render` / `cpui-icons` 固定在 0.4.2，与宿主构建时使用的版本一致；
`cpui` 本身在 `Cargo.toml` 中固定为 `=0.4.2`。

## 目录结构

```text
Cargo.toml                      包名、cdylib 目标、kite-sdk 路径依赖、cpui = "=0.4.2"
Cargo.lock                      固定依赖版本（cpui / cpui-render / cpui-icons 均为 0.4.2）
src/lib.rs                      Plugin 实现、CPUI 界面、自动带入 / 工具栏 / 过滤预览状态、纯函数与单元测试
src/json_core.rs                手写 JSON 解析 / 格式化 / 压缩 / 转义、去注释、XML / TypeScript 转换、
                                URL 参数解析、JS 风格过滤子集与对应单元测试（无 UI 依赖）
docs/screenshot.png             插件界面截图（默认示例 JSON）
docs/filter.png                 过滤表达式只读预览截图
docs/url-params.png             `json url ...` 子模式截图
.github/workflows/release.yml   独立构建并发布 DLL
README.md
LICENSE
```

## 许可

MIT
