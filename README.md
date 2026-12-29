<p align="center">
  <a href="https://github.com/kite-official/kite"><img src="docs/kite.png" width="64" height="64" alt="Kite" /></a>
</p>

<h1 align="center">Kite JSON 编辑器</h1>

<p align="center">在 Kite 搜索框输入 <code>json</code>，打开剪贴板里的 JSON。<br />格式化接口响应、筛选数组、解析 URL 参数，或将数据转换为 XML 和 TypeScript 类型。</p>

<p align="center">
  <a href="https://github.com/kite-official/kite">Kite 主仓库</a> ·
  <a href="https://github.com/kite-official/kite-ext-json/releases">下载扩展</a> ·
  <a href="#快速开始">快速开始</a> ·
  <a href="#过滤与预览">过滤示例</a> ·
  <a href="#常用快捷键">快捷键</a> ·
  <a href="docs/development.md">开发指南</a>
</p>

<p align="center">
  <a href="https://github.com/kite-official/kite-ext-json/actions/workflows/release.yml"><img alt="构建状态" src="https://img.shields.io/github/actions/workflow/status/kite-official/kite-ext-json/release.yml?branch=main&amp;label=%E6%9E%84%E5%BB%BA&amp;logo=githubactions&amp;logoColor=white" /></a>
  <a href="https://github.com/kite-official/kite-ext-json/releases/latest"><img alt="最新版本" src="https://img.shields.io/github/v/release/kite-official/kite-ext-json?label=%E7%89%88%E6%9C%AC&amp;color=5267da" /></a>
  <a href="Cargo.toml"><img alt="Rust 2024" src="https://img.shields.io/badge/Rust-2024-b45309?logo=rust&amp;logoColor=white" /></a>
  <a href="#兼容性与安装"><img alt="Windows x64" src="https://img.shields.io/badge/Windows-x64-0078d4" /></a>
  <a href="#兼容性与安装"><img alt="macOS 通用版" src="https://img.shields.io/badge/macOS-Apple%20Silicon%20%2F%20Intel-444954?logo=apple&amp;logoColor=white" /></a>
</p>

<p align="center">
  <img src="docs/editor-light.png" width="49%" alt="浅色主题：将 URL 查询参数转换为嵌套对象和数组" />
  <img src="docs/editor-dark.png" width="49%" alt="深色主题：格式化商品列表，按数据类型着色并显示折叠箭头" />
</p>

## 兼容性与安装

先安装 [Kite](https://github.com/kite-official/kite/releases)，打开「设置 → 扩展商店」，搜索 `kite-ext-json` 并点击「安装」。如提示「重启生效」，重启 Kite 后在「设置 → 扩展管理」中确认已启用「JSON 编辑器」。

也可以从[扩展发布页](https://github.com/kite-official/kite-ext-json/releases)下载对应平台的 ZIP，直接拖入 Kite 窗口，无需解压。

| 系统 | 安装包 |
| --- | --- |
| Windows x64 | `kite-ext-json-windows-x64.zip` |
| macOS（Apple Silicon / Intel） | `kite-ext-json-macos-universal.zip` |

当前版本使用 Kite 插件 ABI v1。旧版 `v0.1.x` 使用 GPUI 协议，与当前宿主不兼容。某个版本缺少对应平台的安装包时，可参考[本地构建说明](docs/development.md#本地开发与验证)。

## 快速开始

**已经复制了接口响应？** 唤起 Kite，输入 `json` 并按 <kbd>Enter</kbd>。编辑器会格式化 JSON 对象或数组，也能将 XML、块式 YAML 和 URL 查询参数自动转成 JSON。打开后可全选粘贴进行相同转换，局部粘贴保留原文。没有可识别的内容时显示[内置示例](docs/screenshot.png)。

**想直接带入数据？** 把下面一整行粘贴到 **Kite 搜索框**，按 <kbd>Enter</kbd>：

```text
json {"name":"Kite","items":[{"name":"键盘","price":128,"active":true},{"name":"鼠标","price":72,"active":false}]}
```

编辑器会展开这份商品列表。试试双击 `"键盘"`，直接输入 `机械键盘`，两侧引号会保留。按 `Ctrl + Z`（macOS：`⌘ + Z`）恢复原值，再试下面的过滤示例。

## 在当前内容中查找

按 `Ctrl + F`（macOS 也支持 `⌘ + F`），输入字段名或值，例如 `deptName`。如果已选中一段单行文本，查找框会自动填入选中内容。支持中文，英文字母忽略大小写。

<img src="docs/find.png" width="732" alt="查找 deptName，当前为 24 个匹配中的第一个" />

按 `Enter` 或 `Shift + Enter` 循环跳转，定位到折叠区域时会自动展开对应层级。底部过滤生效时，查找范围是当前预览。点击查找栏的 `×` 可以关闭查找。新版 Kite 支持先按 `Esc` 关闭查找，再按一次退出扩展；旧版宿主会直接退出扩展。

## 过滤与预览

在编辑器底部 `this` 右侧的**过滤框**中输入表达式，结果会随输入更新。以下示例都使用上面的商品列表。

| 想查看什么 | 过滤表达式 | 结果 |
| --- | --- | --- |
| 第二件商品的价格 | `.items[1].price` | `72` |
| 商品数量 | `.items.length` | `2` |
| 所有商品名 | `.items.map(x => x.name)` | `["键盘","鼠标"]` |
| 在售商品数量 | `.items.filter(x => x.active == true).length` | `1` |
| 价格超过 100 的商品名 | `.items.filter(x => x.price > 100).map(x => x.name)` | `["键盘"]` |

过滤结果是**只读预览**。顶部「复制」可复制当前筛选结果；点击「返回编辑」、清空过滤框或点击预览区可继续编辑原文。底部工具栏的压缩和转换操作始终读取完整原文。

过滤框支持路径、数组下标、`map`、`filter` 和简单比较。数组下标从 `0` 开始，访问不存在的字段会得到 `null`。表达式只支持部分 JavaScript 语法，例如 `x => x.price + 1` 这样的运算暂不支持。

## URL 参数转 JSON

在 **Kite 搜索框**输入 `json url`，后面粘贴网址中 `?` 后的查询参数：

```text
json url user[name]=Kite&user[role]=editor&tag=JSON&tag=XML&q=hello+world&page=2
```

```json
{
  "user": { "name": "Kite", "role": "editor" },
  "tag": ["JSON", "XML"],
  "q": "hello world",
  "page": "2"
}
```

方括号可以表示嵌套字段，重复参数会合并成数组。插件会解码百分号编码并将 `+` 转为空格。参数值保留为字符串，所以 `page=2` 会得到 `"2"`。

## 编辑与转换

双击字段名或字符串值可选中引号内的完整内容，包括空格、标点和转义字符。双击空字符串 `""` 时，光标会落在两个引号之间。双击 `null`、`true`、`false` 或数字会选中整个值，例如双击 `-12.5e+3` 中的任意字符都会选中这个数。点击行号旁的箭头可以单独折叠或展开对象和数组。

底部工具栏从左到右共有 8 个按钮。将鼠标停在图标上可查看名称。

| 按钮 | 作用 |
| --- | --- |
| 格式化 JSON | 按两个空格缩进，保留字段顺序 |
| 折叠全部 / 展开全部 | 收起嵌套内容查看结构，或恢复完整视图 |
| 去除注释并格式化 | 删除字符串以外的 `//` 和 `/* … */` 注释，保留字符串中的网址 |
| 压缩 JSON 并复制 | 将整份文档压缩为一行，适合粘贴到请求体 |
| 压缩转义 JSON 并复制 | 将 `{"a":1}` 转为 `{\"a\":1}`，方便嵌入字符串 |
| 转换为 XML 并复制 | 用 `@id` 表示属性、`#text` 表示文本，数组生成多个同名元素 |
| 转换为 TypeScript 并复制 | 根据数据结构生成 `interface` 或 `type` 定义 |

后四个按钮只更新剪贴板，编辑区保留原文。格式化和去除注释会修改文档，均可撤销。

## 常用快捷键

| 操作 | Windows | macOS |
| --- | --- | --- |
| 唤起 Kite（默认） | `Alt + 空格` | `Option + 空格` |
| 在当前内容中查找 | `Ctrl + F` | `⌘ + F` 或 `Ctrl + F` |
| 下一个 / 上一个匹配 | `Enter` / `Shift + Enter` | `Enter` / `Shift + Enter` |
| 关闭查找 | `Esc` | `Esc` |
| 全选 / 复制 / 粘贴 | `Ctrl + A / C / V` | `⌘ + A / C / V` |
| 剪切选区，无选区时剪切当前行 | `Ctrl + X` | `⌘ + X` 或 `Ctrl + X` |
| 撤销 / 重做 | `Ctrl + Z` / `Ctrl + Shift + Z` | `⌘ + Z` / `⌘ + Shift + Z` |
| 扩大选区 | `Shift + 方向键` | `Shift + 方向键` |
| 插入两个空格 | `Tab` | `Tab` |
| 分离为独立窗口 | `Ctrl + D` | `⌘ + D` |
| 退出扩展 | `Esc` | `Esc` |

在编辑区按复制快捷键，有选区时复制选中的文本，没有选区时复制全文。剪切整行时保留缩进和行末换行符；剪切折叠行只移除当前行，隐藏的内容会保留。按一次撤销即可恢复。退出扩展前，请先复制需要保留的内容。

## 常见问题

**为什么打开后显示示例数据？**

只输入 `json` 时，插件在打开时读取一次剪贴板。单个数字、字符串或含注释的文本不会自动载入。可以全选示例并粘贴原文，再点击「去除注释并格式化」。

**JSON 解析失败后如何修改？**

通过搜索框传入的无效 JSON 会保留原文。按错误提示中的行号和列号检查引号、逗号或括号，修正后点击 `{}` 重新格式化。

**为什么长行显示不全？**

编辑区暂不支持横向滚动。遇到压缩成一行的 JSON，可以先格式化，再折叠无关内容或用过滤框定位字段。

## 开发与反馈

[开发指南](docs/development.md)包含环境准备、双平台构建、离屏预览、编辑器实现和[发布流程](docs/development.md#ci-与发布)。修改过滤或转换规则可从 [json_core.rs](src/json_core.rs) 开始；光标和选区逻辑位于 [editor.rs](src/editor.rs)，界面与交互测试位于 [lib.rs](src/lib.rs)。

欢迎[提交 Issue](https://github.com/kite-official/kite-ext-json/issues)。请附上系统、Kite 和扩展版本，以及能复现问题的最小示例。提交前请移除令牌、个人信息和其他敏感数据。
