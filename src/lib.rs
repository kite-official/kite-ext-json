//! Kite 扩展：JSON 编辑器（复刻旧版 uTools JSON 编辑器）。
//!
//! 这是面向 `kite-sdk` 0.3（插件 ABI v1）与 CPUI 0.4.2 的版本，但界面不再使用
//! `textarea`：整块编辑面板由 `ui.canvas` 自绘，以还原旧版 GPUI 扩展的布局与交互：
//! * 58px 行号栏、折叠箭头、细竖线、13px 等宽语法着色、选区与琥珀色光标；
//! * 底部 38px 工具条：`this` + JS 过滤输入框 + 8 个旧版矢量图标按钮；
//! * 右下角绿色 / 红色提示条，3.2 秒（错误 4.8 秒）后自动消失；
//! * 点击 / 拖选、方向键、Home / End、PageUp / PageDown、Ctrl（macOS 为 ⌘）+ A/C/V/X、撤销 / 重做、
//!   Enter / Tab、IME 组合输入与滚轮滚动；
//! * JS 过滤实时切换为只读预览，清空过滤（或点击编辑区）恢复编辑；
//! * 纯逻辑（着色区间、折叠、光标、选区等）在 `src/editor.rs`，JSON 转换在 `src/json_core.rs`。

mod editor;
mod find;
mod import;
mod json_core;

use std::borrow::Cow;
use std::collections::HashSet;
use std::time::{Duration, Instant};

use cpui::{
    Color, CursorIcon, FillRule, Font, Key, LineCap, LineJoin, Painter, Path, Rect, Response, Side,
    Sizing, StrokeStyle, Ui,
};
use editor::{
    Editor, FilterField, LineInfo, TokenKind, build_lines, byte_from_char_index,
    char_index_from_byte, line_selection_span, locate_line, nearest_boundary, x_positions,
};
use json_core::{
    Json, escape_as_json_string, eval_filter, format_minified, format_pretty, json_to_typescript,
    json_to_xml, parse_json, strip_json_comments, url_params_to_json,
};
use kite_sdk::{HostApi, Plugin, PluginCtx, export_plugin, panel};

// ---------------------------------------------------------------------------
// Old GPUI palette (dark) and matching light palette
// ---------------------------------------------------------------------------

const AMBER: u32 = 0xF59E0B;

#[derive(Clone, Copy)]
struct Palette {
    editor_bg: Color,
    bar_bg: Color,
    filter_bg: Color,
    icon: Color,
    icon_hover: Color,
    icon_active: Color,
    gutter: Color,
    gutter_active: Color,
    fold: Color,
    gutter_sep: Color,
    text: Color,
    accent: Color,
    success: Color,
    danger: Color,
    json_key: Color,
    json_string: Color,
    json_number: Color,
    json_keyword: Color,
    json_punct: Color,
    selection: Color,
    toast_bg: Color,
    placeholder: Color,
    filter_text: Color,
    this_text: Color,
    separator: Color,
    border: Color,
}

impl Palette {
    fn for_theme(dark: bool) -> Self {
        if dark {
            Self {
                editor_bg: Color::hex(0x191D26),
                bar_bg: Color::hex(0x232936),
                filter_bg: Color::hex(0x151A23),
                icon: Color::hex(0xE2E2E2),
                icon_hover: Color::hex(0x3C3D40),
                icon_active: Color::hex(0x28292B),
                gutter: Color::hex(0x909CB2),
                gutter_active: Color::hex(0xFBCD87),
                fold: Color::hex(0xC5C5C5),
                gutter_sep: Color::hex(0x323A49),
                text: Color::hex(0xE6EAF2),
                accent: Color::hex(AMBER),
                success: Color::hex(0x34D399),
                danger: Color::hex(0xFF8A8A),
                json_key: Color::hex(0x9CDCFE),
                json_string: Color::hex(0x92DEBD),
                json_number: Color::hex(0xFBCD87),
                json_keyword: Color::hex(0xC7A3F9),
                json_punct: Color::hex(0xD4D4D4),
                selection: Color::hex(0x264F78).alpha(0.8),
                toast_bg: Color::hex(0x252526),
                placeholder: Color::hex(0xABABAB),
                filter_text: Color::hex(0xD8D8D8),
                this_text: Color::hex(0x9B9B9B),
                separator: Color::hex(0x56575A),
                border: Color::hex(0x2E2F33),
            }
        } else {
            // The old extension only shipped a dark screenshot; these light colours keep
            // the same roles and contrast on the light launcher.
            Self {
                editor_bg: Color::hex(0xFFFFFF),
                bar_bg: Color::hex(0xF5F7FB),
                filter_bg: Color::hex(0xFFFFFF),
                icon: Color::hex(0x3D4554),
                icon_hover: Color::hex(0xDCE2EC),
                icon_active: Color::hex(0xC8D0DE),
                gutter: Color::hex(0x7C8494),
                gutter_active: Color::hex(0xA95509),
                fold: Color::hex(0x687181),
                gutter_sep: Color::hex(0xE4E8EF),
                text: Color::hex(0x24292F),
                accent: Color::hex(0xD97706),
                success: Color::hex(0x0E8A63),
                danger: Color::hex(0xCF3F45),
                json_key: Color::hex(0x0451A5),
                json_string: Color::hex(0x087355),
                json_number: Color::hex(0xAB4E08),
                json_keyword: Color::hex(0x8250DF),
                json_punct: Color::hex(0x57606A),
                selection: Color::hex(0xB6D7FF).alpha(0.9),
                toast_bg: Color::hex(0xF8FAFC),
                placeholder: Color::hex(0x7A8392),
                filter_text: Color::hex(0x1F2937),
                this_text: Color::hex(0x5F697B),
                separator: Color::hex(0xC6CEDA),
                border: Color::hex(0xD8DDE7),
            }
        }
    }

    fn token(&self, kind: TokenKind) -> Color {
        match kind {
            TokenKind::Key => self.json_key,
            TokenKind::String => self.json_string,
            TokenKind::Number => self.json_number,
            TokenKind::Keyword => self.json_keyword,
            TokenKind::Punct => self.json_punct,
            TokenKind::Plain => self.text,
        }
    }
}

// ---------------------------------------------------------------------------
// Layout constants (taken from the old GPUI editor)
// ---------------------------------------------------------------------------

const CARD_RADIUS: f32 = 8.0;
const LINE_HEIGHT: f32 = 20.0;
const PAD_TOP: f32 = 6.0;
/// CPUI paints `Painter::text` with the glyph ink at the given top, whereas
/// GPUI's old `ShapedLine` added about 5px of leading inside its 20px row.
/// These offsets reproduce the old screenshot's vertical text placement.
const CODE_TEXT_DY: f32 = 5.0;
const NUMBER_TEXT_DY: f32 = 4.0;
const GUTTER_WIDTH: f32 = 58.0;
const CODE_LEFT: f32 = 62.0;
const CODE_FONT_SIZE: f32 = 13.0;
const NUMBER_FONT_SIZE: f32 = 11.5;
const BAR_HEIGHT: f32 = 38.0;
const THIS_WIDTH: f32 = 40.0;
const ICON_SIZE: f32 = 20.0;
const ICON_BUTTON_WIDTH: f32 = 36.0;
const ICON_BUTTON_HEIGHT: f32 = 38.0;
const SEPARATOR_WIDTH: f32 = 1.0;
const ICON_SCALE: f32 = 1.22;
const TOOL_COUNT: usize = 8;
const TOOLBAR_WIDTH: f32 = TOOL_COUNT as f32 * ICON_BUTTON_WIDTH + SEPARATOR_WIDTH;
const CODE_RIGHT_PAD: f32 = 8.0;
const TOAST_DURATION: Duration = Duration::from_millis(3200);
const TOAST_ERROR_DURATION: Duration = Duration::from_millis(4800);
const TOAST_HEIGHT: f32 = 33.0;

// ---------------------------------------------------------------------------
// Sample and copy (same wording as the old GPUI extension)
// ---------------------------------------------------------------------------

/// The short sample JSON shown in the old screenshots.
const SAMPLE_JSON: &str = r#"{
  "name": "kite",
  "version": "0.3.4",
  "native": true,
  "features": [
    "search",
    "extensions",
    "detached-window"
  ]
}"#;

const FILTER_PLACEHOLDER: &str = "过滤路径，例如 .items[0].name";
const URL_HINT: &str = "输入 a=1&b=2 形式的 URL 参数后自动转换";

// ---------------------------------------------------------------------------
// Toolbar model
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToolAction {
    Format,
    CollapseAll,
    ExpandAll,
    StripComments,
    MinifyCopy,
    MinifyQuoteCopy,
    XmlCopy,
    TsCopy,
}

const TOOL_ACTIONS: [ToolAction; TOOL_COUNT] = [
    ToolAction::Format,
    ToolAction::CollapseAll,
    ToolAction::ExpandAll,
    ToolAction::StripComments,
    ToolAction::MinifyCopy,
    ToolAction::MinifyQuoteCopy,
    ToolAction::XmlCopy,
    ToolAction::TsCopy,
];

impl ToolAction {
    fn tooltip(self) -> &'static str {
        match self {
            Self::Format => "格式化 JSON（2 空格缩进）",
            Self::CollapseAll => "折叠全部",
            Self::ExpandAll => "展开全部",
            Self::StripComments => "去除注释并格式化",
            Self::MinifyCopy => "压缩 JSON 并复制",
            Self::MinifyQuoteCopy => "压缩转义 JSON 并复制",
            Self::XmlCopy => "转换为 XML 并复制",
            Self::TsCopy => "转换为 TypeScript 并复制",
        }
    }
}

fn icon_button_left(index: usize, width: f32) -> f32 {
    width - TOOLBAR_WIDTH
        + index as f32 * ICON_BUTTON_WIDTH
        + if index >= 4 { SEPARATOR_WIDTH } else { 0.0 }
}

fn toolbar_left(width: f32) -> f32 {
    width - TOOLBAR_WIDTH
}

fn icon_at(x: f32, y: f32, width: f32, height: f32) -> Option<ToolAction> {
    let bar_top = height - BAR_HEIGHT;
    if x < 0.0 || x >= width || y < bar_top || y >= height {
        return None;
    }
    let rel = x - toolbar_left(width);
    for (index, action) in TOOL_ACTIONS.iter().enumerate() {
        let left =
            index as f32 * ICON_BUTTON_WIDTH + if index >= 4 { SEPARATOR_WIDTH } else { 0.0 };
        if rel >= left && rel < left + ICON_BUTTON_WIDTH {
            return Some(*action);
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Pure helpers shared with tests (auto content, filter, clipboard)
// ---------------------------------------------------------------------------

fn looks_like_json(text: &str) -> bool {
    let trimmed = text.trim();
    (trimmed.starts_with('{') || trimmed.starts_with('[')) && parse_json(trimmed).is_ok()
}

#[cfg(test)]
fn looks_like_query(text: &str) -> bool {
    let trimmed = text.trim();
    trimmed.contains('=') && !trimmed.contains('\n')
}

/// `json url a=1&b=2` 的 `url` 子模式：返回参数部分（可能为空串）。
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

fn parse_error_notice(error: &json_core::JsonError) -> (String, bool) {
    (format!("JSON 解析失败：{}", error.display()), true)
}

/// 按查询文本载入内容：`url ...` 子模式或 JSON。
fn load_from_query(query: &str) -> (String, Option<(String, bool)>) {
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
            Err(error) => (
                source.to_string(),
                Some((format!("URL 参数解析失败：{error}"), true)),
            ),
        };
    }
    if let Some((json, kind)) = import::convert(query) {
        return (json, Some((format!("已将 {kind} 转换为 JSON"), false)));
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
/// 否则载入旧版示例。
fn initial_content(query: &str, clipboard: Option<&str>) -> (String, Option<(String, bool)>) {
    if !query.trim().is_empty() {
        return load_from_query(query);
    }
    if let Some(clip) = clipboard {
        let text = clip.trim();
        if looks_like_json(text) {
            return (
                format_pretty(
                    &parse_json(text).expect("looks_like_json already parsed"),
                    2,
                ),
                Some(("已从剪贴板载入并格式化 JSON".to_string(), false)),
            );
        }
        if let Some((json, kind)) = import::convert(text) {
            return (json, Some((format!("已从剪贴板转换 {kind}"), false)));
        }
    }
    (SAMPLE_JSON.to_string(), None)
}

/// 压缩后转义成 JSON 字符串内容（去掉最外层引号）。
fn minify_escaped(value: &Json) -> String {
    let quoted = escape_as_json_string(&format_minified(value));
    quoted
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or(&quoted)
        .to_string()
}

/// 计算过滤预览：成功时为格式化后的结果，失败时为面向用户的错误文本。
fn filter_result(text: &str, filter: &str) -> Result<String, String> {
    let value = parse_json(text).map_err(|error| format!("JSON 解析失败：{}", error.display()))?;
    let picked =
        eval_filter(&value, filter.trim()).map_err(|error| format!("过滤失败：{error}"))?;
    Ok(format_pretty(&picked, 2))
}

// These helpers belonged to the previous CPUI migration. They are kept (and
// covered by the original tests) even though the restored old toolbar no
// longer has a separate "import clipboard" button.
#[cfg(test)]
fn import_text(text: &str) -> Result<(String, (String, bool)), (String, bool)> {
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
                Err((
                    format!("剪贴板内容不是合法 JSON：{}", error.display()),
                    true,
                ))
            }
        }
    }
}

#[cfg(test)]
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

#[cfg(test)]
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

// ---------------------------------------------------------------------------
// Plugin state
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Focus {
    Editor,
    Filter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Press {
    Editor { anchor: usize },
    Filter,
    Icon(ToolAction),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NoticeKind {
    Success,
    Error,
}

#[derive(Clone, Debug)]
struct Notice {
    message: String,
    kind: NoticeKind,
    shown_at: Instant,
}

impl Notice {
    fn duration(&self) -> Duration {
        match self.kind {
            NoticeKind::Success => TOAST_DURATION,
            NoticeKind::Error => TOAST_ERROR_DURATION,
        }
    }
}

struct JsonPlugin {
    editor: Editor,
    find: find::Find,
    filter: FilterField,
    focus: Focus,
    notice: Option<Notice>,
    initialized: bool,
    last_query: String,
    /// 编辑器内容仍是程序载入的、用户还没有手动改过；此时查询文本变化会重新载入。
    pristine: bool,
    /// 第一帧请求把键盘焦点交给自绘画布。
    want_focus: bool,
    press: Option<Press>,
    last_token_click: Option<(usize, usize)>,
    scroll_accum: f32,
    last_rect: Rect,
    #[cfg(test)]
    first_row_x: Vec<f32>,
    /// Last filter error shown in the toast. Keeping it lets a persistent
    /// read-only error preview re-render without resetting the toast timer.
    preview_error: Option<String>,
}

fn empty_rect() -> Rect {
    Rect::new(0.0, 0.0, 0.0, 0.0)
}

impl JsonPlugin {
    fn fresh() -> Self {
        Self {
            editor: Editor::new(""),
            find: find::Find::default(),
            filter: FilterField::default(),
            focus: Focus::Editor,
            notice: None,
            initialized: false,
            last_query: String::new(),
            pristine: true,
            want_focus: true,
            press: None,
            last_token_click: None,
            scroll_accum: 0.0,
            last_rect: empty_rect(),
            #[cfg(test)]
            first_row_x: Vec::new(),
            preview_error: None,
        }
    }

    fn set_notice(&mut self, message: impl Into<String>, is_error: bool) {
        self.notice = Some(Notice {
            message: message.into(),
            kind: if is_error {
                NoticeKind::Error
            } else {
                NoticeKind::Success
            },
            shown_at: Instant::now(),
        });
    }

    fn clear_notice(&mut self) {
        self.notice = None;
    }

    fn tick_notice(&mut self) {
        if let Some(notice) = &self.notice
            && notice.shown_at.elapsed() >= notice.duration()
        {
            self.notice = None;
        }
    }

    /// Turn a newly appearing filter error into a normal, auto-dismissing
    /// error toast. The same error is only announced once; fixing or clearing
    /// the filter clears the matching toast (though typing already cleared it).
    fn sync_preview_error(&mut self, preview: &Option<Result<String, String>>) {
        match preview {
            Some(Err(error)) => {
                if self.preview_error.as_deref() != Some(error.as_str()) {
                    self.preview_error = Some(error.clone());
                    self.set_notice(error.clone(), true);
                }
            }
            _ => {
                if let Some(previous) = self.preview_error.take()
                    && self.notice.as_ref().is_some_and(|notice| {
                        notice.kind == NoticeKind::Error && notice.message == previous
                    })
                {
                    self.notice = None;
                }
            }
        }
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
            self.editor.reset(text, 0);
            self.filter = FilterField::default();
            self.focus = Focus::Editor;
            self.pristine = true;
            self.want_focus = true;
            self.press = None;
            self.last_token_click = None;
            self.scroll_accum = 0.0;
            self.preview_error = None;
            self.notice = notice.map(|(message, is_error)| Notice {
                message,
                kind: if is_error {
                    NoticeKind::Error
                } else {
                    NoticeKind::Success
                },
                shown_at: Instant::now(),
            });
            return;
        }
        if query == self.last_query {
            return;
        }
        self.last_query = query.to_string();
        if self.pristine && !query.trim().is_empty() {
            let (text, notice) = load_from_query(query);
            self.find.close();
            self.editor.reset(text, 0);
            self.filter = FilterField::default();
            self.focus = Focus::Editor;
            self.want_focus = true;
            self.press = None;
            self.last_token_click = None;
            self.scroll_accum = 0.0;
            self.preview_error = None;
            self.notice = notice.map(|(message, is_error)| Notice {
                message,
                kind: if is_error {
                    NoticeKind::Error
                } else {
                    NoticeKind::Success
                },
                shown_at: Instant::now(),
            });
        }
    }

    fn copy_with<F: FnOnce(&Json) -> String>(
        &mut self,
        ui: &mut Ui<'_>,
        ok_message: &str,
        render: F,
    ) {
        match parse_json(&self.editor.text) {
            Ok(value) => {
                let content = render(&value);
                ui.copy_text(content);
                self.set_notice(ok_message, false);
            }
            Err(error) => self.set_notice(parse_error_notice(&error).0, true),
        }
    }

    /// Execute one of the eight bottom toolbar operations. The order and the
    /// success / error messages follow the old GPUI `run_tool`.
    fn run_tool(&mut self, action: ToolAction, ui: &mut Ui<'_>) {
        self.pristine = false;
        self.scroll_accum = 0.0;
        match action {
            ToolAction::Format => match parse_json(&self.editor.text) {
                Ok(value) => {
                    self.editor.replace_with(format_pretty(&value, 2));
                    self.set_notice("已格式化 JSON", false);
                }
                Err(error) => self.set_notice(parse_error_notice(&error).0, true),
            },
            ToolAction::CollapseAll => {
                self.editor.collapse_all();
                self.focus = Focus::Editor;
                self.clear_notice();
            }
            ToolAction::ExpandAll => {
                self.editor.expand_all();
                self.focus = Focus::Editor;
                self.clear_notice();
            }
            ToolAction::StripComments => {
                let stripped = strip_json_comments(&self.editor.text);
                match parse_json(&stripped) {
                    Ok(value) => {
                        self.editor.replace_with(format_pretty(&value, 2));
                        self.set_notice("已去除注释", false);
                    }
                    Err(error) => {
                        self.editor.replace_with(stripped);
                        self.set_notice(parse_error_notice(&error).0, true);
                    }
                }
            }
            ToolAction::MinifyCopy => {
                self.copy_with(ui, "已复制压缩 JSON", format_minified);
            }
            ToolAction::MinifyQuoteCopy => {
                self.copy_with(ui, "已复制压缩转义 JSON", minify_escaped);
            }
            ToolAction::XmlCopy => {
                self.copy_with(ui, "已复制转换 XML", json_to_xml);
            }
            ToolAction::TsCopy => {
                self.copy_with(ui, "已复制转换 TypeScript", json_to_typescript);
            }
        }
    }

    /// Byte offset in the filter for a pointer x (local to the card).
    fn filter_char_at(&self, metrics: &PaintMetrics, x: f32) -> usize {
        if metrics.filter_xs.is_empty() {
            return 0;
        }
        let rel = x - (metrics.filter_x + 8.0);
        nearest_boundary(&metrics.filter_xs, rel).min(metrics.filter_visible_chars)
    }

    /// Byte offset in the editable document for a click. `None` for clicks in
    /// the gutter or above the first row; clicks below the last visible row go
    /// to the end of the document (old `click_editor_end`).
    fn editor_offset_at(&self, metrics: &PaintMetrics, x: f32, y: f32) -> Option<usize> {
        if y < 0.0 || y >= metrics.editor_h || x < CODE_LEFT {
            return None;
        }
        let row = ((y - PAD_TOP) / LINE_HEIGHT).floor();
        if row < 0.0 {
            return None;
        }
        let row = row as usize;
        if row >= metrics.display_rows.len() {
            return Some(self.editor.text.len());
        }
        self.editor_offset_in_row(metrics, row, x)
    }

    /// Like `editor_offset_at`, but clamps the pointer into the editor area so
    /// a drag can select past the right edge or the last row.
    fn editor_offset_at_clamped(&self, metrics: &PaintMetrics, x: f32, y: f32) -> usize {
        let max_y = (metrics.editor_h - 0.01).max(0.0);
        let y = y.clamp(0.0, max_y);
        let x = x.max(CODE_LEFT);
        let row = (((y - PAD_TOP) / LINE_HEIGHT).floor().max(0.0)) as usize;
        if row >= metrics.display_rows.len() {
            return self.editor.text.len();
        }
        self.editor_offset_in_row(metrics, row, x)
            .unwrap_or(self.editor.text.len())
    }

    fn editor_offset_in_row(&self, metrics: &PaintMetrics, row: usize, x: f32) -> Option<usize> {
        let xs = metrics.row_x.get(row)?;
        let orig = *metrics.display_rows.get(row)?;
        let line = self.editor.lines.get(orig)?;
        let char_idx = nearest_boundary(xs, (x - CODE_LEFT).max(0.0));
        let byte = byte_from_char_index(&line.text, char_idx);
        Some(line.start + byte)
    }

    fn double_click_range_at(
        &self,
        metrics: &PaintMetrics,
        x: f32,
        y: f32,
    ) -> Option<(usize, usize)> {
        if y < PAD_TOP || y >= metrics.editor_h || x < CODE_LEFT {
            return None;
        }
        let row = ((y - PAD_TOP) / LINE_HEIGHT) as usize;
        let line = self.editor.lines.get(*metrics.display_rows.get(row)?)?;
        let xs = metrics.row_x.get(row)?;
        // Hit the character under the pointer, not the nearest caret boundary.
        let col = xs
            .partition_point(|&edge| edge <= x - CODE_LEFT)
            .checked_sub(1)?;
        line.double_click_range_at(byte_from_char_index(&line.text, col))
    }

    fn fold_line_at(&self, metrics: &PaintMetrics, x: f32, y: f32) -> Option<usize> {
        if x < GUTTER_WIDTH - 22.0 || x >= GUTTER_WIDTH || y < 0.0 || y >= metrics.editor_h {
            return None;
        }
        let row = ((y - PAD_TOP) / LINE_HEIGHT).floor();
        if row < 0.0 {
            return None;
        }
        let orig = *metrics.display_rows.get(row as usize)?;
        matches!(self.editor.folds.get(orig), Some(Some(_))).then_some(orig)
    }

    /// Keyboard handling for the focused canvas. Returns whether anything
    /// changed (so the caller requests another frame).
    fn handle_keys(
        &mut self,
        ui: &mut Ui<'_>,
        resp: &Response,
        page_rows: usize,
        shift: bool,
    ) -> bool {
        if self.focus == Focus::Filter {
            return self.handle_filter_keys(ui, resp, shift);
        }

        if ui.key_pressed_on(resp, Key::Cut)
            || (resp.focused() && ui.shortcut_pressed(cpui::Shortcut::new('x').ctrl()))
        {
            if self.filter.text.trim().is_empty()
                && let Some(content) = self.editor.cut()
            {
                ui.copy_text(content);
                self.pristine = false;
                self.set_notice("已剪切到剪贴板", false);
            }
            return true;
        }

        // The old `on_input_event` cleared the filter for any editor key.
        let mut changed = false;
        if !self.filter.text.is_empty() {
            self.filter.clear();
            changed = true;
        }

        if ui.key_pressed_on(resp, Key::SelectAll) {
            self.editor.select_all();
            return true;
        }
        if ui.key_pressed_on(resp, Key::Copy) {
            let content = self
                .editor
                .selected_text()
                .map(str::to_string)
                .or_else(|| (!self.editor.text.is_empty()).then(|| self.editor.text.clone()));
            if let Some(content) = content {
                ui.copy_text(content);
                self.set_notice("已复制到剪贴板", false);
            }
            return true;
        }
        if ui.key_pressed_on(resp, Key::Undo) {
            if self.editor.undo() {
                self.pristine = false;
                self.clear_notice();
                return true;
            }
            return changed;
        }
        if ui.key_pressed_on(resp, Key::Redo) {
            if self.editor.redo() {
                self.pristine = false;
                self.clear_notice();
                return true;
            }
            return changed;
        }

        if ui.key_pressed_on(resp, Key::Left) || ui.key_pressed_on(resp, Key::WordLeft) {
            self.editor.move_left(shift);
            return true;
        }
        if ui.key_pressed_on(resp, Key::Right) || ui.key_pressed_on(resp, Key::WordRight) {
            self.editor.move_right(shift);
            return true;
        }
        if ui.key_pressed_on(resp, Key::Up) {
            self.editor.move_vertical(-1, shift, page_rows);
            return true;
        }
        if ui.key_pressed_on(resp, Key::Down) {
            self.editor.move_vertical(1, shift, page_rows);
            return true;
        }
        if ui.key_pressed_on(resp, Key::PageUp) {
            self.editor.move_page(-1, shift, page_rows);
            return true;
        }
        if ui.key_pressed_on(resp, Key::PageDown) {
            self.editor.move_page(1, shift, page_rows);
            return true;
        }
        if ui.key_pressed_on(resp, Key::Home) {
            self.editor.move_home(shift);
            return true;
        }
        if ui.key_pressed_on(resp, Key::End) {
            self.editor.move_end(shift);
            return true;
        }
        if ui.key_pressed_on(resp, Key::Backspace) {
            self.clear_notice();
            if self.editor.backspace() {
                self.pristine = false;
                return true;
            }
            return changed;
        }
        if ui.key_pressed_on(resp, Key::Delete) {
            self.clear_notice();
            if self.editor.delete_forward() {
                self.pristine = false;
                return true;
            }
            return changed;
        }
        if ui.key_pressed_on(resp, Key::Enter) {
            self.clear_notice();
            self.editor.insert("\n");
            self.pristine = false;
            return true;
        }
        if ui.key_pressed_on(resp, Key::Tab) {
            self.clear_notice();
            self.editor.insert("  ");
            self.pristine = false;
            return true;
        }
        changed
    }

    fn handle_filter_keys(&mut self, ui: &mut Ui<'_>, resp: &Response, shift: bool) -> bool {
        if ui.key_pressed_on(resp, Key::SelectAll) {
            self.filter.select_all();
            return true;
        }
        if ui.key_pressed_on(resp, Key::Copy) {
            let content = self
                .filter
                .selected_text()
                .map(str::to_string)
                .or_else(|| (!self.filter.text.is_empty()).then(|| self.filter.text.clone()));
            if let Some(content) = content {
                ui.copy_text(content);
                self.set_notice("已复制过滤表达式", false);
            }
            return true;
        }
        if ui.key_pressed_on(resp, Key::Cut) {
            if let Some(cut) = self.filter.cut() {
                ui.copy_text(cut);
                self.set_notice("已剪切过滤表达式", false);
                if self.filter.text.is_empty() {
                    self.focus = Focus::Editor;
                }
            }
            return true;
        }
        if ui.key_pressed_on(resp, Key::Left) || ui.key_pressed_on(resp, Key::WordLeft) {
            self.filter.move_left(shift);
            return true;
        }
        if ui.key_pressed_on(resp, Key::Right) || ui.key_pressed_on(resp, Key::WordRight) {
            self.filter.move_right(shift);
            return true;
        }
        if ui.key_pressed_on(resp, Key::Home) {
            self.filter.move_home(shift);
            return true;
        }
        if ui.key_pressed_on(resp, Key::End) {
            self.filter.move_end(shift);
            return true;
        }
        if ui.key_pressed_on(resp, Key::Backspace) {
            let changed = self.filter.backspace();
            if changed {
                self.clear_notice();
            }
            if self.filter.text.is_empty() {
                self.focus = Focus::Editor;
                return true;
            }
            return changed;
        }
        if ui.key_pressed_on(resp, Key::Delete) {
            let changed = self.filter.delete_forward();
            if changed {
                self.clear_notice();
            }
            return changed;
        }
        if ui.key_pressed_on(resp, Key::Enter) {
            self.focus = Focus::Editor;
            self.clear_notice();
            return true;
        }
        if ui.key_pressed_on(resp, Key::Tab) {
            self.filter.insert("  ");
            return true;
        }
        false
    }

    fn body(&mut self, ui: &mut Ui<'_>) {
        self.tick_notice();

        let pointer = ui.input().pointer;
        let input_pressed = ui.input().pressed;
        let input_released = ui.input().released;
        let input_down = ui.input().down;
        let shift = ui.input().shift;
        let scroll_delta = ui.input().scroll;
        let preedit = ui.input().preedit.clone();
        let palette = Palette::for_theme(ui.theme().is_dark());
        let old_scroll = self.editor.scroll;
        let press_for_paint = self.press;
        let hover_icon_for_paint = local_pointer(self.last_rect, pointer)
            .and_then(|(x, y)| icon_at(x, y, self.last_rect.w, self.last_rect.h));
        let pressed_icon = if input_down {
            match press_for_paint {
                Some(Press::Icon(action)) => Some(action),
                _ => None,
            }
        } else {
            None
        };

        // ---- Paint the whole card (editor + bottom bar + toast) -------------
        let filter_trimmed = self.filter.text.trim();
        let preview_result = if filter_trimmed.is_empty() {
            None
        } else {
            Some(filter_result(&self.editor.text, filter_trimmed))
        };
        self.sync_preview_error(&preview_result);
        let was_finding = self.find.open;
        let preview = preview_result
            .as_ref()
            .and_then(|result| result.as_deref().ok());
        let reveal = self.find.bar(
            ui,
            preview.unwrap_or(&self.editor.text),
            if preview_result.is_none() {
                self.editor.selection()
            } else {
                None
            },
            if preview_result.is_none() {
                self.editor.cursor
            } else {
                0
            },
        );
        if self.find.open {
            self.press = None;
            self.last_token_click = None;
            if let Some(start) = reveal
                && preview_result.is_none()
            {
                let (line, _) = locate_line(&self.editor.lines, start);
                self.editor.collapsed.retain(|&opening| {
                    opening >= line
                        || !matches!(self.editor.folds[opening], Some(end) if line <= end)
                });
                self.editor.anchor = Some(start);
                self.editor.cursor = start + self.find.query.len();
                self.editor.preferred_col = None;
            }
        } else if was_finding {
            self.want_focus = true;
        }
        let (resp, metrics) = {
            let (display_lines, display_rows, editable): (Cow<'_, [LineInfo]>, Vec<usize>, bool) =
                match &preview_result {
                    Some(Ok(formatted)) => {
                        let lines = build_lines(formatted);
                        let rows = (0..lines.len()).collect();
                        (Cow::Owned(lines), rows, false)
                    }
                    Some(Err(_)) => {
                        let rows = (0..self.editor.lines.len()).collect();
                        (Cow::Borrowed(&self.editor.lines), rows, false)
                    }
                    None => {
                        let rows = self.editor.rows();
                        (Cow::Borrowed(&self.editor.lines), rows, true)
                    }
                };
            let selection = if editable && !self.find.open {
                self.editor.selection()
            } else {
                None
            };
            let show_caret = editable && self.focus == Focus::Editor && !self.find.open;
            let notice_for_paint: Option<(&str, bool)> = self
                .notice
                .as_ref()
                .map(|notice| (notice.message.as_str(), notice.kind == NoticeKind::Error));
            let empty_folds: [Option<usize>; 0] = [];
            let folds: &[Option<usize>] = if editable {
                &self.editor.folds
            } else {
                &empty_folds
            };
            let model = Render {
                palette,
                find: &self.find,
                reveal,
                lines: display_lines.as_ref(),
                display_rows: &display_rows,
                folds,
                collapsed: &self.editor.collapsed,
                editable,
                cursor: self.editor.cursor,
                selection,
                show_caret,
                scroll: self.editor.scroll,
                filter_text: &self.filter.text,
                filter_cursor: self.filter.cursor,
                filter_selection: self.filter.selection(),
                filter_focused: self.focus == Focus::Filter && !self.find.open,
                notice: notice_for_paint,
                hover_icon: hover_icon_for_paint,
                pressed_icon,
                preedit: if self.find.open { "" } else { &preedit },
            };
            let mut metrics = PaintMetrics::default();
            let resp = ui
                .canvas(Sizing::FILL, Sizing::FILL)
                .ime()
                .keys(&[Key::PageUp, Key::PageDown, Key::Tab])
                .track_pointer()
                .rounded(CARD_RADIUS)
                .paint(|p| paint_editor(p, &model, &mut metrics));
            (resp, metrics)
        };

        // The locally clamped scroll offset from this frame's paint.
        self.editor.scroll = metrics.scroll;
        #[cfg(test)]
        if let Some(xs) = metrics.row_x.first() {
            self.first_row_x.clone_from(xs);
        }
        let mut changed = false;
        // Only bring the caret back into view when an edit / navigation /
        // pointer action asks for it. Free wheel scrolling must not be snapped
        // back to the caret row on the next repaint.
        let mut ensure_caret = false;
        let filter_now = preview_result.is_some();
        let w = metrics.width;
        let h = metrics.height;
        let bar_top = h - BAR_HEIGHT;
        let local = local_pointer(resp.rect(), pointer);
        let in_card =
            |lx: f32, ly: f32| w > 0.0 && h > 0.0 && lx >= 0.0 && lx < w && ly >= 0.0 && ly < h;

        // ---- Pointer: press --------------------------------------------------
        if input_pressed
            && let Some((lx, ly)) = local
            && in_card(lx, ly)
        {
            if self.find.open {
                self.find.close();
                self.want_focus = true;
                changed = true;
            }
            if ly >= bar_top {
                if let Some(action) = icon_at(lx, ly, w, h) {
                    self.press = Some(Press::Icon(action));
                } else if lx >= THIS_WIDTH && lx < toolbar_left(w) {
                    self.press = Some(Press::Filter);
                    self.focus = Focus::Filter;
                    self.pristine = false;
                    self.clear_notice();
                    let char_idx = self.filter_char_at(&metrics, lx);
                    let byte = byte_from_char_index(&self.filter.text, char_idx);
                    if shift {
                        self.filter.anchor.get_or_insert(self.filter.cursor);
                    } else {
                        self.filter.anchor = None;
                    }
                    self.filter.cursor = byte;
                    changed = true;
                    ui.focus(&resp);
                } else {
                    self.press = None;
                }
            } else if filter_now {
                // Read-only preview: a click in the editor returns to editing
                // (old `focus_editor`: clear filter, keep caret, clear selection).
                self.filter.clear();
                self.focus = Focus::Editor;
                self.clear_notice();
                self.editor.anchor = None;
                self.press = None;
                ensure_caret = true;
                changed = true;
                ui.focus(&resp);
            } else if let Some(line) = self.fold_line_at(&metrics, lx, ly) {
                self.editor.toggle_fold(line);
                self.focus = Focus::Editor;
                self.clear_notice();
                self.press = None;
                ensure_caret = true;
                changed = true;
                ui.focus(&resp);
            } else if lx >= CODE_LEFT {
                self.focus = Focus::Editor;
                self.clear_notice();
                if !self.filter.text.is_empty() {
                    self.filter.clear();
                }
                let old_cursor = self.editor.cursor;
                if let Some(offset) = self.editor_offset_at(&metrics, lx, ly) {
                    self.editor.cursor = offset.min(self.editor.text.len());
                }
                if shift {
                    self.editor.anchor = Some(old_cursor);
                } else {
                    self.editor.anchor = None;
                }
                self.editor.preferred_col = None;
                let anchor = self.editor.anchor.unwrap_or(self.editor.cursor);
                self.press = Some(Press::Editor { anchor });
                ensure_caret = true;
                changed = true;
                ui.focus(&resp);
            } else {
                self.press = None;
            }
        }

        // ---- Pointer: drag selection ----------------------------------------
        if input_down
            && let Some(Press::Editor { anchor }) = self.press
            && let Some((lx, ly)) = local
            && w > 0.0
        {
            let offset = self.editor_offset_at_clamped(&metrics, lx, ly);
            if self.editor.cursor != offset || self.editor.anchor != Some(anchor) {
                self.focus = Focus::Editor;
                self.editor.cursor = offset;
                self.editor.anchor = Some(anchor);
                self.editor.preferred_col = None;
                ensure_caret = true;
                changed = true;
            }
        }

        // ---- Pointer: release ------------------------------------------------
        if input_released {
            // CPUI counts nearby presses on the whole canvas, including drags.
            // Only pair two plain clicks on the same JSON token.
            let previous = self.last_token_click.take();
            if matches!(self.press, Some(Press::Editor { .. }))
                && resp.clicked()
                && !shift
                && self.editor.selection().is_none()
                && let Some((lx, ly)) = local
                && let Some((start, end)) = self.double_click_range_at(&metrics, lx, ly)
            {
                if resp.clicks() >= 2 && previous == Some((start, end)) {
                    self.editor.anchor = Some(start);
                    self.editor.cursor = end;
                    ensure_caret = true;
                    changed = true;
                } else {
                    self.last_token_click = Some((start, end));
                }
            } else if let Some(Press::Icon(action)) = self.press
                && let Some((lx, ly)) = local
                && in_card(lx, ly)
                && icon_at(lx, ly, w, h) == Some(action)
            {
                self.run_tool(action, ui);
                ensure_caret = true;
                changed = true;
            }
            self.press = None;
        }

        // ---- Wheel over the editor area --------------------------------------
        if scroll_delta != 0.0
            && let Some((lx, ly)) = local
            && w > 0.0
            && lx >= 0.0
            && lx < w
            && ly >= 0.0
            && ly < metrics.editor_h
        {
            self.scroll_accum += scroll_delta;
            let steps = (self.scroll_accum / LINE_HEIGHT).trunc() as i32;
            if steps != 0 {
                self.scroll_accum -= steps as f32 * LINE_HEIGHT;
                self.editor
                    .scroll_by(steps, metrics.page_rows, metrics.display_row_count);
                changed = true;
            }
        }

        // ---- Keyboard --------------------------------------------------------
        if !self.find.open && self.handle_keys(ui, &resp, metrics.page_rows.max(1), shift) {
            changed = true;
            if self.focus == Focus::Editor {
                ensure_caret = true;
            }
        }

        // ---- Typed / pasted / IME-committed text -----------------------------
        if !self.find.open
            && let Some(ime) = ui.ime_on(&resp)
        {
            let typed = ime.text().to_string();
            if !typed.is_empty() {
                if self.focus == Focus::Filter {
                    if self.filter.insert(&typed) {
                        self.pristine = false;
                        self.clear_notice();
                        changed = true;
                    }
                } else {
                    if !self.filter.text.is_empty() {
                        self.filter.clear();
                    }
                    self.clear_notice();
                    let whole = self.editor.text.is_empty()
                        || self.editor.selection() == Some((0, self.editor.text.len()));
                    if ime.pasted() && whole && let Some((json, _)) = import::convert(&typed) {
                        self.editor.insert(&json);
                    } else {
                        self.editor.insert(&typed);
                    }
                    self.pristine = false;
                    ensure_caret = true;
                    changed = true;
                }
            }
        }

        // ---- Keep the caret / scroll valid after this frame's changes --------
        let page_rows = metrics.page_rows.max(1);
        if !self.filter.text.trim().is_empty() {
            let total = match filter_result(&self.editor.text, &self.filter.text) {
                Ok(formatted) => build_lines(&formatted).len(),
                Err(_) => self.editor.lines.len(),
            };
            self.editor.clamp_scroll(page_rows, total);
        } else if ensure_caret {
            self.editor.ensure_visible(page_rows);
        }
        if self.editor.scroll != old_scroll {
            changed = true;
        }

        // ---- Focus, cursor shape and icon tooltip ----------------------------
        // `want_focus` covers the initial entry in the main window. When the
        // user pressed Ctrl+D, the same plugin instance is rendered in a new
        // (detached) window whose focus state is empty: re-acquire focus so
        // typing lands in the editor unless the find field owns the keyboard.
        if !self.find.open && (self.want_focus || !resp.focused()) {
            ui.focus(&resp);
            self.want_focus = false;
            changed = true;
        }
        let local_now = local_pointer(resp.rect(), pointer).or(local);
        let hover_icon_now = local_now.and_then(|(lx, ly)| icon_at(lx, ly, w, h));
        if let Some(action) = hover_icon_now {
            ui.set_cursor(CursorIcon::Pointer);
            ui.tooltip_with(&resp, action.tooltip()).side(Side::Top);
        } else if let Some((lx, ly)) = local_now
            && in_card(lx, ly)
        {
            if ly >= bar_top {
                if lx >= THIS_WIDTH && lx < toolbar_left(w) {
                    ui.set_cursor(CursorIcon::Text);
                }
            } else if lx < GUTTER_WIDTH {
                if self.fold_line_at(&metrics, lx, ly).is_some() {
                    ui.set_cursor(CursorIcon::Pointer);
                }
            } else if self.filter.text.trim().is_empty() {
                ui.set_cursor(CursorIcon::Text);
            } else {
                // Clicking the read-only preview returns to editing.
                ui.set_cursor(CursorIcon::Pointer);
            }
        }

        self.last_rect = resp.rect();

        if let Some(notice) = &self.notice {
            let elapsed = notice.shown_at.elapsed();
            let duration = notice.duration();
            if elapsed < duration {
                ui.request_repaint_after(duration - elapsed);
            } else {
                self.notice = None;
                ui.request_repaint();
            }
        }
        if changed {
            ui.request_repaint();
        }
    }
}

impl Plugin for JsonPlugin {
    const ID: &'static str = "kite.json";
    const NAME: &'static str = "JSON 编辑器";
    const KEYWORD: &'static str = "json";
    const DESCRIPTION: &'static str =
        "JSON 格式化、压缩复制、去注释、XML / TypeScript 转换与路径过滤";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUTHOR: &'static str = "Kite";
    const ICON: &'static str = "Braces";
    const ACCENT: u32 = 0xF59E0B;
    const HOMEPAGE: &'static str = "https://github.com/kite-official/kite-ext-json";
    fn new(_host: &HostApi) -> Self {
        Self::fresh()
    }

    fn ui(&mut self, ui: &mut Ui<'_>, ctx: &mut PluginCtx<'_>) {
        self.sync_query(ctx.query(), ui);
        use cpui::IconName;
        let compact = ui.available_width() < 530.;
        panel::workspace(ui, 0x985413, 0xF6BB6A, |ui| {
            if !self.find.open {
                let filtering = !self.filter.text.trim().is_empty();
                ui.row().w_fill().items_center().gap(8).children(|ui| {
                    if filtering {
                        panel::label(ui, IconName::Filter, "筛选预览");
                        ui.text("只读").muted().text_sm().w_fill();
                    } else {
                        panel::label(ui, IconName::FileJson, "文档");
                        let summary = if compact {
                            format!("{} 行", self.editor.lines.len())
                        } else {
                            format!("{} 行  ·  {} 字节", self.editor.lines.len(), self.editor.text.len())
                        };
                        ui.text(summary).text_sm().muted().w_fill();
                    }
                    if ui.button("查找").icon(IconName::Search).small().ghost().clicked() {
                        self.find.requested = true;
                    }
                    if filtering {
                        if ui.button("返回编辑").small().clicked() {
                            self.filter = FilterField::default();
                            self.focus = Focus::Editor;
                            self.want_focus = true;
                        }
                    } else if ui.button("格式化").icon(IconName::Format).small().clicked() {
                        self.run_tool(ToolAction::Format, ui);
                    }
                    if ui.button("复制").icon(IconName::Copy).small().primary().clicked() {
                        if self.filter.text.trim().is_empty() {
                            ui.copy_text(self.editor.text.clone());
                            self.set_notice("已复制文档", false);
                        } else {
                            match filter_result(&self.editor.text, &self.filter.text) {
                                Ok(text) => {
                                    ui.copy_text(text);
                                    self.set_notice("已复制筛选结果", false);
                                }
                                Err(error) => self.set_notice(error, true),
                            }
                        }
                    }
                });
            }
            self.body(ui);
        });
    }
}

export_plugin!(JsonPlugin);

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

struct Render<'a> {
    palette: Palette,
    find: &'a find::Find,
    reveal: Option<usize>,
    lines: &'a [LineInfo],
    display_rows: &'a [usize],
    folds: &'a [Option<usize>],
    collapsed: &'a HashSet<usize>,
    editable: bool,
    cursor: usize,
    selection: Option<(usize, usize)>,
    show_caret: bool,
    scroll: usize,
    filter_text: &'a str,
    filter_cursor: usize,
    filter_selection: Option<(usize, usize)>,
    filter_focused: bool,
    notice: Option<(&'a str, bool)>,
    hover_icon: Option<ToolAction>,
    pressed_icon: Option<ToolAction>,
    preedit: &'a str,
}

#[derive(Default)]
struct PaintMetrics {
    width: f32,
    height: f32,
    editor_h: f32,
    page_rows: usize,
    scroll: usize,
    display_rows: Vec<usize>,
    display_row_count: usize,
    row_x: Vec<Vec<f32>>,
    filter_x: f32,
    filter_w: f32,
    filter_xs: Vec<f32>,
    filter_visible_chars: usize,
}

fn local_pointer(rect: Rect, pointer: Option<(f32, f32)>) -> Option<(f32, f32)> {
    let (px, py) = pointer?;
    if rect.w <= 0.0 || rect.h <= 0.0 {
        return None;
    }
    Some((px - rect.x, py - rect.y))
}

fn paint_editor(p: &mut Painter<'_>, m: &Render<'_>, metrics: &mut PaintMetrics) {
    let (w, h) = p.size();
    let editor_h = (h - BAR_HEIGHT).max(0.0);
    let bar_top = editor_h;
    let page_rows = (((editor_h - PAD_TOP * 2.0) / LINE_HEIGHT).floor().max(1.0)) as usize;
    let total_rows = m.display_rows.len();
    let mut scroll = m.scroll.min(total_rows.saturating_sub(page_rows));
    if let Some(start) = m.reveal {
        let (line, _) = locate_line(m.lines, start);
        if let Ok(row) = m.display_rows.binary_search(&line)
            && !(scroll..scroll + page_rows).contains(&row)
        {
            scroll = row
                .saturating_sub(page_rows / 2)
                .min(total_rows.saturating_sub(page_rows));
        }
    }
    let code_right = (w - CODE_RIGHT_PAD).max(CODE_LEFT);
    let palette = m.palette;

    let mono = Font::mono(CODE_FONT_SIZE);
    let number_font = Font::mono(NUMBER_FONT_SIZE);
    let filter_font = Font::mono(12.0);
    let this_font = Font::ui(12.0);

    metrics.width = w;
    metrics.height = h;
    metrics.editor_h = editor_h;
    metrics.page_rows = page_rows;
    metrics.scroll = scroll;
    metrics.display_row_count = total_rows;
    metrics.display_rows.clear();
    metrics.row_x.clear();

    // Rounded panel background, then the gutter divider.
    p.rounded(Rect::new(0.0, 0.0, w, h), CARD_RADIUS, palette.editor_bg);
    p.rounded(Rect::new(0.0, 0.0, GUTTER_WIDTH, editor_h),
        [CARD_RADIUS, 0., 0., 0.], palette.bar_bg);
    p.rect(
        Rect::new(GUTTER_WIDTH, 0.0, 1.0, editor_h),
        palette.gutter_sep,
    );

    let (cursor_line, cursor_col) = locate_line(m.lines, m.cursor);
    let preedit = m.preedit.replace(['\n', '\r'], " ");
    let mut ime_caret: Option<Rect> = None;
    let visible_end = (scroll + page_rows).min(total_rows);

    for (row, &orig) in m
        .display_rows
        .iter()
        .enumerate()
        .skip(scroll)
        .take(page_rows)
    {
        let Some(line) = m.lines.get(orig) else {
            continue;
        };
        let y = PAD_TOP + (row - scroll) as f32 * LINE_HEIGHT;
        let code_text_y = y + CODE_TEXT_DY;
        let mut xs = x_positions(&line.text, |prefix| p.measure(mono, prefix));
        let line_end = line.start + line.text.len();
        let max_rel = (code_right - CODE_LEFT).max(0.0);
        let hits = &m.find.hits;
        // Pan just the active line when the match would be clipped on the right.
        if let Some(&hit) = hits.get(m.find.current)
            && (line.start..line_end).contains(&hit)
        {
            let start = char_index_from_byte(&line.text, hit - line.start);
            let end = char_index_from_byte(&line.text, hit - line.start + m.find.query.len());
            if xs[end] > max_rel {
                let shift = (xs[end] - max_rel + 12.0).min(xs[start]);
                for x in &mut xs {
                    *x -= shift;
                }
            }
        }
        metrics.row_x.push(xs.clone());
        metrics.display_rows.push(orig);

        let active_line = (m.show_caret && orig == cursor_line)
            || hits
                .get(m.find.current)
                .is_some_and(|hit| (line.start..line_end).contains(hit));

        if active_line {
            p.rect(Rect::new(1., y, w - 2., LINE_HEIGHT), palette.accent.alpha(0.08));
            p.rect(Rect::new(1., y, 2., LINE_HEIGHT), palette.accent);
        }
        // Line number: right-aligned in the old 30px box at x = 4.
        let label = (orig + 1).to_string();
        let label_width = p.measure(number_font, &label);
        p.text(
            number_font,
            (4.0 + 30.0 - label_width, y + NUMBER_TEXT_DY),
            &label,
            if active_line {
                palette.gutter_active
            } else {
                palette.gutter
            },
        );

        // Fold chevron (expanded: down, collapsed: right).
        if m.editable && matches!(m.folds.get(orig), Some(Some(_))) {
            let collapsed = m.collapsed.contains(&orig);
            let cx = 49.0;
            let cy = y + LINE_HEIGHT / 2.0;
            if collapsed {
                p.line((cx - 1.6, cy - 3.2), (cx + 1.7, cy), 1.3, palette.fold);
                p.line((cx + 1.7, cy), (cx - 1.6, cy + 3.2), 1.3, palette.fold);
            } else {
                p.line((cx - 3.2, cy - 1.5), (cx, cy + 1.7), 1.3, palette.fold);
                p.line((cx, cy + 1.7), (cx + 3.2, cy - 1.5), 1.3, palette.fold);
            }
        }

        // Hits are sorted byte offsets. Visit only those on this visible line.
        let first = hits.partition_point(|&hit| hit < line.start);
        for (index, &hit) in hits
            .iter()
            .enumerate()
            .skip(first)
            .take_while(|&(_, &hit)| hit < line_end)
        {
            let start = char_index_from_byte(&line.text, hit - line.start);
            let end = char_index_from_byte(&line.text, hit - line.start + m.find.query.len());
            let x0 = xs[start].clamp(0.0, max_rel);
            let x1 = xs[end].clamp(0.0, max_rel);
            if x1 > x0 {
                let current = index == m.find.current;
                let tint = Color::hex(AMBER).alpha(if current { 0.52 } else { 0.19 });
                p.rect(Rect::new(CODE_LEFT + x0, y, x1 - x0, LINE_HEIGHT), tint);
                if current {
                    p.rect(
                        Rect::new(CODE_LEFT + x0, y + LINE_HEIGHT - 2.0, x1 - x0, 2.0),
                        palette.accent,
                    );
                }
            }
        }

        // Selection under the text.
        if m.editable
            && let Some(selection) = m.selection
            && let Some((local_start, local_end, covers_newline)) =
                line_selection_span(line, selection)
        {
            let start_char = char_index_from_byte(&line.text, local_start);
            let end_char = char_index_from_byte(&line.text, local_end);
            let mut x0 = CODE_LEFT + xs.get(start_char).copied().unwrap_or(0.0);
            let mut x1 = CODE_LEFT + xs.get(end_char).copied().unwrap_or(0.0);
            if covers_newline && local_end == line.text.len() {
                x1 = x1.max(x0 + 6.0);
            }
            x0 = x0.clamp(CODE_LEFT, code_right);
            x1 = x1.clamp(CODE_LEFT, code_right);
            if x1 > x0 {
                p.rect(Rect::new(x0, y, x1 - x0, LINE_HEIGHT), palette.selection);
            }
        }

        // Syntax-coloured tokens, clipped to the right edge of the panel.
        let first_visible = xs.partition_point(|&x| x < 0.0);
        for token in &line.tokens {
            let c0 = char_index_from_byte(&line.text, token.start).max(first_visible);
            let c1 = char_index_from_byte(&line.text, token.end);
            let x0 = xs.get(c0).copied().unwrap_or(max_rel);
            if x0 >= max_rel {
                continue;
            }
            let mut draw_end = c1;
            while draw_end > c0 && xs.get(draw_end).copied().unwrap_or(max_rel) > max_rel {
                draw_end -= 1;
            }
            if draw_end <= c0 {
                continue;
            }
            let end_byte = byte_from_char_index(&line.text, draw_end);
            let start_byte = byte_from_char_index(&line.text, c0);
            if end_byte > start_byte {
                p.text(
                    mono,
                    (CODE_LEFT + x0, code_text_y),
                    &line.text[start_byte..end_byte],
                    palette.token(token.kind),
                );
            }
        }

        // Caret, IME preedit and candidate position on the active line.
        if m.show_caret && orig == cursor_line {
            let cursor_char = char_index_from_byte(&line.text, cursor_col);
            let cx = CODE_LEFT + xs.get(cursor_char).copied().unwrap_or(0.0);
            let caret_draw_x = cx.min((code_right - 1.5).max(CODE_LEFT));
            if cx <= code_right - 1.5 {
                p.rect(
                    Rect::new(cx, y + 2.5, 1.5, LINE_HEIGHT - 5.0),
                    palette.accent,
                );
            }
            ime_caret = Some(Rect::new(caret_draw_x, y + 2.5, 1.5, LINE_HEIGHT - 5.0));
            if !preedit.is_empty() && cx < code_right {
                let avail = (code_right - cx - 1.0).max(0.0);
                let shown = fitted_prefix(p, mono, &preedit, avail);
                if !shown.is_empty() {
                    let px = cx + 1.0;
                    let pw = p.measure(mono, shown);
                    p.text(mono, (px, code_text_y), shown, palette.text);
                    p.line(
                        (px, code_text_y + 15.0),
                        (px + pw, code_text_y + 15.0),
                        1.0,
                        palette.accent,
                    );
                    ime_caret = Some(Rect::new(px + pw, y + 2.5, 1.5, LINE_HEIGHT - 5.0));
                }
            }
        }
    }
    // If the caret row is not visible (e.g. a read-only preview), still keep a
    // sane metrics row count for pointer hit-testing.
    metrics
        .display_rows
        .truncate(visible_end.saturating_sub(scroll));

    // ---- Bottom bar ----------------------------------------------------------
    p.rounded(
        Rect::new(0.0, bar_top, w, BAR_HEIGHT),
        [0.0, 0.0, CARD_RADIUS, CARD_RADIUS],
        palette.bar_bg,
    );
    p.rect(Rect::new(0., bar_top, w, 1.), palette.gutter_sep);
    // `this` label.
    let this_w = p.measure(this_font, "this");
    p.text(
        this_font,
        ((THIS_WIDTH - this_w) / 2.0, bar_top + 9.0),
        "this",
        palette.this_text,
    );

    let toolbar_x = toolbar_left(w);
    let filter_x = THIS_WIDTH;
    let filter_w = (toolbar_x - filter_x).max(0.0);
    let filter_text_x = filter_x + 8.0;
    let filter_text_y = bar_top + 11.0;
    let avail = (filter_w - 16.0).max(0.0);
    if filter_w > 0.0 {
        p.rounded(
            Rect::new(filter_x, bar_top + 4., filter_w, BAR_HEIGHT - 8.),
            6.,
            if m.filter_focused { palette.accent } else { palette.gutter_sep },
        );
        p.rounded(
            Rect::new(filter_x + 1., bar_top + 5., (filter_w - 2.).max(0.), BAR_HEIGHT - 10.),
            5.,
            palette.filter_bg,
        );
    }

    let filter_xs = x_positions(m.filter_text, |prefix| p.measure(filter_font, prefix));
    let visible_filter_chars = filter_xs
        .iter()
        .rposition(|&x| x <= avail + 0.01)
        .unwrap_or(0);
    if m.filter_focused
        && let Some(selection) = m.filter_selection
    {
        let c0 = char_index_from_byte(m.filter_text, selection.0).min(visible_filter_chars);
        let c1 = char_index_from_byte(m.filter_text, selection.1).min(visible_filter_chars);
        if c1 > c0 {
            let x0 = filter_text_x + filter_xs.get(c0).copied().unwrap_or(0.0);
            let x1 = filter_text_x + filter_xs.get(c1).copied().unwrap_or(0.0);
            p.rect(
                Rect::new(x0, bar_top + 10.0, x1 - x0, 18.0),
                palette.selection,
            );
        }
    }
    if m.filter_text.is_empty() {
        if !m.filter_focused {
            let placeholder = fit_text_with_ellipsis(p, filter_font, FILTER_PLACEHOLDER, avail);
            p.text(
                filter_font,
                (filter_text_x, filter_text_y),
                placeholder,
                palette.placeholder,
            );
        }
    } else {
        let end_byte = byte_from_char_index(m.filter_text, visible_filter_chars);
        p.text(
            filter_font,
            (filter_text_x, filter_text_y),
            &m.filter_text[..end_byte],
            palette.filter_text,
        );
    }
    if m.filter_focused {
        let cursor_char = char_index_from_byte(m.filter_text, m.filter_cursor);
        let visible_cursor = cursor_char.min(visible_filter_chars);
        let cx = (filter_text_x + filter_xs.get(visible_cursor).copied().unwrap_or(0.0))
            .min((filter_x + filter_w - 2.0).max(filter_text_x));
        if !preedit.is_empty() && filter_w > 16.0 {
            let shown = fitted_prefix(
                p,
                filter_font,
                &preedit,
                (filter_x + filter_w - 2.0 - cx - 1.0).max(0.0),
            );
            if !shown.is_empty() {
                let pw = p.measure(filter_font, shown);
                p.text(
                    filter_font,
                    (cx + 1.0, filter_text_y),
                    shown,
                    palette.filter_text,
                );
                p.line(
                    (cx + 1.0, bar_top + 28.0),
                    (cx + 1.0 + pw, bar_top + 28.0),
                    1.0,
                    palette.accent,
                );
                ime_caret = Some(Rect::new(cx + 1.0 + pw, bar_top + 12.0, 1.2, 14.0));
            }
        } else {
            p.rect(
                Rect::new(cx, bar_top + 12.0, 1.2, 14.0),
                palette.filter_text,
            );
            ime_caret = Some(Rect::new(cx, bar_top + 12.0, 1.2, 14.0));
        }
    }

    // Toolbar buttons.
    for (index, action) in TOOL_ACTIONS.iter().enumerate() {
        let bx = icon_button_left(index, w);
        let button_rect = Rect::new(bx + 3., bar_top + 4., ICON_BUTTON_WIDTH - 6., ICON_BUTTON_HEIGHT - 8.);
        let (bg, is_custom) = if m.pressed_icon == Some(*action) {
            (palette.icon_active, true)
        } else if m.hover_icon == Some(*action) {
            (palette.icon_hover, true)
        } else {
            (palette.bar_bg, false)
        };
        if is_custom {
            p.rounded(button_rect, 6., bg);
        }
        if index == 4 {
            let sx = bx - SEPARATOR_WIDTH;
            p.rect(
                Rect::new(sx, bar_top + 7.0, SEPARATOR_WIDTH, 24.0),
                palette.separator,
            );
        }
        let ox = bx + (ICON_BUTTON_WIDTH - ICON_SIZE) / 2.0;
        let oy = bar_top + (ICON_BUTTON_HEIGHT - ICON_SIZE) / 2.0;
        draw_icon(p, *action, ox, oy, palette.icon, bg);
    }

    // ---- Toast above the bottom bar, bottom-right ----------------------------
    if let Some((message, is_error)) = m.notice {
        let font = Font::ui(12.5);
        let max_box_w = (w - 16.0).max(32.0);
        let text = fit_text_with_ellipsis(p, font, message, (max_box_w - 22.0).max(8.0));
        let text_w = p.measure(font, &text);
        let box_w = (text_w + 22.0).ceil().min(max_box_w);
        let box_h = TOAST_HEIGHT;
        let x = (w - 12.0 - box_w).max(8.0);
        let y = (bar_top - 10.0 - box_h).max(4.0);
        let border = if is_error {
            palette.danger.alpha(0.4)
        } else {
            palette.success.alpha(0.4)
        };
        let ink = if is_error {
            palette.danger
        } else {
            palette.success
        };
        p.rounded(Rect::new(x, y, box_w, box_h), 8., border);
        p.rounded(
            Rect::new(x + 1.0, y + 1.0, (box_w - 2.0).max(0.0), box_h - 2.0),
            7.,
            palette.toast_bg,
        );
        p.text(font, (x + 11.0, y + 7.5), &text, ink);
    }

    // Thin border around the whole card (like the old host panel).
    if w > 2.0 && h > 2.0 {
        let border = rounded_rect_path(
            Rect::new(0.5, 0.5, w - 1.0, h - 1.0),
            (CARD_RADIUS - 0.5).max(0.0),
        );
        p.stroke_path(
            &border,
            StrokeStyle::new(1.0).join(LineJoin::Round),
            palette.border,
        );
    }

    metrics.filter_x = filter_x;
    metrics.filter_w = filter_w;
    metrics.filter_xs = filter_xs;
    metrics.filter_visible_chars = visible_filter_chars;

    if let Some(rect) = ime_caret {
        p.ime_caret(rect);
    }
}

fn fitted_prefix<'a>(p: &Painter<'_>, font: Font, text: &'a str, max_width: f32) -> &'a str {
    if max_width <= 0.0 {
        return "";
    }
    let mut end = 0usize;
    for (index, ch) in text.char_indices() {
        let next = index + ch.len_utf8();
        if p.measure(font, &text[..next]) > max_width {
            break;
        }
        end = next;
    }
    &text[..end]
}

fn fit_text_with_ellipsis(p: &Painter<'_>, font: Font, text: &str, max_width: f32) -> String {
    if p.measure(font, text) <= max_width {
        return text.to_string();
    }
    let ellipsis = "…";
    let ellipsis_w = p.measure(font, ellipsis);
    if max_width <= ellipsis_w {
        return ellipsis.to_string();
    }
    let mut out = String::new();
    for ch in text.chars() {
        let mut trial = out.clone();
        trial.push(ch);
        if p.measure(font, &trial) + ellipsis_w > max_width {
            break;
        }
        out = trial;
    }
    out.push('…');
    out
}

fn rounded_rect_path(rect: Rect, radius: f32) -> Path {
    let (x0, y0) = (rect.x, rect.y);
    let (x1, y1) = (rect.x + rect.w, rect.y + rect.h);
    let r = radius.min(rect.w / 2.0).min(rect.h / 2.0).max(0.0);
    let mut path = Path::new();
    path.move_to(x0 + r, y0);
    path.line_to(x1 - r, y0);
    path.quad_to(x1, y0, x1, y0 + r);
    path.line_to(x1, y1 - r);
    path.quad_to(x1, y1, x1 - r, y1);
    path.line_to(x0 + r, y1);
    path.quad_to(x0, y1, x0, y1 - r);
    path.line_to(x0, y0 + r);
    path.quad_to(x0, y0, x0 + r, y0);
    path.close();
    path
}

// ---------------------------------------------------------------------------
// Old vector icons, reproduced with CPUI strokes and fills
// ---------------------------------------------------------------------------

fn icon_pt(ox: f32, oy: f32, x: f32, y: f32) -> (f32, f32) {
    (
        ox + 10.0 + (x - 10.0) * ICON_SCALE,
        oy + 10.0 + (y - 10.0) * ICON_SCALE,
    )
}

fn path_move(path: &mut Path, ox: f32, oy: f32, x: f32, y: f32) {
    let (px, py) = icon_pt(ox, oy, x, y);
    path.move_to(px, py);
}

fn path_line(path: &mut Path, ox: f32, oy: f32, x: f32, y: f32) {
    let (px, py) = icon_pt(ox, oy, x, y);
    path.line_to(px, py);
}

fn path_quad(path: &mut Path, ox: f32, oy: f32, cx: f32, cy: f32, x: f32, y: f32) {
    let (pcx, pcy) = icon_pt(ox, oy, cx, cy);
    let (px, py) = icon_pt(ox, oy, x, y);
    path.quad_to(pcx, pcy, px, py);
}

fn rounded_subpath(path: &mut Path, ox: f32, oy: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) {
    path_move(path, ox, oy, x0 + r, y0);
    path_line(path, ox, oy, x1 - r, y0);
    path_quad(path, ox, oy, x1, y0, x1, y0 + r);
    path_line(path, ox, oy, x1, y1 - r);
    path_quad(path, ox, oy, x1, y1, x1 - r, y1);
    path_line(path, ox, oy, x0 + r, y1);
    path_quad(path, ox, oy, x0, y1, x0, y1 - r);
    path_line(path, ox, oy, x0, y0 + r);
    path_quad(path, ox, oy, x0, y0, x0 + r, y0);
}

fn draw_icon(p: &mut Painter<'_>, action: ToolAction, ox: f32, oy: f32, color: Color, bg: Color) {
    let stroke = |width: f32| {
        StrokeStyle::new(width)
            .cap(LineCap::Round)
            .join(LineJoin::Round)
    };
    match action {
        ToolAction::Format => {
            // `{}` — two curled braces.
            let mut path = Path::new();
            path_move(&mut path, ox, oy, 8.2, 2.6);
            path_line(&mut path, ox, oy, 7.2, 2.6);
            path_quad(&mut path, ox, oy, 6.0, 2.6, 6.0, 3.8);
            path_line(&mut path, ox, oy, 6.0, 7.1);
            path_quad(&mut path, ox, oy, 6.0, 9.3, 4.5, 10.0);
            path_quad(&mut path, ox, oy, 6.0, 10.7, 6.0, 12.9);
            path_line(&mut path, ox, oy, 6.0, 16.2);
            path_quad(&mut path, ox, oy, 6.0, 17.4, 7.2, 17.4);
            path_line(&mut path, ox, oy, 8.2, 17.4);

            path_move(&mut path, ox, oy, 11.8, 2.6);
            path_line(&mut path, ox, oy, 12.8, 2.6);
            path_quad(&mut path, ox, oy, 14.0, 2.6, 14.0, 3.8);
            path_line(&mut path, ox, oy, 14.0, 7.1);
            path_quad(&mut path, ox, oy, 14.0, 9.3, 15.5, 10.0);
            path_quad(&mut path, ox, oy, 14.0, 10.7, 14.0, 12.9);
            path_line(&mut path, ox, oy, 14.0, 16.2);
            path_quad(&mut path, ox, oy, 14.0, 17.4, 12.8, 17.4);
            path_line(&mut path, ox, oy, 11.8, 17.4);
            p.stroke_path(&path, stroke(1.9), color);
        }
        ToolAction::CollapseAll => {
            // Old `IconKind::Fold`: two chevrons pointing toward each other.
            let mut path = Path::new();
            path_move(&mut path, ox, oy, 4.8, 5.0);
            path_line(&mut path, ox, oy, 10.0, 8.9);
            path_line(&mut path, ox, oy, 15.2, 5.0);
            path_move(&mut path, ox, oy, 4.8, 15.0);
            path_line(&mut path, ox, oy, 10.0, 11.1);
            path_line(&mut path, ox, oy, 15.2, 15.0);
            p.stroke_path(&path, stroke(2.0), color);
        }
        ToolAction::ExpandAll => {
            // Old `IconKind::Unfold`: two chevrons pointing away from each other.
            let mut path = Path::new();
            path_move(&mut path, ox, oy, 5.2, 6.4);
            path_line(&mut path, ox, oy, 10.0, 2.6);
            path_line(&mut path, ox, oy, 14.8, 6.4);
            path_move(&mut path, ox, oy, 5.2, 13.6);
            path_line(&mut path, ox, oy, 10.0, 17.4);
            path_line(&mut path, ox, oy, 14.8, 13.6);
            p.stroke_path(&path, stroke(2.0), color);
        }
        ToolAction::StripComments => {
            // Old `IconKind::Comment`: rounded note, two text lines and a slash.
            let mut path = Path::new();
            rounded_subpath(&mut path, ox, oy, 3.0, 4.0, 16.8, 14.6, 1.8);
            path_move(&mut path, ox, oy, 6.6, 8.3);
            path_line(&mut path, ox, oy, 13.2, 8.3);
            path_move(&mut path, ox, oy, 6.6, 11.0);
            path_line(&mut path, ox, oy, 11.2, 11.0);
            path_move(&mut path, ox, oy, 3.6, 3.0);
            path_line(&mut path, ox, oy, 16.6, 17.0);
            p.stroke_path(&path, stroke(1.8), color);
        }
        ToolAction::MinifyCopy => {
            // Old `IconKind::Compress`: arrows squeezing two centre lines.
            let mut path = Path::new();
            path_move(&mut path, ox, oy, 10.0, 2.8);
            path_line(&mut path, ox, oy, 10.0, 6.6);
            path_move(&mut path, ox, oy, 7.8, 4.5);
            path_line(&mut path, ox, oy, 10.0, 6.8);
            path_line(&mut path, ox, oy, 12.2, 4.5);
            path_move(&mut path, ox, oy, 4.6, 9.4);
            path_line(&mut path, ox, oy, 15.4, 9.4);
            path_move(&mut path, ox, oy, 4.6, 11.4);
            path_line(&mut path, ox, oy, 15.4, 11.4);
            path_move(&mut path, ox, oy, 10.0, 17.2);
            path_line(&mut path, ox, oy, 10.0, 13.4);
            path_move(&mut path, ox, oy, 7.8, 15.5);
            path_line(&mut path, ox, oy, 10.0, 13.2);
            path_line(&mut path, ox, oy, 12.2, 15.5);
            p.stroke_path(&path, stroke(1.8), color);
        }
        ToolAction::MinifyQuoteCopy => {
            // Old toolbar used the bold text glyph `”` at 25px.
            let font = Font::ui(25.0).bold();
            let glyph = "\u{201D}";
            let gw = p.measure(font, glyph);
            p.text(font, (ox + 10.0 - gw / 2.0, oy - 1.0), glyph, color);
        }
        ToolAction::XmlCopy => {
            let mut path = Path::new();
            path_move(&mut path, ox, oy, 7.6, 4.9);
            path_line(&mut path, ox, oy, 2.7, 10.0);
            path_line(&mut path, ox, oy, 7.6, 15.1);
            path_move(&mut path, ox, oy, 12.4, 4.9);
            path_line(&mut path, ox, oy, 17.3, 10.0);
            path_line(&mut path, ox, oy, 12.4, 15.1);
            p.stroke_path(&path, stroke(2.0), color);
        }
        ToolAction::TsCopy => {
            // Old `IconKind::Document`: a filled page with two bg-coloured lines.
            let mut page = Path::new();
            path_move(&mut page, ox, oy, 4.6, 2.4);
            path_line(&mut page, ox, oy, 11.9, 2.4);
            path_line(&mut page, ox, oy, 15.6, 6.1);
            path_line(&mut page, ox, oy, 15.6, 17.6);
            path_line(&mut page, ox, oy, 4.6, 17.6);
            page.close();
            p.fill_path(&page, FillRule::NonZero, color);

            for (x0, y0, x1, y1) in [(7.0, 9.0, 13.6, 10.8), (7.0, 12.3, 11.6, 14.1)] {
                let (ax, ay) = icon_pt(ox, oy, x0, y0);
                let (bx, by) = icon_pt(ox, oy, x1, y1);
                p.rect(Rect::new(ax, ay, bx - ax, by - ay), bg);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Tests (pure UI-independent helpers; editor tests live in editor.rs,
// JSON logic tests live in json_core.rs)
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
        assert!(
            message.starts_with("剪贴板内容不是合法 JSON："),
            "{message}"
        );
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
        let preview = filter_result(
            root,
            ".items.filter(x => x.active == true).map(x => x.name)",
        )
        .unwrap();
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
        let features = eval_filter(&value, ".features.map(x => x)").unwrap();
        assert_eq!(
            format_minified(&features),
            r#"["search","extensions","detached-window"]"#
        );
        assert!(looks_like_json(SAMPLE_JSON));
        assert!(looks_like_query("a=1&b=2"));
        assert!(!looks_like_query("{\"a\":1}"));
    }

    #[test]
    fn toolbar_layout_and_hit_testing_match_the_old_order() {
        assert_eq!(TOOL_ACTIONS.len(), 8);
        let (w, h) = (732.0, 558.0);
        let bar_top = h - BAR_HEIGHT;
        for (index, action) in TOOL_ACTIONS.iter().enumerate() {
            let left = icon_button_left(index, w);
            assert_eq!(
                icon_at(left + ICON_BUTTON_WIDTH / 2.0, bar_top + 19.0, w, h),
                Some(*action)
            );
            assert_eq!(icon_at(left, bar_top + 19.0, w, h), Some(*action));
            assert_eq!(
                icon_at(left + ICON_BUTTON_WIDTH - 0.01, bar_top + 19.0, w, h),
                Some(*action)
            );
        }
        // The 1px separator is not a button, and neither is the filter area.
        let sep_x = icon_button_left(4, w) - SEPARATOR_WIDTH / 2.0;
        assert_eq!(icon_at(sep_x, bar_top + 19.0, w, h), None);
        assert_eq!(icon_at(THIS_WIDTH + 10.0, bar_top + 19.0, w, h), None);
        assert_eq!(icon_at(10.0, 10.0, w, h), None);
        // Rightmost icon ends exactly at the right edge.
        let last = icon_button_left(7, w);
        assert!((last + ICON_BUTTON_WIDTH - w).abs() < 0.001);
        assert!(icon_button_left(0, w) < icon_button_left(3, w));
        assert!(icon_button_left(4, w) > icon_button_left(3, w));
    }

    // Offscreen interaction harness. It drives the same `body` used by the
    // plugin through CPUI's test input, and writes BMPs only when the optional
    // `KITE_JSON_SHOT_DIR` environment variable is set (used for visual review).
    struct Harness {
        plugin: JsonPlugin,
        ready: bool,
        initial: Option<String>,
    }

    impl cpui::App for Harness {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            if !self.ready {
                self.ready = true;
                self.plugin.editor.reset(
                    self.initial
                        .take()
                        .unwrap_or_else(|| SAMPLE_JSON.to_string()),
                    0,
                );
                self.plugin.focus = Focus::Editor;
                self.plugin.want_focus = true;
                self.plugin.pristine = true;
            }
            ui.column().fill().children(|ui| self.plugin.body(ui));
        }
    }

    fn save_bmp(dir: &std::path::Path, name: &str, snapshot: &cpui::Snapshot) {
        use std::io::{BufWriter, Write as _};
        let path = dir.join(name);
        let (width, height, pixels) = (snapshot.width, snapshot.height, &snapshot.pixels);
        let row_bytes = (width * 3 + 3) & !3;
        let pixel_bytes = row_bytes * height;
        let mut w = BufWriter::new(std::fs::File::create(&path).expect("create bmp"));
        w.write_all(b"BM").unwrap();
        w.write_all(&(54 + pixel_bytes).to_le_bytes()).unwrap();
        w.write_all(&0u32.to_le_bytes()).unwrap();
        w.write_all(&54u32.to_le_bytes()).unwrap();
        w.write_all(&40u32.to_le_bytes()).unwrap();
        w.write_all(&(width as i32).to_le_bytes()).unwrap();
        w.write_all(&(height as i32).to_le_bytes()).unwrap();
        w.write_all(&1u16.to_le_bytes()).unwrap();
        w.write_all(&24u16.to_le_bytes()).unwrap();
        w.write_all(&0u32.to_le_bytes()).unwrap();
        w.write_all(&pixel_bytes.to_le_bytes()).unwrap();
        w.write_all(&2835i32.to_le_bytes()).unwrap();
        w.write_all(&2835i32.to_le_bytes()).unwrap();
        w.write_all(&0u32.to_le_bytes()).unwrap();
        w.write_all(&0u32.to_le_bytes()).unwrap();
        let mut row = vec![0u8; row_bytes as usize];
        for y in (0..height).rev() {
            row.fill(0);
            let line = &pixels[(y * width) as usize..((y + 1) * width) as usize];
            for (x, &px) in line.iter().enumerate() {
                row[x * 3] = (px & 0xff) as u8;
                row[x * 3 + 1] = ((px >> 8) & 0xff) as u8;
                row[x * 3 + 2] = ((px >> 16) & 0xff) as u8;
            }
            w.write_all(&row).unwrap();
        }
        w.flush().unwrap();
        println!("wrote {}", path.display());
    }

    fn click(
        ctx: &mut cpui::Context,
        target: &mut cpui::Offscreen,
        app: &mut Harness,
        x: f32,
        y: f32,
    ) {
        ctx.input.pointer = Some((x, y));
        ctx.frame(target, app);
        ctx.input.pressed = true;
        ctx.input.down = true;
        ctx.frame(target, app);
        ctx.input.pressed = false;
        ctx.input.released = true;
        ctx.input.down = false;
        ctx.frame(target, app);
        ctx.frame(target, app);
    }

    #[test]
    fn find_navigates_folded_unicode_without_editing_the_document() {
        use cpui::Shortcut;
        let document = format!(
            "{{\n  \"items\": [\n{}\n  ],\n  \"other\": [\n    0\n  ]\n}}",
            (0..24)
                .map(|i| format!("    {{\"deptName\": \"车间{i}\"}}"))
                .collect::<Vec<_>>()
                .join(",\n")
        );
        let mut target = cpui::Offscreen::new(732., 360., 1.).unwrap();
        let mut ctx = cpui::Context::new(cpui::Theme::light());
        let mut app = Harness {
            plugin: JsonPlugin::fresh(),
            ready: false,
            initial: Some(document.clone()),
        };
        for _ in 0..3 {
            ctx.frame(&mut target, &mut app);
        }
        app.plugin.editor.toggle_fold(1);
        app.plugin.editor.toggle_fold(27);
        ctx.input.push_shortcut(Shortcut::new('f').ctrl());
        ctx.frame(&mut target, &mut app);
        assert!(app.plugin.find.open);
        ctx.input.text.push_str("DEPTname");
        ctx.frame(&mut target, &mut app);
        assert_eq!(app.plugin.find.hits.len(), 24);
        assert_eq!(app.plugin.editor.selected_text(), Some("deptName"));
        assert!(!app.plugin.editor.collapsed.contains(&1));
        assert!(app.plugin.editor.collapsed.contains(&27));
        ctx.input.shift = true;
        ctx.input.push_key(Key::Enter);
        ctx.frame(&mut target, &mut app);
        assert_eq!(app.plugin.find.current, 23);
        assert!(app.plugin.editor.scroll > 0);
        ctx.input.shift = false;
        ctx.input.push_key(Key::Enter);
        ctx.frame(&mut target, &mut app);
        assert_eq!(app.plugin.find.current, 0);
        ctx.frame(&mut target, &mut app);
        if let Some(dir) = std::env::var_os("KITE_JSON_SHOT_DIR") {
            save_bmp(std::path::Path::new(&dir), "h-find.bmp", &target.snapshot());
        }
        click(&mut ctx, &mut target, &mut app, 644., 20.);
        assert_eq!(app.plugin.find.current, 1);
        click(&mut ctx, &mut target, &mut app, 590., 20.);
        assert_eq!(app.plugin.find.current, 0);
        ctx.input.push_shortcut(Shortcut::command('f'));
        ctx.frame(&mut target, &mut app);
        ctx.input.text.push_str("车间23");
        ctx.frame(&mut target, &mut app);
        assert_eq!(app.plugin.find.hits.len(), 1);
        assert_eq!(app.plugin.editor.selected_text(), Some("车间23"));
        ctx.input.push_key(Key::Escape);
        ctx.frame(&mut target, &mut app);
        assert!(!app.plugin.find.open);
        assert_eq!(app.plugin.editor.text, document);
        assert!(!app.plugin.editor.can_undo());

        // The selected single-line text seeds a new search.
        ctx.input.push_shortcut(Shortcut::command('f'));
        ctx.frame(&mut target, &mut app);
        assert_eq!(app.plugin.find.query, "车间23");
        ctx.input.text.push_str("未找到");
        ctx.frame(&mut target, &mut app);
        assert!(app.plugin.find.hits.is_empty());
        ctx.input.push_key(Key::Enter);
        ctx.frame(&mut target, &mut app);
        assert_eq!(app.plugin.editor.text, document);
        click(&mut ctx, &mut target, &mut app, 699., 20.);
        assert!(!app.plugin.find.open);
    }

    #[test]
    fn find_in_filter_preview_keeps_the_expression_and_source() {
        let mut target = cpui::Offscreen::new(480., 280., 1.).unwrap();
        let mut ctx = cpui::Context::new(cpui::Theme::dark());
        let mut app = Harness {
            plugin: JsonPlugin::fresh(),
            ready: false,
            initial: None,
        };
        for _ in 0..3 {
            ctx.frame(&mut target, &mut app);
        }
        click(&mut ctx, &mut target, &mut app, 80., 260.);
        ctx.input.text.push_str(".features");
        ctx.frame(&mut target, &mut app);
        ctx.input.push_shortcut(cpui::Shortcut::command('f'));
        ctx.frame(&mut target, &mut app);
        ctx.input.text.push_str("search");
        ctx.frame(&mut target, &mut app);
        assert_eq!(app.plugin.find.hits, vec![5]);
        ctx.input.push_key(Key::Escape);
        ctx.frame(&mut target, &mut app);
        assert_eq!(app.plugin.focus, Focus::Filter);
        assert_eq!(app.plugin.filter.text, ".features");
        assert_eq!(app.plugin.editor.text, SAMPLE_JSON);
        assert_eq!(app.plugin.editor.cursor, 0);
    }

    #[test]
    fn double_click_selects_keys_string_contents_and_unquoted_values() {
        let mut target = cpui::Offscreen::new(920.0, 240.0, 1.0).unwrap();
        let mut ctx = cpui::Context::new(cpui::Theme::light());
        let text = r#"{"features":["detached-window","0.3.4","中文 \"值\"",null,true,false,0,-12.5e+3,""]}"#;
        let mut app = Harness {
            plugin: JsonPlugin::fresh(),
            ready: false,
            initial: Some(text.into()),
        };
        for _ in 0..3 {
            ctx.frame(&mut target, &mut app);
        }
        for (hit, expected) in [
            ("-", Some("detached-window")),
            (".3", Some("0.3.4")),
            ("值", Some(r#"中文 \"值\""#)),
            ("ull", Some("null")),
            ("rue", Some("true")),
            ("alse", Some("false")),
            ("0,-", Some("0")),
            ("+3", Some("-12.5e+3")),
            (",true", None),
            (":", None),
            ("\"\"]", None),
            ("tures", Some("features")),
        ] {
            let col = text[..text.find(hit).unwrap()].chars().count();
            let xs = &app.plugin.first_row_x;
            let x = CODE_LEFT + (xs[col] + xs[col + 1]) * 0.5;
            let y = PAD_TOP + LINE_HEIGHT * 0.5;
            click(&mut ctx, &mut target, &mut app, x, y);
            assert_eq!(app.plugin.editor.selection(), None);
            click(&mut ctx, &mut target, &mut app, x, y);
            assert_eq!(app.plugin.editor.selected_text(), expected, "hit: {hit}");
            if hit == "\"\"]" {
                assert_eq!(app.plugin.editor.cursor, text.find(hit).unwrap() + 1);
            }
        }
        ctx.input.text.push_str("功能");
        ctx.frame(&mut target, &mut app);
        assert_eq!(app.plugin.editor.text, text.replace("features", "功能"));
    }

    #[test]
    fn cut_shortcuts_copy_one_line_and_leave_find_and_filter_input_alone() {
        use cpui::Shortcut;
        let mut target = cpui::Offscreen::new(732., 360., 1.).unwrap();
        let mut ctx = cpui::Context::new(cpui::Theme::light());
        let mut app = Harness {
            plugin: JsonPlugin::fresh(),
            ready: false,
            initial: None,
        };
        for _ in 0..3 {
            ctx.frame(&mut target, &mut app);
        }
        app.plugin.editor.cursor = SAMPLE_JSON.find("kite").unwrap();
        for shortcut in [Shortcut::new('x').ctrl(), Shortcut::command('x')] {
            ctx.input.push_shortcut(shortcut);
            let out = ctx.frame(&mut target, &mut app);
            assert_eq!(out.clipboard.as_deref(), Some("  \"name\": \"kite\",\n"));
            assert!(!app.plugin.editor.text.contains("name"));
            ctx.input.push_shortcut(Shortcut::command('z'));
            ctx.frame(&mut target, &mut app);
            assert_eq!(app.plugin.editor.text, SAMPLE_JSON);
        }
        ctx.input.push_shortcut(Shortcut::command('f'));
        ctx.frame(&mut target, &mut app);
        ctx.input.push_shortcut(Shortcut::command('x'));
        ctx.frame(&mut target, &mut app);
        assert_eq!(app.plugin.editor.text, SAMPLE_JSON);
        ctx.input.push_key(Key::Escape);
        ctx.frame(&mut target, &mut app);
        click(&mut ctx, &mut target, &mut app, 90., 340.);
        assert_eq!(app.plugin.focus, Focus::Filter);
        ctx.input.push_shortcut(Shortcut::command('x'));
        ctx.frame(&mut target, &mut app);
        assert_eq!(app.plugin.editor.text, SAMPLE_JSON);
    }

    #[test]
    fn offscreen_pointer_and_keyboard_harness() {
        let width = 732u32;
        let height = 560u32;
        let mut target = cpui::Offscreen::new(width as f32, height as f32, 1.0).expect("offscreen");
        let mut ctx = cpui::Context::new(cpui::Theme::dark());
        let mut app = Harness {
            plugin: JsonPlugin::fresh(),
            ready: false,
            initial: None,
        };
        let shots = std::env::var_os("KITE_JSON_SHOT_DIR").map(std::path::PathBuf::from);
        let bar_y = height as f32 - BAR_HEIGHT + 19.0;

        for _ in 0..5 {
            ctx.frame(&mut target, &mut app);
        }
        assert!(
            !app.plugin.want_focus,
            "the canvas should have requested focus"
        );
        if let Some(dir) = &shots {
            save_bmp(dir, "h-default.bmp", &target.snapshot());
        }

        // Fold line 5 (`"features": [`), then unfold it again.
        click(
            &mut ctx,
            &mut target,
            &mut app,
            49.0,
            PAD_TOP + 4.0 * LINE_HEIGHT + 10.0,
        );
        assert!(app.plugin.editor.collapsed.contains(&4));
        assert_eq!(app.plugin.editor.rows(), vec![0, 1, 2, 3, 4, 9]);
        if let Some(dir) = &shots {
            save_bmp(dir, "h-fold.bmp", &target.snapshot());
        }
        click(
            &mut ctx,
            &mut target,
            &mut app,
            49.0,
            PAD_TOP + 4.0 * LINE_HEIGHT + 10.0,
        );
        assert!(app.plugin.editor.collapsed.is_empty());

        // Click the filter, type a path and capture the read-only preview.
        click(&mut ctx, &mut target, &mut app, 100.0, bar_y);
        assert_eq!(app.plugin.focus, Focus::Filter);
        ctx.input.text.push_str(".features");
        ctx.frame(&mut target, &mut app);
        ctx.frame(&mut target, &mut app);
        assert_eq!(app.plugin.filter.text, ".features");
        assert_eq!(
            filter_result(&app.plugin.editor.text, ".features").unwrap(),
            "[\n  \"search\",\n  \"extensions\",\n  \"detached-window\"\n]"
        );
        if let Some(dir) = &shots {
            save_bmp(dir, "h-filter.bmp", &target.snapshot());
        }

        // An invalid filter shows the error toast over a read-only preview.
        ctx.input.text.push_str("(");
        ctx.frame(&mut target, &mut app);
        ctx.frame(&mut target, &mut app);
        assert_eq!(app.plugin.filter.text, ".features(");
        if let Some(dir) = &shots {
            save_bmp(dir, "h-filter-error.bmp", &target.snapshot());
        }
        // The filter error toast also expires while the read-only error preview
        // stays in place (the next filter edit will validate again).
        assert!(
            app.plugin
                .notice
                .as_ref()
                .is_some_and(|notice| notice.kind == NoticeKind::Error)
        );
        app.plugin.notice.as_mut().unwrap().shown_at = Instant::now() - Duration::from_secs(10);
        ctx.frame(&mut target, &mut app);
        assert!(app.plugin.notice.is_none());
        assert_eq!(app.plugin.filter.text, ".features(");
        ctx.frame(&mut target, &mut app);
        assert!(
            app.plugin.notice.is_none(),
            "the same error is not announced again every frame"
        );

        // A click in the preview returns to editing with the filter cleared.
        click(&mut ctx, &mut target, &mut app, 400.0, 300.0);
        assert!(app.plugin.filter.text.is_empty());
        assert_eq!(app.plugin.focus, Focus::Editor);

        // Ctrl+A selects all, typing replaces it, Ctrl+Z restores the old text.
        ctx.input.push_shortcut(cpui::Shortcut::command('a'));
        ctx.frame(&mut target, &mut app);
        assert_eq!(app.plugin.editor.selection(), Some((0, SAMPLE_JSON.len())));
        ctx.input.text.push_str("{\"a\":1}");
        ctx.frame(&mut target, &mut app);
        ctx.frame(&mut target, &mut app);
        assert_eq!(app.plugin.editor.text, "{\"a\":1}");
        if let Some(dir) = &shots {
            save_bmp(dir, "h-edited.bmp", &target.snapshot());
        }

        // Toolbar format icon: pretty-print + green toast.
        click(
            &mut ctx,
            &mut target,
            &mut app,
            icon_button_left(0, width as f32) + 18.0,
            bar_y,
        );
        assert_eq!(app.plugin.editor.text, "{\n  \"a\": 1\n}");
        assert!(
            app.plugin
                .notice
                .as_ref()
                .is_some_and(|notice| notice.message == "已格式化 JSON")
        );
        if let Some(dir) = &shots {
            save_bmp(dir, "h-format.bmp", &target.snapshot());
        }

        // Collapse all / expand all icons.
        click(
            &mut ctx,
            &mut target,
            &mut app,
            icon_button_left(1, width as f32) + 18.0,
            bar_y,
        );
        assert!(app.plugin.editor.collapsed.contains(&0));
        assert_eq!(app.plugin.editor.rows(), vec![0]);
        if let Some(dir) = &shots {
            save_bmp(dir, "h-collapsed.bmp", &target.snapshot());
        }
        click(
            &mut ctx,
            &mut target,
            &mut app,
            icon_button_left(2, width as f32) + 18.0,
            bar_y,
        );
        assert!(app.plugin.editor.collapsed.is_empty());

        // Ctrl+Z after formatting restores the unformatted text.
        ctx.input.push_shortcut(cpui::Shortcut::command('z'));
        ctx.frame(&mut target, &mut app);
        assert_eq!(app.plugin.editor.text, "{\"a\":1}");

        // Drag selection from just after `{` to after `"a`.
        // The active monospace font has different advances on macOS and Windows.
        ctx.frame(&mut target, &mut app);
        let after_brace = CODE_LEFT + app.plugin.first_row_x[1];
        let after_a = CODE_LEFT + app.plugin.first_row_x[3];
        let drag_y = PAD_TOP + 10.0;
        ctx.input.pointer = Some((after_brace, drag_y));
        ctx.frame(&mut target, &mut app);
        ctx.input.pressed = true;
        ctx.input.down = true;
        ctx.frame(&mut target, &mut app);
        ctx.input.pressed = false;
        ctx.input.pointer = Some((after_a, drag_y));
        ctx.frame(&mut target, &mut app);
        ctx.input.released = true;
        ctx.input.down = false;
        ctx.frame(&mut target, &mut app);
        ctx.frame(&mut target, &mut app);
        assert_eq!(app.plugin.editor.selection(), Some((1, 3)));
        if let Some(dir) = &shots {
            save_bmp(dir, "h-drag.bmp", &target.snapshot());
        }

        // Ctrl+C copies the selection; Ctrl+X cuts it; Ctrl+Z restores it.
        ctx.input.push_shortcut(cpui::Shortcut::command('c'));
        ctx.frame(&mut target, &mut app);
        assert!(
            app.plugin
                .notice
                .as_ref()
                .is_some_and(|notice| notice.message == "已复制到剪贴板")
        );
        ctx.input.push_shortcut(cpui::Shortcut::command('x'));
        ctx.frame(&mut target, &mut app);
        assert_eq!(app.plugin.editor.text, "{\":1}");
        assert!(
            app.plugin
                .notice
                .as_ref()
                .is_some_and(|notice| notice.message == "已剪切到剪贴板")
        );
        ctx.input.push_shortcut(cpui::Shortcut::command('z'));
        ctx.frame(&mut target, &mut app);
        assert_eq!(app.plugin.editor.text, "{\"a\":1}");
        assert_eq!(app.plugin.editor.selection(), Some((1, 3)));

        // Click after `{`, extend a selection with Shift+Right, then copy via
        // the toolbar's minify-copy icon (notice only; clipboard is offscreen).
        click(&mut ctx, &mut target, &mut app, after_brace, PAD_TOP + 10.0);
        ctx.input.shift = true;
        ctx.input.push_key(Key::Right);
        ctx.frame(&mut target, &mut app);
        ctx.input.push_key(Key::Right);
        ctx.frame(&mut target, &mut app);
        ctx.input.shift = false;
        assert_eq!(app.plugin.editor.selection(), Some((1, 3)));
        if let Some(dir) = &shots {
            save_bmp(dir, "h-selection.bmp", &target.snapshot());
        }
        click(
            &mut ctx,
            &mut target,
            &mut app,
            icon_button_left(4, width as f32) + 18.0,
            bar_y,
        );
        assert!(
            app.plugin
                .notice
                .as_ref()
                .is_some_and(|notice| notice.message == "已复制压缩 JSON")
        );
        if let Some(dir) = &shots {
            save_bmp(dir, "h-copy.bmp", &target.snapshot());
        }
        // The toast timer is driven by `Instant` + `request_repaint_after`: an
        // expired notice disappears on the next frame.
        app.plugin.notice.as_mut().unwrap().shown_at = Instant::now() - Duration::from_secs(10);
        ctx.frame(&mut target, &mut app);
        assert!(app.plugin.notice.is_none());

        // Composition is drawn separately; only committed text replaces the selection.
        ctx.input.push_shortcut(cpui::Shortcut::command('a'));
        ctx.frame(&mut target, &mut app);
        ctx.input.preedit = "zhong".into();
        ctx.frame(&mut target, &mut app);
        assert_eq!(app.plugin.editor.text, "{\"a\":1}");
        ctx.input.preedit.clear();
        ctx.input.text.push_str("{\"中文\":\"风筝🪁\"}");
        ctx.frame(&mut target, &mut app);
        assert_eq!(app.plugin.editor.text, "{\"中文\":\"风筝🪁\"}");

        // Light-theme default rendering of the same scene.
        let mut light_target =
            cpui::Offscreen::new(width as f32, height as f32, 1.0).expect("offscreen");
        let mut light_ctx = cpui::Context::new(cpui::Theme::light());
        let mut light_app = Harness {
            plugin: JsonPlugin::fresh(),
            ready: false,
            initial: None,
        };
        for _ in 0..5 {
            light_ctx.frame(&mut light_target, &mut light_app);
        }
        if let Some(dir) = &shots {
            save_bmp(dir, "h-light.bmp", &light_target.snapshot());
        }

        // Wheel scrolling must not be snapped back to the caret row.
        let long_text = (0..60)
            .map(|n| format!("  \"line{n}\": {n},"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut scroll_target =
            cpui::Offscreen::new(width as f32, height as f32, 1.0).expect("offscreen");
        let mut scroll_ctx = cpui::Context::new(cpui::Theme::dark());
        let mut scroll_app = Harness {
            plugin: JsonPlugin::fresh(),
            ready: false,
            initial: Some(long_text),
        };
        for _ in 0..5 {
            scroll_ctx.frame(&mut scroll_target, &mut scroll_app);
        }
        scroll_ctx.input.pointer = Some((300.0, 100.0));
        scroll_ctx.frame(&mut scroll_target, &mut scroll_app);
        scroll_ctx.input.scroll = 3.0 * LINE_HEIGHT;
        scroll_ctx.frame(&mut scroll_target, &mut scroll_app);
        scroll_ctx.frame(&mut scroll_target, &mut scroll_app);
        assert_eq!(scroll_app.plugin.editor.scroll, 3);
        scroll_ctx.frame(&mut scroll_target, &mut scroll_app);
        assert_eq!(
            scroll_app.plugin.editor.scroll, 3,
            "idle frames keep the wheel position"
        );
        scroll_ctx.input.scroll = -LINE_HEIGHT;
        scroll_ctx.frame(&mut scroll_target, &mut scroll_app);
        assert_eq!(scroll_app.plugin.editor.scroll, 2);
        if let Some(dir) = &shots {
            save_bmp(dir, "h-wheel.bmp", &scroll_target.snapshot());
        }
    }
}
