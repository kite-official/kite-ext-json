# kite-ext-color

Kite 的**色彩编码转换与查看器**示例扩展，同时是**创建新 Kite 扩展的模板仓库**。
点击页面右上方的 **Use this template** 即可基于它创建自己的扩展仓库，无需复制 Kite 主仓库。

## 扩展功能

在 Kite 中输入 `color`（或 `颜色`、`取色`、`ys` 等别名），扩展项会排在最前，按回车进入色彩工作台
（按 `Ctrl + D` 可把工作台分离为独立窗口，独立置顶 / 最小化 / 关闭）：

- 大块实时预览当前颜色，自动选择可读性更好的深色/浅色文字，并显示与白字/黑字的 WCAG 对比度；
- `HEX` / `RGB` / `HSL` / `HSV` / `CMYK` 五种编码同步换算，**点击任意一行即可复制**对应色值；
- `R / G / B` 通道 `−8 / +8` 微调，随时观察编码变化；
- **随机配色** 按钮生成协调的随机色；
- 16 色预设色板，点击色块快速切换（当前色带高亮描边）。

## 安装

从本仓库的 [Releases](https://github.com/kite-official/kite-ext-color/releases) 下载最新的
`kite-ext-color-windows-x64.zip`，解压得到 `kite_ext_color.dll`：

```text
kite.exe
extensions/
  kite_ext_color.dll     ← 放到这里（或直接放在 kite.exe 同级目录）
```

重启/打开 Kite，输入 `color` 即可看到"色彩转换"扩展，按回车打开。扩展 DLL 需要与 Kite 启动器来自同一构建渠道
（这里两者都由 GitHub Actions 使用同一固定工具链与工作区构建，ABI 兼容）。

## 用它创建新扩展

1. 点击 **Use this template** 创建新仓库（例如 `kite-ext-my-tool`）；
2. 修改 `Cargo.toml` 的 `[package] name`（决定输出 DLL 文件名，例如 `kite-ext-my-tool` → `kite_ext_my_tool.dll`）；
3. 修改 `src/lib.rs`：
   - 实现 `Extension` trait：`fn new(cx, host) -> Self` 初始化状态，`fn render(&mut self, window, cx)` 返回任意 GPUI 元素；
   - 修改 `export_extension!`：`id`、`name`、`icon`、`accent` 以及命令的 `keyword`（进入扩展的关键字）、
     `keywords`（逗号分隔的别名/搜索词）、`title`、`subtitle`；
   - `icon` 推荐使用启动器内嵌的 SVG 图标路径（例如本模板的 `icons/palette.svg`，其它可选 `icons/timer.svg`、
     `icons/monitor.svg`、`icons/settings.svg`、`icons/wrench.svg` 等，完整列表见 Kite 仓库 `assets/icons/`），
     启动器会以 `accent` 作为图标颜色绘制；填单个字符仍然可用，但会退化为文字字形；
   - 可用 `host.notify(cx)` 请求宿主重绘，`host.copy_to_clipboard(cx, text)` 写剪贴板，`host.close(cx)` 关闭扩展
     （返回搜索；在 `Ctrl + D` 分离出的独立窗口中则关闭该窗口），`host.keyword()` / `host.args()` 获取触发关键字与附加参数；
4. 推送代码与标签（例如 `v0.1.0`）。仓库自带的 `.github/workflows/release.yml` 会调用
   [kite-build-actions](https://github.com/kite-official/kite-build-actions) 的 `build-extension.yml`：
   - 检出 `kite_ref` 指定的 Kite 工作区（模板默认 `v0.2.0`，升级 Kite 时同步修改）；
   - 把本仓库拷入 `kite/extensions/ext-under-test`；
   - 固定 Rust `1.100.0-x86_64-pc-windows-msvc` 工具链，执行 `cargo test` / `cargo build --release`；
   - 打包 `<包名>-windows-x64.zip`（DLL 位于压缩包根目录），上传 Actions 工件；
   - 推送 `v*` 标签时自动创建 GitHub Release 并附带该 zip。

### 为什么扩展要在 Kite 工作区里构建

Kite 扩展是与启动器共享 GPUI 对象模型的原生 `cdylib`，没有额外的 C ABI 隔离层：扩展返回的
GPUI 元素树直接并入启动器窗口。Rust 没有跨编译器/跨构建稳定的类型 ABI，所以扩展必须与
启动器使用同一 `kite-sdk`、同一 `gpui`（0.3.0）、同一 rustc、同一 Cargo profile 与同一工作区
构建。`kite-build-actions` 通过"把扩展放进 Kite 工作区再编译"自动保证这一点，你不需要在
`Cargo.toml` 里声明 `gpui` 或 `kite-sdk` 的版本。

## 本地开发（可选）

本地联调时同样把本仓库放进 Kite 源码的 `extensions/` 目录下构建，确保产物与启动器 ABI 一致：

```powershell
git clone --branch v0.2.0 https://github.com/kite-official/kite.git ..\kite
# 将本仓库复制到 ..\kite\extensions\kite-ext-color（或直接在该目录开发）
cd ..\kite
cargo build -p kite-launcher -p kite-ext-color
cargo test -p kite-ext-color
# 运行 ..\kite\target\debug\kite.exe（或 release）；扩展 DLL 位于同一 target 目录
```

也可以直接推送到 GitHub 让 Actions 构建（推荐）。本地构建请使用与启动器相同的一套工具链；
本仓库不包含 `rust-toolchain.toml`，工具链由你本机或 CI 指定。

## 目录结构

```text
Cargo.toml                  包名、cdylib 目标、kite-sdk 路径依赖（../../crates/kite-sdk）
src/lib.rs                  颜色换算逻辑 + GPUI 界面 + export_extension! + 单元测试
.github/workflows/release.yml   调用 kite-build-actions 构建并发布 DLL
README.md
```

## 许可

MIT
