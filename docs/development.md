# JSON 编辑器开发指南

[返回首页](../README.md) · [本地开发与验证](#本地开发与验证) · [CI 与发布](#ci-与发布) · [目录结构](#目录结构)

本扩展使用 `kite-sdk` 0.3、插件 ABI v1 和 CPUI 0.4.2。构建前请先准备包含 `kite_sdk::panel` 的 [Kite 源码](https://github.com/huisunan/kite)。

| 修改内容 | 源码 | 参考 |
| --- | --- | --- |
| 输入事件、画布、按钮和提示 | [lib.rs](../src/lib.rs) | [界面与交互](#界面与交互) · [底部工具条](#底部工具条) |
| 光标、选区、语法着色与折叠 | [editor.rs](../src/editor.rs) | [编辑与键盘](#编辑与键盘) · [折叠](#折叠) |
| 解析、格式转换与过滤 | [json_core.rs](../src/json_core.rs) | [过滤示例](../README.md#过滤与预览) · [自动带入内容](#自动带入内容) |

## 运行环境

将 `kite/` 和 `kite-ext-json/` 放在同一个父目录下，保持 `kite-ext-json/Cargo.toml` 中的相对路径 `../kite/crates/kite-sdk` 有效。宿主和扩展应使用相同的 Rust 工具链。以下命令从 `kite-ext-json` 根目录执行。

```sh
cargo test --locked
```

测试覆盖 JSON 转换、语法着色、折叠、UTF-8 编辑、撤销与重做、过滤及工具栏布局。离屏交互测试还会模拟双击选择引号内的内容、拖选、键入、快捷键、滚轮和提示消失。

## 本地开发与验证

### macOS

准备 Xcode 命令行工具，构建两种架构并生成通用 ZIP：

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
cargo build --locked --release --target aarch64-apple-darwin --target x86_64-apple-darwin
bash tools/package-macos.sh
```

产物位于 `dist/kite-ext-json-macos-universal.zip`。[打包脚本](../tools/package-macos.sh)会合并两个架构、签名并校验动态库。默认使用临时签名，可用 `KITE_CODESIGN_IDENTITY` 指定签名身份。用支持 macOS 的 Kite 源码验证实际安装包：

```sh
KITE_DATA_DIR="$(mktemp -d)" KITE_TEST_JSON_ZIP="$PWD/dist/kite-ext-json-macos-universal.zip" \
  cargo test --manifest-path ../kite/Cargo.toml --release --locked -p kite-launcher \
  --test macos_extension install_and_render_json_release -- --ignored
```

### Windows

使用 x64 MSVC 工具链，构建产物为 `target\release\kite_ext_json.dll`：

```powershell
cargo build --locked --release --target-dir target
```

### 离屏预览

离屏交互测试默认不写文件。设置 `KITE_JSON_SHOT_DIR` 后会输出 BMP 快照，覆盖默认画面、折叠、过滤、选区、滚动和浅色主题等状态。以下命令使用 PowerShell：

```powershell
$env:KITE_JSON_SHOT_DIR = "$PWD\target\json-shots"
mkdir $env:KITE_JSON_SHOT_DIR -Force
cargo test --locked --target-dir target offscreen_pointer_and_keyboard_harness -- --nocapture
```

要检查扩展在宿主中的实际效果，可先在 Kite 仓库执行 `cargo build --release -p kite-launcher --bin kite-preview`，再回到扩展目录运行以下命令。使用隔离目录，避免覆盖日常安装的插件：

```powershell
$preview = "..\kite\target\release\kite-preview.exe"
$w = Join-Path $env:TEMP "kite-json-preview"
mkdir "$w\plugins","$w\data" -Force
Copy-Item target\release\kite_ext_json.dll "$w\plugins\" -Force
$env:KITE_DATA_DIR = "$w\data"
$env:KITE_PLUGIN_DIR = "$w\plugins"
& $preview "$w\shot.bmp" --ext-keyword json --frames 4
```

加 `--light` 可预览浅色主题。传入 `--query` 可检查带参数的命令，示例见[浅色 URL 参数转换](editor-light.png)和[深色 JSON 格式化](editor-dark.png)。不传参数且剪贴板没有有效对象或数组时，会显示[默认示例](screenshot.png)。

### 手动安装

验证日常使用的版本时，可以将 ZIP 拖入 Kite。若要手动替换动态库，请先退出 Kite，备份原文件，再将新文件复制到对应位置：

| 系统 | 默认安装路径 |
| --- | --- |
| Windows x64 | `%APPDATA%\Kite\extensions\kite_ext_json.dll` |
| macOS | `~/Library/Application Support/Kite/extensions/libkite_ext_json.dylib` |

## CI 与发布

[GitHub Actions 工作流](../.github/workflows/release.yml) 将扩展和 `huisunan/kite` 的 `main` 分支检出到同级目录，在 Windows 和 macOS 上并行测试、构建和上传 ZIP。Windows 使用 Rust 1.100.0 MSVC，macOS 生成包含 Apple Silicon 和 Intel 的通用动态库。

推送到 `main`、提交拉取请求或手动运行时只生成构建产物。推送 `v*` 标签且两端均成功后，由一个发布任务创建或更新对应版本，同时上传两个 ZIP。只有发布任务需要写入权限。

## 打开与退出

- 在 Kite 搜索框输入 `json`（可带参数：`json {"a":1}`、`json url a=1&b=2`），按 **Enter** 或点击搜索结果进入；仅输入关键字不会自动进入。
- 进入后键盘焦点交给编辑器。按 `Ctrl + F`（macOS 也支持 `⌘ + F`）在当前文档或过滤预览内查找。查找框打开时由插件先处理 `Esc`，再次按 `Esc` 或点击标签头的 `×` 返回搜索。旧版宿主会直接拦截 `Esc`，应点击查找栏的 `×` 关闭查找。
- 按 `Ctrl + D`（macOS：`⌘ + D`）分离为独立窗口。分离后焦点回到编辑器，可直接输入。

> macOS 上，全选、复制、剪切、粘贴和撤销分别用 `⌘ + A/C/X/V/Z`，重做用 `⌘ + Shift + Z`。以下编辑和过滤示例以 Windows 的 `Ctrl` 组合键为例。

## 界面与交互

`kite_sdk::panel` 提供顶部操作区和主题色。顶部展示文档行数、字节数和常用操作；过滤时改为「筛选预览」，复制按钮读取筛选结果。下方编辑区由 CPUI `Painter` 绘制：

| 元素 | 实现 |
| --- | --- |
| 面板 | 底色 `#191D26`（亮色 `#FFFFFF`），圆角 8，1px 细边框；底部工具条占 38px |
| 行号栏 | 宽 58px，行号右对齐，11.5px 等宽；当前行用琥珀色竖线和浅底色标识 |
| 代码区 | 左起 62px；13px 等宽；行高 20px；顶部内边距 6px；右侧按面板宽度裁剪（无横向滚动） |
| 折叠箭头 | 行号与分隔线之间、中心 x=49；展开为 `⌄`，折叠为 `›`；颜色 `#C5C5C5`；仅 `{`/`[` 且闭合在后续行时出现 |
| 光标 | 1.5×15px 琥珀色 `#F59E0B`，常显（不闪烁）；当前行行号同步变亮 |
| 选区 | `#264F78`（80% 不透明度，即旧版 `#264F78CC`）；跨行时包含换行标记的 6px 余量 |
| 基线/字距 | 按 `Painter::measure(font, prefix)` 计算每个字符边界的 x，光标、选区、点击、拖选与逐 token 文字全部使用同一套位置，中文按实际字宽对齐 |

### 语法着色

语法颜色由 `Palette::for_theme` 设置：

| Token | 深色 | 亮色 |
| --- | --- | --- |
| Key（后跟 `:` 的字符串） | `#9CDCFE` | `#0451A5` |
| String | `#92DEBD` | `#087355` |
| Number（含负数 / 小数 / 指数） | `#FBCD87` | `#AB4E08` |
| `true` / `false` / `null` | `#C7A3F9` | `#8250DF` |
| `{ } [ ] , :` | `#D4D4D4` | `#57606A` |
| 其他文本 / 空白 | `#E6EAF2` | `#24292F` |

行号、折叠箭头、选区、光标都只绘制当前可见行；超出面板右缘的 token 在字符边界处截断。

### 编辑与键盘

- **鼠标**：单击定位光标；双击字段名或字符串值选中引号内的全部内容，双击 `null`、布尔值或数字选中完整值（含负号、小数点和指数）；按住拖动选择文本；`Shift`+点击从原光标处扩展选区；点击行号栏折叠箭头折叠/展开；滚轮在编辑区内按行滚动。
- **导航**：`←` / `→` / `↑` / `↓`；`Home` / `End`；`PageUp` / `PageDown`；`Shift`+上述键扩展选区；折叠块会跳过隐藏行，`←` / `→` 在折叠块边界跳到折叠前/后的可见位置。
- **编辑**：直接键入、输入法组合（预编辑文本带下划线，候选窗跟随光标）、粘贴；`Backspace` / `Delete`；`Enter` 只插入换行（旧版没有自动缩进/括号补全，本版照旧）；`Tab` 插入两个空格。
- **剪贴板与历史**：`Ctrl+A` 全选、`Ctrl+C` 复制（有选区复制选区，否则复制全文）、`Ctrl+X` 剪切选区或当前行（macOS 也支持 `⌘+X`）、`Ctrl+V` 粘贴；`Ctrl+Z` 撤销、`Ctrl+Shift+Z` / `Ctrl+Y` 重做。查找框和过滤框中的剪切不会删除正文。
- 文本与 IME 组合走 CPUI canvas 的 `.ime()` 通道，编辑键 / 快捷键用 `ui.key_pressed_on(...)` 处理；`Ctrl+C/X` 用 `ui.copy_text` 写入剪贴板，不触发宿主的第二层复制 toast，避免与插件自己的提示条重复。
- 中文、Emoji 等 UTF-8 字符按字符边界移动/删除；输入法预编辑文本由 `ui.input().preedit` 绘制，候选位置通过 `Painter::ime_caret` 设置。

### 折叠

- 单行折叠/展开：点击 `{`/`[` 行的折叠箭头；折叠后只保留起始行，隐藏到对应闭括号（含闭括号行，行为与旧版 `visible_rows` 一致），行号仍显示原行号。
- 底部工具条的「折叠全部」「展开全部」；折叠状态在文本编辑/格式化后按当前括号重新计算，无效折叠自动清理。
- 光标位于被折叠隐藏的行时，会归位到折叠起始行末尾；方向键可跨过折叠块到下一可见行。

### 底部工具条

高度 38px，左侧 `this`（40px）与圆角过滤框，右侧 8 个 36×38px 矢量图标按钮，中间有一条 24px 高的细竖线。图标按旧版源码的路径坐标重绘（20px 网格、1.22 倍缩放），顺序、含义与旧版一致：

| # | 图标 | Tooltip | 动作 | 成功 toast |
| --- | --- | --- | --- | --- |
| 1 | `{}` | 格式化 JSON（2 空格缩进） | 解析并 2 空格格式化；光标归 0、折叠/滚动复位 | 已格式化 JSON |
| 2 | 两个向内箭头（旧 `Fold`，小尺寸下近似 `✕`） | 折叠全部 | 折叠所有可折叠行 | 无（旧版无提示） |
| 3 | 两个向外箭头（旧 `Unfold`） | 展开全部 | 展开全部 | 无 |
| 4 | 带斜线的注释框（旧 `Comment`） | 去除注释并格式化 | 去掉字符串外的 `//`、`/* */` 后格式化；解析失败时保留去注释文本并报错 | 已去除注释 |
| — | 细竖线 | — | 分隔前 4 个 / 后 4 个按钮 | — |
| 5 | 上下压缩箭头 + 两条横线（旧 `Compress`） | 压缩 JSON 并复制 | 压缩为单行 JSON 并写剪贴板 | 已复制压缩 JSON |
| 6 | `”`（25px 粗体字形） | 压缩转义 JSON 并复制 | 压缩后转义为 JSON 字符串内容（去最外层引号）并复制 | 已复制压缩转义 JSON |
| 7 | `<>`（旧 `Angle`） | 转换为 XML 并复制 | 按旧规则转 XML（`@attr`、`#text`、`#cdata`、数组同名元素）并复制 | 已复制转换 XML |
| 8 | 折角文档页（旧 `Document`） | 转换为 TypeScript 并复制 | 生成 `interface` / `type` 并复制 | 已复制转换 TypeScript |

- 悬停高亮 `#3C3D40`，按下 `#28292B`；悬停时通过 CPUI `tooltip_with(...).side(Side::Top)` 显示提示文字。
- 成功 / 错误均使用旧版文案；解析错误带行列号，例如 `JSON 解析失败：…（第 1 行，第 2 列）`。
- 复制类操作只写入剪贴板并显示插件自己的 toast，不改编辑器文本；格式化 / 去注释会重置光标、折叠与滚动，且可撤销。

### 提示条（toast）

- 位于编辑区右下角、底部工具条上方 10px：背景 `#252526`，1px 边框为成功色 / 错误色 40% 透明度，文字 12.5px UI 字体；成功 `#34D399`、错误 `#FF8A8A`（亮色主题用对应的深绿 / 深红与浅底）。
- 成功文案如「已自动格式化输入的 JSON」「已格式化 JSON」「已复制压缩 JSON」；错误文案带行列号。**成功 toast 3.2 秒、错误 toast 4.8 秒后自动消失**（`Instant` + `ui.request_repaint_after`）。
- 初始示例状态**不显示 toast**。只有查询/剪贴板自动带入、工具栏操作、复制/剪切、过滤错误等真实事件才产生提示。
- 过滤错误改为一次性 toast（同一错误不重复刷屏）；toast 消失后只读错误预览仍在，继续编辑过滤表达式会重新校验。
- 旧版提示条没有自动消失；这是本版为满足“自动消失计时”而做的有意差异。

### JS 过滤

底部过滤框（占满 `this` 与图标之间的空间）是真正的单行编辑框：点击定位、`←/→/Home/End`、`Shift` 选区、`Ctrl+A/C/X/V`、`Backspace/Delete`、IME 输入（换行会被折叠为空格）。输入时编辑区立即切换为**只读预览**：

- 成功：显示 `json_core::eval_filter` 的格式化结果，行号重新从 1 开始，不显示折叠箭头、选区与光标；支持旧版全部路径 / 数组方法 / 比较条件语法（见 `json_core.rs` 与其测试）。
- 失败：仍切换为只读（显示源文档的完整行），并在右下角显示红色错误 toast（解析错误带行列号）。
- 清空/返回编辑：
  - 删空过滤框（`Backspace` 到空，或 `Ctrl+A`、`Delete`、`Ctrl+X`）后键盘自动回到编辑器；
  - 在过滤框中按 `Enter` 把键盘交回编辑器（过滤预览保留）；
  - 直接点击编辑区（只读预览）会清空过滤并回到源码编辑；
  - 在过滤预览存在时点击编辑器任意位置都会返回编辑；之后继续键入会先清空过滤再修改源码（与旧版输入逻辑一致）。
- 过滤框以 `.items[0].name` 举例；聚焦后隐藏示例并显示光标。

### 自动带入内容

- `json {"a":1}`：解析并格式化，提示「已自动格式化输入的 JSON」；非法 JSON 保留原文并报错（带行列号）。
- `json url a=1&b=hello+world&user[name]=kite`（也接受 `url:` / `url=` 前缀，大小写不敏感）：按旧版规则转换为 JSON 并提示「已转换 N 个 URL 参数」。独立的 `urlparams2json` 命令不再存在。
- 空查询第一帧尝试读取剪贴板：合法 JSON 对象或数组会格式化载入；XML、块式 YAML 和 URL 参数由 `src/import.rs` 转成 JSON。也支持带参数启动和在空文档或全选时粘贴转换，局部粘贴保持原文。自动转换限 1 MiB。XML 属性使用 `@` 前缀，同名元素合为数组，混合文本汇总为 `#text`。
- 以上都没有时载入旧版截图的 10 行短示例 JSON（`name: kite`、`version: 0.3.4`、`native: true`、`features: ["search", "extensions", "detached-window"]`）。
- 初始内容只在进入插件时按 `ctx.query()` 解析一次；进入后宿主不再显示搜索框，后续键入直接修改编辑器，不会再被查询覆盖。源码保留 `pristine` 标记：只有当本插件再次收到不同的 `ctx.query()` 时，未修改过的编辑器才会按上面的规则重新载入；折叠本身不改变文本。

## 主题

亮色主题使用白底、浅灰工具栏和深色文字。行号栏和工具栏共用底色，当前行、光标与过滤框焦点使用琥珀色。`kite-preview --light` 可预览亮色主题。

## 与旧版 GPUI 的差异

| 项目 | 旧版（GPUI，`kite-sdk` 0.1） | 0.2.6（CPUI 0.4.2 / 插件 ABI v1） |
| --- | --- | --- |
| 关键字 | `json` + 8 个别名；另有独立命令 `urlparams2json`（含别名） | 只有 `KEYWORD = "json"`，别名不可用；URL 参数转换并入 `json url …` 子模式 |
| 宿主头部 | 旧版由宿主绘制搜索框与插件面板 | 当前宿主绘制扩展标签头，扩展在面板内提供文档工具栏与查找栏 |
| 编辑器 | GPUI 自绘 `JsonEditorElement` + 输入事件桥 | CPUI `ui.canvas(...).ime()` 自绘，支持深浅色及当前行高亮 |
| 字体 | 强制 `Consolas` 13px / 11.5px | CPUI `Font::mono(13.0)` / `Font::mono(11.5)`（系统等宽字体回退）。字形宽度与旧版相差约 5%–7%；已补偿文字行内的垂直偏移以对齐旧截图。没有按家族强绑 Consolas 的接口 |
| 图标 | GPUI `PathBuilder` 路径 | 按旧坐标用 CPUI `Painter` 路径/填充/字形重绘；深色下图标包围盒与旧图基本一致（`”` 为字体字形） |
| 底部工具条 | 8 个旧图标 + tooltip，无文字按钮 | 同旧版 8 个图标、顺序与 tooltip；上一轮迁移加入的文字按钮、URL 面板、手动「从剪贴板导入」按钮已移除 |
| 过滤框 | 仅追加式输入（无光标/选区） | 单行可编辑（光标、选区、Home/End、剪贴板）；仍复用 `json_core` 完整过滤语法与只读预览 |
| 提示条 | 操作后显示，直到下一次操作才消失 | 成功 3.2s / 错误 4.8s 自动消失；初始不显示；过滤错误改为一次性 toast |
| 初始内容 | 同旧版短示例；查询/剪贴板带入时显示 toast | 相同；剪贴板只在首帧读取（旧版也是打开时读取） |
| 额外能力 | 旧版没有撤销/重做、Tab、PageUp/Down、拖选、Shift+Home/End | 本版补齐；`Ctrl+←/→` 仍按单字符移动（未做按词跳转） |
| 键盘输入方式 | `kite_extension_input_v1` 事件桥 | 全部走 CPUI IME / 编辑键 / 快捷键；不再导出旧 `kite_extension_*` 符号 |

### 仍存在的简化 / 已知限制

- **无横向滚动**：超长行在面板右缘截断、光标在右缘外不绘制（旧版同样没有横向滚动）；折叠/预览时同样只画可见行。
- **拖选不自动滚动**：在可见区内拖选正常；拖到上下边缘以外不会自动滚动视图（旧版没有拖选，仅点击/方向键）。
- 暂不支持三击选行、自动缩进、括号补全或括号匹配高亮。
- **无障碍**：整块面板是一张自绘画布，JSON 文本对屏幕阅读器只表现为一个图形区域；没有逐行语义。工具栏 tooltip 由 CPUI 提供。
- **过滤框长文本**：超出过滤框的内容按旧版方式截断显示（没有过滤框内的横向滚动）；光标超出可见区时停在右缘。
- **复制类功能**依赖 CPUI 的 `ui.copy_text`；剪贴板粘贴由 CPUI 的 IME 文本通道自动送入，没有直接调用 `ui.clipboard_text()`（仅首帧自动带入使用它）。在极小窗口/极端字体缺失情况下，`Font::mono` 回退字体的宽度可能与当前截图略有出入。
- **过滤错误 toast 自动消失后**，错误预览仍保持只读；需要再次修改过滤框或点击编辑区返回，不会无限重复弹 toast。
- 旧版只有深色截图；亮色色板与成功/错误提示条的浅色方案为本版设计，未经旧版像素对照。

## 目录结构

```text
Cargo.toml                      包名、cdylib、kite-sdk 0.3 路径依赖、cpui = "=0.4.2"
Cargo.lock                      固定依赖版本（cpui / cpui-render / cpui-icons 均为 0.4.2）
src/lib.rs                      Plugin 实现、旧版色板/布局、CPUI 画布渲染、输入与工具栏状态、
                                toast 定时、自动带入、离屏交互测试
src/editor.rs                   纯编辑器模型：行/Token 着色区间、折叠、Editor（光标/选区/编辑/撤销）、
                                FilterField（单行过滤输入）及单元测试
src/json_core.rs                手写 JSON 解析 / 格式化 / 压缩 / 转义、去注释、XML / TypeScript 转换、
                                 URL 参数解析、JS 风格过滤子集与单元测试
docs/development.md             构建、预览、发布、编辑器实现和迁移记录
docs/editor-*.png               首页深浅色截图
docs/screenshot.png             深色默认画面（旧版短示例 JSON，无 toast）
tools/package-macos.sh          合并双架构动态库、签名、校验并打包
.github/workflows/release.yml   自包含的测试 / 构建 / 打包 / 发布工作流
README.md
```

## 相关链接

- Kite 官网：<https://kite-official.github.io/>
- [Kite 扩展开发指南](https://github.com/kite-official/kite/blob/main/docs/extensions.md)
- Kite 主仓库：<https://github.com/kite-official/kite>
- 版本下载：<https://github.com/kite-official/kite-ext-json/releases>
