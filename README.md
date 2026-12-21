# kite-ext-json

Kite 的 **JSON 编辑器**扩展（复刻 uTools「JSON 编辑器」）。本版基于 `kite-sdk` 0.2（插件 ABI v1）与 CPUI 0.4.2，但**界面按旧版 GPUI 扩展重新实现**：整块编辑面板由 `ui.canvas` 自绘，恢复行号栏、语法着色、折叠箭头、选区、光标、底部 JS 过滤 + 8 个图标按钮和右下角提示条。

![JSON 编辑器截图](docs/screenshot.png)

> 空查询时的默认画面：旧版短示例 JSON + 无 toast。初始不再常驻「已自动格式化」提示；提示条只在真实操作后出现（见下方 [自动带入](#自动带入内容) 与 [提示条](#提示条)）。

## 界面与交互

插件内容区（780×684 宿主窗口中约 756×582，见[与旧版的差异](#与旧版-gpui-的差异)）是一整块 8px 圆角面板，由 CPUI `Painter` 直接绘制：

| 元素 | 实现（取自旧版 GPUI 常量） |
| --- | --- |
| 面板 | 底色 `#1E1E1E`（亮色 `#FFFFFF`），圆角 8，1px 细边框；底部工具条占 38px |
| 行号栏 | 宽 58px，右侧 30px 盒内右对齐；普通 `#858585`、当前行 `#C6C6C6`；11.5px 等宽；58px 处有 1px 分隔线 `#2B2B2B` |
| 代码区 | 左起 62px；13px 等宽；行高 20px；顶部内边距 6px；右侧按面板宽度裁剪（无横向滚动） |
| 折叠箭头 | 行号与分隔线之间、中心 x=49；展开为 `⌄`，折叠为 `›`；颜色 `#C5C5C5`；仅 `{`/`[` 且闭合在后续行时出现 |
| 光标 | 1.5×15px 琥珀色 `#F59E0B`，常显（不闪烁）；当前行行号同步变亮 |
| 选区 | `#264F78`（80% 不透明度，即旧版 `#264F78CC`）；跨行时包含换行标记的 6px 余量 |
| 基线/字距 | 按 `Painter::measure(font, prefix)` 计算每个字符边界的 x，光标、选区、点击、拖选与逐 token 文字全部使用同一套位置，中文按实际字宽对齐 |

### 语法着色

颜色严格使用旧版 `lib.rs` 的常量（深色主题）：

| Token | 深色（旧版原值） | 亮色（本版补充） |
| --- | --- | --- |
| Key（后跟 `:` 的字符串） | `#9CDCFE` | `#0451A5` |
| String | `#CE9178` | `#A31515` |
| Number（含负数 / 小数 / 指数） | `#B5CEA8` | `#098658` |
| `true` / `false` / `null` | `#569CD6` | `#8250DF` |
| `{ } [ ] , :` | `#D4D4D4` | `#57606A` |
| 其他文本 / 空白 | `#E6EAF2` | `#24292F` |

行号、折叠箭头、选区、光标都只绘制当前可见行；超出面板右缘的 token 在字符边界处截断。

### 编辑与键盘

- **鼠标**：点击定位光标；按住拖动选择文本；`Shift`+点击从原光标处扩展选区；点击行号栏折叠箭头折叠/展开；滚轮在编辑区内滚动（按行，松手/空闲后保持位置，不会弹回光标行）。
- **导航**：`←` / `→` / `↑` / `↓`；`Home` / `End`；`PageUp` / `PageDown`；`Shift`+上述键扩展选区；折叠块会跳过隐藏行，`←` / `→` 在折叠块边界跳到折叠前/后的可见位置。
- **编辑**：直接键入、输入法组合（预编辑文本带下划线，候选窗跟随光标）、粘贴；`Backspace` / `Delete`；`Enter` 只插入换行（旧版没有自动缩进/括号补全，本版照旧）；`Tab` 插入两个空格。
- **剪贴板与历史**：`Ctrl+A` 全选、`Ctrl+C` 复制（有选区复制选区，否则复制全文）、`Ctrl+X` 剪切选区、`Ctrl+V` 粘贴；`Ctrl+Z` 撤销、`Ctrl+Shift+Z` / `Ctrl+Y` 重做（旧版没有撤销/重做，本版补齐）。
- 所有键都走 CPUI 的 `.ime()` 文本通道与 `ui.key_pressed_on(...)`；`Ctrl+C/X` 用 `ui.copy_text` 写入剪贴板，不触发宿主的第二层复制 toast，避免与插件自己的提示条重复。
- 中文、Emoji 等 UTF-8 字符按字符边界移动/删除；输入法预编辑文本由 `ui.input().preedit` 绘制，候选位置通过 `Painter::ime_caret` 设置。

### 折叠

- 单行折叠/展开：点击 `{`/`[` 行的折叠箭头；折叠后只保留起始行，隐藏到对应闭括号（含闭括号行，行为与旧版 `visible_rows` 一致），行号仍显示原行号。
- 底部工具条的「折叠全部」「展开全部」；折叠状态在文本编辑/格式化后按当前括号重新计算，无效折叠自动清理。
- 光标位于被折叠隐藏的行时，会归位到折叠起始行末尾；方向键可跨过折叠块到下一可见行。

### 底部工具条

高度 38px，左侧 `this`（40px，`#9B9B9B`）与灰底过滤框（`#515151`），右侧 8 个 36×38px 矢量图标按钮，中间有一条 24px 高的细竖线。图标按旧版源码的路径坐标重绘（20px 网格、1.22 倍缩放），顺序、含义与旧版一致：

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
- 过滤框占位文案沿用旧版：`JS 过滤; 示例 ".key.subkey"、"[0][1]"、".map(x=>x.val)"`；聚焦后占位符隐藏并显示细光标。

![过滤只读预览（离屏交互测试，仅插件内容区）](docs/filter-preview.png)

![过滤错误 + 只读源文档（离屏交互测试）](docs/filter-error.png)

### 自动带入内容

- `json {"a":1}`：解析并格式化，提示「已自动格式化输入的 JSON」；非法 JSON 保留原文并报错（带行列号）。
- `json url a=1&b=hello+world&user[name]=kite`（也接受 `url:` / `url=` 前缀，大小写不敏感）：按旧版规则转换为 JSON 并提示「已转换 N 个 URL 参数」。独立的 `urlparams2json` 命令不再存在。
- 空查询第一帧尝试读取剪贴板（`ui.clipboard_text()`）：是对象/数组且为合法 JSON 时格式化载入并提示「已从剪贴板载入并格式化 JSON」；标量 JSON 和非法文本不自动载入。
- 以上都没有时载入旧版截图的 10 行短示例 JSON（`name: kite`、`version: 0.3.4`、`native: true`、`features: ["search", "extensions", "detached-window"]`）。
- 编辑器文本未被用户修改过时，继续在宿主搜索框输入查询会按上面的规则重新载入；一旦在编辑器里输入/删除、操作工具栏、点击过滤框/输入过滤表达式，就不再拿查询覆盖用户文本（`pristine` 标记）。折叠本身不改变文本，不会触发覆盖。

## 主题与更多截图

亮色主题使用同一套角色映射：面板白底、工具条 `#EEF1F6`、过滤框 `#E2E7F0`、图标 `#3D4554`、行号 `#7C8494`、选区 `#B6D7FF`、绿色/红色提示条改用浅底深字。旧版只有深色截图，这套亮色色板是本版补充的。

![亮色主题](docs/light.png)

查询自动带入后的真实操作提示（含多 token 着色：number `#B5CEA8`、keyword `#569CD6`、string `#CE9178`）：

![自动格式化 + 提示条](docs/auto-format.png)

离屏交互测试还覆盖了折叠、过滤、拖选等状态（仅插件内容区，732×560）：[折叠全部/单行折叠](docs/folded.png)、[拖选 ` "a `](docs/selection.png)。

## 与旧版 GPUI 的差异

| 项目 | 旧版（GPUI，`kite-sdk` 0.1） | 0.2.2（CPUI 0.4.2 / 插件 ABI v1） |
| --- | --- | --- |
| 关键字 | `json` + 8 个别名；另有独立命令 `urlparams2json`（含别名） | 只有 `KEYWORD = "json"`，别名不可用；URL 参数转换并入 `json url …` 子模式 |
| 宿主头部 | 旧截图包含旧宿主头部；插件面板约 752×614 | 头部、搜索参数行由新宿主绘制（不在插件控制内）；780×684 预览中插件面板约 756×582。新宿主给插件面板加了 12px 内边距，本版用 `-12px` 外边距把画布抵到圆角面板边缘以还原宽度；布局常量不变、随画布尺寸自适应 |
| 编辑器 | GPUI 自绘 `JsonEditorElement` + 输入事件桥 | CPUI `ui.canvas(...).ime()` 自绘；内部常量、配色、目录布局一致 |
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
- **没有双击/三击选词/选行**（旧版也没有）；没有自动缩进、括号补全或括号匹配高亮（旧版也没有）。
- **无障碍**：整块面板是一张自绘画布，JSON 文本对屏幕阅读器只表现为一个图形区域；没有逐行语义。工具栏 tooltip 由 CPUI 提供。
- **过滤框长文本**：超出过滤框的内容按旧版方式截断显示（没有过滤框内的横向滚动）；光标超出可见区时停在右缘。
- **复制类功能**依赖 CPUI 的 `ui.copy_text`；剪贴板粘贴由 CPUI 的 IME 文本通道自动送入，没有直接调用 `ui.clipboard_text()`（仅首帧自动带入使用它）。在极小窗口/极端字体缺失情况下，`Font::mono` 回退字体的宽度可能与当前截图略有出入。
- **过滤错误 toast 自动消失后**，错误预览仍保持只读；需要再次修改过滤框或点击编辑区返回，不会无限重复弹 toast。
- **宿主内边距耦合**：填满 756px 面板依赖新宿主当前的内层 `p(12)` 与圆角裁切；如果宿主以后修改插件容器内边距，画布会跟着缩小，需要同步调整 `Plugin::ui` 里的 `-12.0`。
- 旧版只有深色截图；亮色色板与成功/错误提示条的浅色方案为本版设计，未经旧版像素对照。

## 安装

从本仓库的 [Releases](https://github.com/kite-official/kite-ext-json/releases) 下载最新的 `kite-ext-json-windows-x64.zip`，解压得到 `kite_ext_json.dll`，放到 `%APPDATA%\Kite\extensions\`（或 `kite.exe` 同级目录的 `extensions\` 下）；也可以设置 `KITE_PLUGIN_DIR` 指向 DLL 所在目录（设置后宿主只扫描该目录，适合本地联调、隔离环境）：

```text
kite.exe
extensions/
  kite_ext_json.dll
```

重启 Kite，在 **设置 → 扩展** 中确认已加载，然后在搜索框输入 `json `（关键字 + 空格）进入。DLL 必须基于 `kite-sdk` 0.2 与 CPUI 0.4.2 构建；旧版 GPUI 扩展 DLL 无法在新宿主中加载。

## 本地开发与验证

扩展是独立 Cargo 包，依赖同级检出的 Kite 源码（`../kite/crates/kite-sdk`），版本 `0.2.2`：

```powershell
cd D:\...\kite-ext-json
cargo test --target-dir target          # 43 个测试
cargo build --release --target-dir target
# 产物：target\release\kite_ext_json.dll
```

- **测试**：43 个，全部通过，0 warning。`src/json_core.rs` 10 个纯逻辑测试未改动；原 `src/lib.rs` 10 个纯函数测试保留；新增 `src/editor.rs` 21 个编辑器测试（token 着色区间、折叠、光标/行列映射、点击命中、选区、UTF-8 编辑、撤销/重做、过滤框等）、1 个工具栏布局/命中测试，以及 1 个 CPUI 离屏交互测试（真实点击折叠/过滤/拖选/工具栏，模拟键入、Ctrl+A/C/X/Z、滚轮与 toast 过期）。
- **离屏交互测试**默认不写文件；设置 `KITE_JSON_SHOT_DIR` 后会输出 732×560 的 BMP 状态快照（`h-default`、`h-fold`、`h-filter`、`h-filter-error`、`h-format`、`h-collapsed`、`h-drag`、`h-selection`、`h-copy`、`h-wheel`、`h-light`）：

  ```powershell
  $env:KITE_JSON_SHOT_DIR="D:\tmp\json-shots"
  cargo test --target-dir target offscreen_pointer_and_keyboard_harness -- --nocapture
  ```

- **宿主预览**（隔离数据目录，避免触碰 `%APPDATA%`）：

  ```powershell
  $w = "D:\...\screenshots-work\agent-json2"
  mkdir "$w\plugins","$w\data" -Force
  Copy-Item target\release\kite_ext_json.dll "$w\plugins\" -Force
  $env:KITE_DATA_DIR = "$w\data"; $env:KITE_PLUGIN_DIR = "$w\plugins"
  & 'D:\.cache\cargo\debug\kite-preview.exe' "$w\shot.bmp" --ext-keyword json --frames 4
  # 亮色加 --light；多 token 查询加 --query 'json {"a":1,"b":[true,null,2]}'（注意 shell 引号保留）
  ```

  `docs/screenshot.png`、`docs/light.png`、`docs/auto-format.png` 即来自 780×684 宿主预览；其余交互状态图来自上述离屏交互测试。

## 目录结构

```text
Cargo.toml                      包名、cdylib、kite-sdk 0.2 路径依赖、cpui = "=0.4.2"
Cargo.lock                      固定依赖版本（cpui / cpui-render / cpui-icons 均为 0.4.2）
src/lib.rs                      Plugin 实现、旧版色板/布局、CPUI 画布渲染、输入与工具栏状态、
                                toast 定时、自动带入、离屏交互测试
src/editor.rs                   纯编辑器模型：行/Token 着色区间、折叠、Editor（光标/选区/编辑/撤销）、
                                FilterField（单行过滤输入）及 21 个单元测试
src/json_core.rs                手写 JSON 解析 / 格式化 / 压缩 / 转义、去注释、XML / TypeScript 转换、
                                URL 参数解析、JS 风格过滤子集与 10 个单元测试（未改动）
docs/screenshot.png             深色默认画面（780×684，旧版短示例 JSON，无 toast）
docs/light.png                  亮色默认画面（780×684）
docs/auto-format.png            查询自动带入 + 绿色 toast + 多 token 着色（780×684）
docs/filter-preview.png         过滤只读预览（离屏交互测试，732×560）
docs/filter-error.png           过滤错误 toast 与只读源文档（离屏交互测试）
docs/folded.png                 单行折叠结果（离屏交互测试）
docs/selection.png              鼠标拖选（离屏交互测试）
.github/workflows/release.yml   独立构建并发布 DLL
README.md
LICENSE
```

## 许可

MIT
