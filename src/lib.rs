//! Kite 扩展：JSON 编辑器（复刻 uTools JSON 编辑器）。
//!
//! 基于 `kite-sdk` 0.2（插件 ABI v1）与 CPUI 0.4.2 立即模式 UI 重写：
//! * 多行等宽 `ui.textarea` 编辑 JSON（光标、选区、IME、复制 / 粘贴、撤销与滚动由 CPUI 提供），
//!   解析错误所在行以背景色标出，并在标题与状态栏显示行列号；
//! * 工具栏：格式化、去除注释、压缩 JSON 并复制、压缩转义 JSON 并复制、JSON 转 XML 并复制、
//!   JSON 转 TypeScript 并复制、从剪贴板导入、URL 参数转 JSON；
//! * JS 风格过滤子集：`.key.subkey`、`.[0][1]`、`.items.map(x => x.name)`、
//!   `.items.filter(x => x.active == true).length` 等，结果显示为只读预览；
//! * 自动带入：`json {"a":1}`、`json url a=1&b=2`，或剪贴板中的合法 JSON；
//!   没有可用输入时载入示例 JSON，用户手动编辑后不再用查询覆盖编辑器内容。
//!
//! CPUI 的 `textarea` 只提供按字节区间的背景色高亮（`highlight`），没有按 token 着色的接口，
//! 所以旧版的语法高亮、行号与代码折叠在这一版被简化为「纯等宽文本 + 错误行高亮」，
//! 详见 README。

mod json_core;

use cpui::{IconName, Ui};
use json_core::{
    escape_as_json_string, eval_filter, format_minified, format_pretty, json_to_typescript,
    json_to_xml, parse_json, strip_json_comments, url_params_to_json,
};
use kite_sdk::{export_plugin, HostApi, Plugin, PluginCtx};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

const SAMPLE_JSON: &str = r#"{
  "name": "Kite",
  "version": "0.2.0",
  "description": "原生 CPUI 启动器",
  "extensions": [
    {
      "id": "kite.json",
      "name": "JSON 编辑器",
      "enabled": true
    },
    {
      "id": "kite.codehelper",
      "name": "编码小助手",
      "enabled": true
    }
  ],
  "meta": {
    "stars": 128,
    "tags": ["launcher", "cpui", "windows"],
    "maintainer": null
  }
}"#;

const FILTER_PLACEHOLDER: &str = "过滤：.items.filter(x => x.active == true).map(x => x.name)";
const URL_PLACEHOLDER: &str = "a=1&b=hello+world&user[name]=kite&list[]=x";
const EDITOR_PLACEHOLDER: &str = "在此粘贴或输入 JSON，例如 {\"a\": 1}";
const URL_HINT: &str = "输入 a=1&b=2 形式的 URL 参数后自动转换";
const HINT: &str = "直接编辑 JSON；工具栏可格式化、去注释、压缩 / 转义复制与转换格式。过滤框支持 .key、[0]、.map(x => x.name)、.filter(x => x.active == true) 与 .length。";

/// 操作结果：(消息, 是否错误)。
type Notice = (String, bool);

// ---------------------------------------------------------------------------
// Pure helpers (UI-independent, unit tested)
// ---------------------------------------------------------------------------

/// 剪贴板 / 查询文本看起来像一段对象或数组 JSON。
fn looks_like_json(text: &str) -> bool {
    let trimmed = text.trim();
    (trimmed.starts_with('{') || trimmed.starts_with('[')) && parse_json(trimmed).is_ok()
}

/// 看起来像 `a=1&b=2` 形式的 URL 参数（单行且含 `=`）。
fn looks_like_query(text: &str) -> bool {
    let trimmed = text.trim();
    trimmed.contains('=') && !trimmed.contains('\n')
}

/// `json url a=1&b=2` 的 `url` 子模式：返回参数部分（可能为空串）。
///
/// 接受 `url a=1`、`url: a=1`、`url=a=1`，大小写不敏感；`urlfoo` 不算。
fn url_submode(query: &str) -> Option<&str> {
    let trimmed = query.trim_start();
    let head = trimmed.get(..3)?;
    if !head.eq_ignore_ascii_case("url") {
        return None;
    }
    let rest = &trimmed[3..];
    match rest.chars().next() {
        None => Some(""),
        Some(ch) if ch.is_whitespace() => Some(rest[ch.len_utf8()..].trim_start()),
        Some(':' | '=') => Some(rest[1..].trim_start()),
        Some(_) => None,
    }
}

fn parse_error_notice(error: &json_core::JsonError) -> Notice {
    (format!("JSON 解析失败：{}", error.display()), true)
}

/// 按查询文本载入内容：`url ...` 子模式或 JSON。
fn load_from_query(query: &str) -> (String, Option<Notice>) {
    let query = query.trim();
    if let Some(source) = url_submode(query) {
        let source = source.trim();
        if source.is_empty() {
            return (String::new(), Some((URL_HINT.to_string(), false)));
        }
        return match url_params_to_json(source) {
            Ok((value, count)) => (
                format_pretty(&value, 2),
                Some((format!("已转换 {count} 个 URL 参数"), false)),
            ),
            Err(error) => (source.to_string(), Some((format!("URL 参数解析失败：{error}"), true))),
        };
    }
    match parse_json(query) {
        Ok(value) => (
            format_pretty(&value, 2),
            Some(("已自动格式化输入的 JSON".to_string(), false)),
        ),
        Err(error) => (query.to_string(), Some(parse_error_notice(&error))),
    }
}

/// 第一帧的初始内容：查询文本（JSON / `url` 子模式）优先，其次剪贴板里的合法 JSON，
/// 否则载入示例。
fn initial_content(query: &str, clipboard: Option<&str>) -> (String, Option<Notice>) {
    if !query.trim().is_empty() {
        return load_from_query(query);
    }
    if let Some(clip) = clipboard {
        let text = clip.trim();
        if looks_like_json(text) {
            return (
                format_pretty(&parse_json(text).expect("looks_like_json already parsed"), 2),
                Some(("已从剪贴板载入并格式化 JSON".to_string(), false)),
            );
        }
    }
    (SAMPLE_JSON.to_string(), None)
}

/// 「从剪贴板导入」按钮：接受 JSON，也接受 URL 参数；否则给出错误说明。
fn import_text(text: &str) -> Result<(String, Notice), Notice> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(("剪贴板为空或不可用".to_string(), true));
    }
    match parse_json(trimmed) {
        Ok(value) => Ok((
            format_pretty(&value, 2),
            ("已从剪贴板导入 JSON".to_string(), false),
        )),
        Err(error) => {
            if looks_like_query(trimmed) {
                match url_params_to_json(trimmed) {
                    Ok((value, count)) => Ok((
                        format_pretty(&value, 2),
                        (format!("已从剪贴板导入并转换 {count} 个 URL 参数"), false),
                    )),
                    Err(url_error) => Err((
                        format!(
                            "剪贴板内容不是合法 JSON（{}），也不是可解析的 URL 参数（{url_error}）",
                            error.display()
                        ),
                        true,
                    )),
                }
            } else {
                Err((format!("剪贴板内容不是合法 JSON：{}", error.display()), true))
            }
        }
    }
}

/// 压缩后转义成 JSON 字符串内容（去掉最外层引号）。
fn minify_escaped(value: &json_core::Json) -> String {
    let quoted = escape_as_json_string(&format_minified(value));
    quoted
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or(&quoted)
        .to_string()
}

/// `line`（1 起）在 `text` 中的字节范围；不存在时返回 `None`。
fn line_byte_range(text: &str, line: usize) -> Option<(usize, usize)> {
    if line == 0 {
        return None;
    }
    let mut line_start = 0usize;
    let mut current = 1usize;
    for (index, ch) in text.char_indices() {
        if ch == '\n' {
            if current == line {
                return Some((line_start, index));
            }
            current += 1;
            line_start = index + 1;
        }
    }
    (current == line).then_some((line_start, text.len()))
}

/// 字节偏移（会夹到字符边界）对应的 (行, 列)，均从 1 起。
fn line_col_at(text: &str, offset: usize) -> (usize, usize) {
    let mut offset = offset.min(text.len());
    while offset > 0 && !text.is_char_boundary(offset) {
        offset -= 1;
    }
    let mut line = 1usize;
    let mut col = 1usize;
    for ch in text[..offset].chars() {
        if ch == '\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    (line, col)
}

/// 计算过滤预览：成功时为格式化后的结果，失败时为面向用户的错误文本。
fn filter_result(text: &str, filter: &str) -> Result<String, String> {
    let value = parse_json(text).map_err(|error| format!("JSON 解析失败：{}", error.display()))?;
    let picked = eval_filter(&value, filter.trim()).map_err(|error| format!("过滤失败：{error}"))?;
    Ok(format_pretty(&picked, 2))
}

// ---------------------------------------------------------------------------
// Plugin state
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum ToolAction {
    Format,
    StripComments,
    MinifyCopy,
    MinifyQuoteCopy,
    XmlCopy,
    TsCopy,
    ImportClipboard,
    ToggleUrl,
}

struct JsonPlugin {
    /// 编辑器文本。
    text: String,
    /// 过滤表达式（单行输入框）。
    filter: String,
    /// 最近一次操作的结果。
    notice: Option<Notice>,
    /// 第一帧是否已经初始化。
    initialized: bool,
    /// 上一帧看到的 `ctx.query()`。
    last_query: String,
    /// 编辑器内容仍是程序载入的、用户还没有手动改过；此时查询文本变化会重新载入。
    /// 用户一旦在编辑器里输入（`changed()`）或执行工具栏转换，就置为 false，不再覆盖。
    pristine: bool,
    /// URL 参数输入面板是否展开。
    url_panel: bool,
    url_input: String,
    /// 下一帧把焦点交给 URL 输入框。
    focus_url: bool,
    /// 本帧渲染完编辑器后把焦点还给编辑器。
    focus_editor: bool,
    /// 本帧渲染完编辑器后把光标放到这个字节位置。
    pending_caret: Option<usize>,
    /// 过滤预览缓存：文本 / 过滤表达式的修订号 + 结果。
    preview: String,
    preview_error: Option<String>,
    preview_key: (u64, u64),
    text_rev: u64,
    filter_rev: u64,
}

impl JsonPlugin {
    fn fresh() -> Self {
        Self {
            text: String::new(),
            filter: String::new(),
            notice: None,
            initialized: false,
            last_query: String::new(),
            pristine: true,
            url_panel: false,
            url_input: String::new(),
            focus_url: false,
            focus_editor: false,
            pending_caret: None,
            preview: String::new(),
            preview_error: None,
            preview_key: (0, 0),
            text_rev: 0,
            filter_rev: 0,
        }
    }

    fn bump_text(&mut self, text: String) {
        self.text = text;
        self.text_rev = self.text_rev.wrapping_add(1);
    }

    /// 第一帧载入初始内容；之后仅在编辑器从未被用户修改过时，跟随查询文本重新载入
    /// （例如按回车进入后继续在搜索框里输入 JSON）。用户编辑过就绝不覆盖。
    fn sync_query(&mut self, query: &str, ui: &mut Ui<'_>) {
        if !self.initialized {
            self.initialized = true;
            self.last_query = query.to_string();
            let clipboard = if query.trim().is_empty() {
                ui.clipboard_text()
            } else {
                None
            };
            let (text, notice) = initial_content(query, clipboard.as_deref());
            self.bump_text(text);
            self.notice = notice;
            self.pending_caret = Some(0);
            return;
        }
        if query == self.last_query {
            return;
        }
        self.last_query = query.to_string();
        if self.pristine && !query.trim().is_empty() {
            let (text, notice) = load_from_query(query);
            self.bump_text(text);
            self.notice = notice;
            self.pending_caret = Some(0);
        }
    }

    /// 若文本 / 过滤表达式有变化，重新计算过滤预览。
    fn refresh_preview(&mut self) {
        let key = (self.text_rev, self.filter_rev);
        if self.preview_key == key {
            return;
        }
        self.preview_key = key;
        match filter_result(&self.text, &self.filter) {
            Ok(text) => {
                self.preview = text;
                self.preview_error = None;
            }
            Err(error) => {
                self.preview.clear();
                self.preview_error = Some(error);
            }
        }
    }

    fn format(&mut self) {
        match parse_json(&self.text) {
            Ok(value) => {
                self.bump_text(format_pretty(&value, 2));
                self.pristine = false;
                self.pending_caret = Some(0);
                self.notice = Some(("已格式化 JSON（2 空格缩进）".to_string(), false));
            }
            Err(error) => self.notice = Some(parse_error_notice(&error)),
        }
    }

    fn strip_comments(&mut self) {
        let stripped = strip_json_comments(&self.text);
        self.pristine = false;
        match parse_json(&stripped) {
            Ok(value) => {
                self.bump_text(format_pretty(&value, 2));
                self.pending_caret = Some(0);
                self.notice = Some(("已去除注释并格式化".to_string(), false));
            }
            Err(error) => {
                self.bump_text(stripped);
                self.notice = Some(parse_error_notice(&error));
            }
        }
    }

    fn copy_with(
        &mut self,
        ctx: &PluginCtx<'_>,
        ok_message: &str,
        render: impl FnOnce(&json_core::Json) -> String,
    ) {
        match parse_json(&self.text) {
            Ok(value) => {
                let content = render(&value);
                self.notice = Some((
                    format!("{ok_message}（{} 字符）", content.chars().count()),
                    false,
                ));
                ctx.copy_text(&content);
            }
            Err(error) => self.notice = Some(parse_error_notice(&error)),
        }
    }

    fn import_clipboard(&mut self, ui: &Ui<'_>) {
        match ui.clipboard_text() {
            Some(clip) => match import_text(&clip) {
                Ok((text, notice)) => {
                    self.bump_text(text);
                    self.pristine = false;
                    self.pending_caret = Some(0);
                    self.notice = Some(notice);
                }
                Err(notice) => self.notice = Some(notice),
            },
            None => self.notice = Some(("无法读取剪贴板（为空或不可用）".to_string(), true)),
        }
    }

    /// 把 URL 面板里的参数转成 JSON；成功返回 `true`。
    fn apply_url_input(&mut self) -> bool {
        let source = self.url_input.trim();
        if source.is_empty() {
            self.notice = Some((URL_HINT.to_string(), true));
            return false;
        }
        match url_params_to_json(source) {
            Ok((value, count)) => {
                self.bump_text(format_pretty(&value, 2));
                self.pristine = false;
                self.pending_caret = Some(0);
                self.url_panel = false;
                self.notice = Some((format!("已转换 {count} 个 URL 参数为 JSON"), false));
                true
            }
            Err(error) => {
                self.notice = Some((format!("URL 参数解析失败：{error}"), true));
                false
            }
        }
    }

    fn run_action(&mut self, action: ToolAction, ui: &mut Ui<'_>, ctx: &PluginCtx<'_>) {
        self.focus_editor = true;
        match action {
            ToolAction::Format => self.format(),
            ToolAction::StripComments => self.strip_comments(),
            ToolAction::MinifyCopy => self.copy_with(ctx, "已复制压缩 JSON", format_minified),
            ToolAction::MinifyQuoteCopy => {
                self.copy_with(ctx, "已复制压缩转义 JSON", minify_escaped)
            }
            ToolAction::XmlCopy => self.copy_with(ctx, "已复制转换的 XML", json_to_xml),
            ToolAction::TsCopy => {
                self.copy_with(ctx, "已复制转换的 TypeScript", json_to_typescript)
            }
            ToolAction::ImportClipboard => self.import_clipboard(ui),
            ToolAction::ToggleUrl => {
                self.url_panel = !self.url_panel;
                if self.url_panel {
                    self.focus_url = true;
                    // Keep the keyboard in the URL field that is about to appear.
                    self.focus_editor = false;
                    self.notice = None;
                }
            }
        }
    }

    fn body(&mut self, ui: &mut Ui<'_>, ctx: &mut PluginCtx<'_>) {
        let theme = ui.theme();
        let filter_active = !self.filter.trim().is_empty();
        if filter_active {
            self.refresh_preview();
        }
        let preview_ok = filter_active && self.preview_error.is_none();
        let doc_error = if self.text.trim().is_empty() {
            None
        } else {
            parse_json(&self.text).err()
        };
        let error_range = doc_error
            .as_ref()
            .and_then(|error| line_byte_range(&self.text, error.line))
            .filter(|(start, end)| end > start);

        // ---- Header: title + validity badge --------------------------------
        ui.row().w_fill().items_center().children(|ui| {
            ui.heading("JSON 编辑器");
            ui.spacer();
            match &doc_error {
                Some(error) => {
                    ui.icon(IconName::Warning)
                        .size(15.0)
                        .text_color(theme.danger);
                    ui.text(format_args!(
                        "解析错误 · 第 {} 行，第 {} 列",
                        error.line, error.col
                    ))
                    .text_sm()
                    .text_color(theme.danger);
                }
                None => {
                    ui.icon(IconName::Success)
                        .size(15.0)
                        .text_color(theme.success);
                    ui.text(if self.text.trim().is_empty() {
                        "等待输入"
                    } else {
                        "JSON 有效"
                    })
                    .text_sm()
                    .text_color(theme.success);
                }
            }
        });
        ui.text(HINT).text_sm().muted();

        // ---- Toolbar -------------------------------------------------------
        let mut chosen: Option<ToolAction> = None;
        ui.column().w_fill().gap(6).children(|ui| {
            ui.row().w_fill().flex_wrap().gap_x(6).gap_y(6).children(|ui| {
                if ui
                    .button("格式化")
                    .primary()
                    .small()
                    .icon(IconName::Format)
                    .tooltip("格式化 JSON（2 空格缩进）")
                    .clicked()
                {
                    chosen = Some(ToolAction::Format);
                }
                if ui
                    .button("去注释")
                    .small()
                    .icon(IconName::Eraser)
                    .tooltip("移除字符串之外的 // 与 /* */ 注释并格式化")
                    .clicked()
                {
                    chosen = Some(ToolAction::StripComments);
                }
                if ui
                    .button("压缩并复制")
                    .small()
                    .icon(IconName::Copy)
                    .tooltip("压缩为单行 JSON 并复制到剪贴板")
                    .clicked()
                {
                    chosen = Some(ToolAction::MinifyCopy);
                }
                if ui
                    .button("转义复制")
                    .small()
                    .icon(IconName::Code)
                    .tooltip("压缩后转义为 JSON 字符串内容并复制")
                    .clicked()
                {
                    chosen = Some(ToolAction::MinifyQuoteCopy);
                }
                if ui
                    .button("转 XML")
                    .small()
                    .icon(IconName::AngleBrackets)
                    .tooltip("转换 JSON 为 XML 并复制")
                    .clicked()
                {
                    chosen = Some(ToolAction::XmlCopy);
                }
                if ui
                    .button("转 TypeScript")
                    .small()
                    .icon(IconName::FileCode)
                    .tooltip("根据 JSON 生成 TypeScript 接口并复制")
                    .clicked()
                {
                    chosen = Some(ToolAction::TsCopy);
                }
            });
            ui.row().w_fill().flex_wrap().gap_x(6).gap_y(6).children(|ui| {
                if ui
                    .button("从剪贴板导入")
                    .small()
                    .icon(IconName::Clipboard)
                    .tooltip("读取剪贴板中的 JSON（或 URL 参数）并载入编辑器")
                    .clicked()
                {
                    chosen = Some(ToolAction::ImportClipboard);
                }
                if ui
                    .button("URL 参数 → JSON")
                    .small()
                    .icon(IconName::FileJson)
                    .tooltip("把 a=1&b=2 形式的 URL 参数转换为 JSON")
                    .clicked()
                {
                    chosen = Some(ToolAction::ToggleUrl);
                }
            });
        });
        if let Some(action) = chosen {
            self.run_action(action, ui, &*ctx);
        }

        // ---- URL params panel ---------------------------------------------
        if self.url_panel {
            let mut convert = false;
            let mut close = false;
            ui.row()
                .w_fill()
                .items_center()
                .gap(6)
                .p(8)
                .bg(theme.muted)
                .rounded_sm()
                .children(|ui| {
                    ui.icon(IconName::FileJson)
                        .size(15.0)
                        .text_color(theme.muted_foreground);
                    let input = ui
                        .text_input(&mut self.url_input)
                        .placeholder(URL_PLACEHOLDER)
                        .mono()
                        .small()
                        .w_fill();
                    let resp = input.response();
                    if self.focus_url {
                        ui.focus(&resp);
                        self.focus_url = false;
                    }
                    if resp.submitted() {
                        convert = true;
                    }
                    if ui.button("转为 JSON").primary().small().clicked() {
                        convert = true;
                    }
                    if ui.button("关闭").ghost().small().clicked() {
                        close = true;
                    }
                });
            if convert {
                if self.apply_url_input() {
                    self.focus_editor = true;
                } else {
                    self.focus_url = true;
                }
            } else if close {
                self.url_panel = false;
                self.focus_editor = true;
            }
        }

        // ---- Filter row ----------------------------------------------------
        ui.row().w_fill().items_center().gap(6).children(|ui| {
            ui.icon(IconName::Filter)
                .size(14.0)
                .text_color(theme.muted_foreground);
            let resp = ui
                .text_input(&mut self.filter)
                .placeholder(FILTER_PLACEHOLDER)
                .mono()
                .small()
                .w_fill()
                .clearable()
                .response();
            if resp.changed() {
                self.filter_rev = self.filter_rev.wrapping_add(1);
                self.notice = None;
                if self.filter.trim().is_empty() {
                    // The filter was cleared: give the keyboard back to the editor.
                    self.focus_editor = true;
                }
            }
        });

        // ---- Editor / read-only filter preview -----------------------------
        let caret_at: Option<usize>;
        if preview_ok {
            let resp = ui
                .textarea(&mut self.preview)
                .read_only()
                .mono()
                .no_wrap()
                .h_fill()
                .placeholder("过滤结果")
                .response();
            caret_at = ui.text_selection(&resp).map(|selection| selection.caret);
        } else {
            let mut area = ui
                .textarea(&mut self.text)
                .mono()
                .no_wrap()
                .h_fill()
                .autofocus()
                .placeholder(EDITOR_PLACEHOLDER);
            if let Some((start, end)) = error_range {
                area = area.highlight(start..end, theme.danger.alpha(0.22));
            }
            let resp = area.response();
            if resp.changed() {
                self.text_rev = self.text_rev.wrapping_add(1);
                self.pristine = false;
                self.notice = None;
            }
            if std::mem::take(&mut self.focus_editor) {
                ui.focus(&resp);
            }
            if let Some(at) = self.pending_caret.take() {
                let at = at.min(self.text.len());
                ui.select_text(&resp, at..at);
            }
            caret_at = ui.text_selection(&resp).map(|selection| selection.caret);
        }

        // ---- Status bar ----------------------------------------------------
        let (status_text, status_kind): (String, u8) = if filter_active {
            if let Some(error) = &self.preview_error {
                (error.clone(), 2)
            } else if let Some((message, is_error)) = &self.notice {
                (message.clone(), if *is_error { 2 } else { 1 })
            } else {
                ("过滤结果（只读预览）；清空过滤框即可返回编辑".to_string(), 0)
            }
        } else if let Some((message, is_error)) = &self.notice {
            (message.clone(), if *is_error { 2 } else { 1 })
        } else if let Some(error) = &doc_error {
            (format!("解析失败：{}", error.message), 2)
        } else {
            (String::new(), 0)
        };
        let (line_count, char_count, caret_line, caret_col) = if preview_ok {
            let at = caret_at.unwrap_or(0);
            let (line, col) = line_col_at(&self.preview, at);
            (
                self.preview.lines().count(),
                self.preview.chars().count(),
                line,
                col,
            )
        } else {
            let at = caret_at.unwrap_or(0);
            let (line, col) = line_col_at(&self.text, at);
            (
                self.text.lines().count(),
                self.text.chars().count(),
                line,
                col,
            )
        };
        ui.row().w_fill().items_center().gap(6).children(|ui| {
            if !status_text.is_empty() {
                let (color, icon) = match status_kind {
                    2 => (theme.danger, Some(IconName::Warning)),
                    1 => (theme.success, Some(IconName::Success)),
                    _ => (theme.muted_foreground, None),
                };
                if let Some(icon) = icon {
                    ui.icon(icon).size(13.0).text_color(color);
                }
                ui.text(&status_text)
                    .text_sm()
                    .text_color(color)
                    .truncate();
            }
            ui.spacer();
            ui.text(format_args!(
                "第 {caret_line} 行，第 {caret_col} 列 · {line_count} 行 · {char_count} 字符"
            ))
            .text_sm()
            .muted();
        });
    }
}

impl Plugin for JsonPlugin {
    const ID: &'static str = "kite.json";
    const NAME: &'static str = "JSON 编辑器";
    const KEYWORD: &'static str = "json";
    const DESCRIPTION: &'static str =
        "JSON 格式化、压缩复制、去注释、XML / TypeScript 转换与路径过滤";
    const VERSION: &'static str = "0.2.0";

    fn new(_host: &HostApi) -> Self {
        Self::fresh()
    }

    fn ui(&mut self, ui: &mut Ui<'_>, ctx: &mut PluginCtx<'_>) {
        self.sync_query(ctx.query(), ui);
        ui.column()
            .fill()
            .gap(8)
            .children(|ui| self.body(ui, ctx));
    }
}

export_plugin!(JsonPlugin);

// ---------------------------------------------------------------------------
// Tests (pure UI-independent helpers; JSON logic tests live in json_core.rs)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use json_core::Json;

    #[test]
    fn url_submode_detection() {
        assert_eq!(url_submode("url a=1&b=2"), Some("a=1&b=2"));
        assert_eq!(url_submode("URL: a=1"), Some("a=1"));
        assert_eq!(url_submode("url=a=1"), Some("a=1"));
        assert_eq!(url_submode("url"), Some(""));
        assert_eq!(url_submode("  url   a=1"), Some("a=1"));
        assert_eq!(url_submode("urlfoo"), None);
        assert_eq!(url_submode(r#"{"url":1}"#), None);
        assert_eq!(url_submode("a=1&b=2"), None);
    }

    #[test]
    fn initial_content_prefers_query_then_clipboard_then_sample() {
        let (text, notice) = initial_content(r#"{"a":1}"#, Some(r#"{"b":2}"#));
        assert_eq!(text, "{\n  \"a\": 1\n}");
        assert_eq!(notice.unwrap().0, "已自动格式化输入的 JSON");

        let (text, notice) = initial_content("", Some(r#"{"b":2}"#));
        assert_eq!(text, "{\n  \"b\": 2\n}");
        assert_eq!(notice.unwrap().0, "已从剪贴板载入并格式化 JSON");

        let (text, notice) = initial_content("", Some("not json"));
        assert_eq!(text, SAMPLE_JSON);
        assert!(notice.is_none());

        let (text, notice) = initial_content("", None);
        assert_eq!(text, SAMPLE_JSON);
        assert!(notice.is_none());

        // Scalar JSON in the clipboard is not auto-loaded (same rule as the old extension).
        let (text, _) = initial_content("", Some("42"));
        assert_eq!(text, SAMPLE_JSON);
    }

    #[test]
    fn initial_content_reports_query_errors() {
        let (text, notice) = initial_content("not json", None);
        assert_eq!(text, "not json");
        let (message, is_error) = notice.unwrap();
        assert!(is_error);
        assert!(message.starts_with("JSON 解析失败："), "{message}");
        assert!(message.contains("第 1 行"), "{message}");
    }

    #[test]
    fn query_url_submode_converts_params() {
        let (text, notice) = initial_content("url a=1&b=hello+world&user[name]=kite", None);
        let value = parse_json(&text).unwrap();
        assert_eq!(
            format_minified(&value),
            r#"{"a":"1","b":"hello world","user":{"name":"kite"}}"#
        );
        let (message, is_error) = notice.unwrap();
        assert!(!is_error);
        assert!(message.contains("3 个 URL 参数"), "{message}");

        let (text, notice) = initial_content("url", None);
        assert_eq!(text, "");
        assert_eq!(notice.unwrap().0, URL_HINT);

        let (text, notice) = initial_content("url &&&", None);
        assert_eq!(text, "&&&");
        assert!(notice.unwrap().1);
    }

    #[test]
    fn clipboard_import_handles_json_url_and_garbage() {
        let (text, notice) = import_text(r#"{"a": [1, 2]}"#).unwrap();
        assert_eq!(text, "{\n  \"a\": [\n    1,\n    2\n  ]\n}");
        assert_eq!(notice.0, "已从剪贴板导入 JSON");

        let (text, notice) = import_text("a=1&b=2").unwrap();
        assert_eq!(text, "{\n  \"a\": \"1\",\n  \"b\": \"2\"\n}");
        assert!(notice.0.contains("2 个 URL 参数"), "{}", notice.0);

        let (message, is_error) = import_text("   ").unwrap_err();
        assert!(is_error);
        assert!(message.contains("剪贴板为空"), "{message}");

        let (message, is_error) = import_text("not json").unwrap_err();
        assert!(is_error);
        assert!(message.starts_with("剪贴板内容不是合法 JSON："), "{message}");
    }

    #[test]
    fn line_byte_range_covers_whole_lines() {
        let text = "ab\ncd\n";
        assert_eq!(line_byte_range(text, 1), Some((0, 2)));
        assert_eq!(line_byte_range(text, 2), Some((3, 5)));
        assert_eq!(line_byte_range(text, 3), Some((6, 6)));
        assert_eq!(line_byte_range(text, 4), None);
        assert_eq!(line_byte_range(text, 0), None);
        assert_eq!(line_byte_range("", 1), Some((0, 0)));
    }

    #[test]
    fn line_col_at_maps_caret_offsets() {
        let text = "ab\ncd";
        assert_eq!(line_col_at(text, 0), (1, 1));
        assert_eq!(line_col_at(text, 2), (1, 3));
        assert_eq!(line_col_at(text, 3), (2, 1));
        assert_eq!(line_col_at(text, 5), (2, 3));
        assert_eq!(line_col_at(text, 99), (2, 3));
        assert_eq!(line_col_at("你好", 3), (1, 2));
    }

    #[test]
    fn filter_result_preview_and_errors() {
        let root = r#"{"items":[{"name":"a","active":true},{"name":"b","active":false}]}"#;
        let preview =
            filter_result(root, ".items.filter(x => x.active == true).map(x => x.name)").unwrap();
        assert_eq!(preview, "[\n  \"a\"\n]");

        let error = filter_result(root, ".items.filter(x => x.)").unwrap_err();
        assert!(error.starts_with("过滤失败："), "{error}");

        let error = filter_result("{", ".a").unwrap_err();
        assert!(error.starts_with("JSON 解析失败："), "{error}");
    }

    #[test]
    fn minify_escaped_strips_outer_quotes() {
        let value = parse_json("{\"a\":\"x\\ny\"}").unwrap();
        let escaped = minify_escaped(&value);
        assert_eq!(escaped, r#"{\"a\":\"x\\ny\"}"#);
        // Wrapping it in quotes again must parse back to the minified document.
        let roundtrip = parse_json(&format!("\"{escaped}\"")).unwrap();
        assert_eq!(roundtrip, Json::Str(format_minified(&value)));
    }

    #[test]
    fn sample_json_is_valid_and_filterable() {
        let value = parse_json(SAMPLE_JSON).unwrap();
        let names = eval_filter(&value, ".extensions.map(x => x.name)").unwrap();
        assert_eq!(
            format_minified(&names),
            r#"["JSON 编辑器","编码小助手"]"#
        );
        assert!(looks_like_json(SAMPLE_JSON));
        assert!(looks_like_query("a=1&b=2"));
        assert!(!looks_like_query("{\"a\":1}"));
    }
}
