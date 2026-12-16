//! Kite 扩展：JSON 编辑器（复刻 uTools JSON 编辑器）。
//!
//! 功能：
//! * 带行号、折叠与语法高亮的原生 JSON 文本编辑器（插入、删除、方向键、选区、复制/粘贴）；
//! * 底部工具条：格式化、折叠/展开全部、去除注释、压缩并复制、压缩转义并复制、
//!   JSON 转 XML 并复制、JSON 转 TypeScript 并复制；
//! * 路径过滤（JS 过滤子集）：`.key.subkey`、`.[0][1]`、`.items.map(x => x.name)`、
//!   `.items.filter(x => x.active == true).length` 等；
//! * 附加命令 `urlparams2json`：把 `a=1&b[c]=2` 形式的 URL 参数转换为 JSON。
//!
//! 键盘/文本输入由启动器通过可选的 `kite_extension_input_v1` 导出转发进来，
//! 这样扩展可以在不升级 ABI 的情况下接收完整的编辑事件。

use kite_sdk::gpui::{
    App, Bounds, ClickEvent, CursorStyle, DispatchPhase, Element, ElementId, GlobalElementId,
    Hitbox, HitboxBehavior, Hsla, InspectorElementId, LayoutId, LineCap, LineJoin, MouseButton,
    MouseDownEvent, Path, PathBuilder, PathStyle, Pixels, Point, Rgba, ScrollDelta, ScrollEvent,
    ShapedLine, SharedString, StrokeOptions, Style, TextAlign, TextRun, Window, div, fill, point,
    prelude::*, px, relative, rgb, rgba, size,
};
use kite_sdk::prelude::*;
use kite_sdk::{Extension, ExtensionHost, export_extension};
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

// ---------------------------------------------------------------------------
// Input event tags (must match kite-launcher's `input_element` constants)
// ---------------------------------------------------------------------------

const INPUT_TEXT: u32 = 0;
const INPUT_BACKSPACE: u32 = 1;
const INPUT_DELETE: u32 = 2;
const INPUT_LEFT: u32 = 3;
const INPUT_RIGHT: u32 = 4;
const INPUT_SELECT_LEFT: u32 = 5;
const INPUT_SELECT_RIGHT: u32 = 6;
const INPUT_UP: u32 = 7;
const INPUT_DOWN: u32 = 8;
const INPUT_HOME: u32 = 9;
const INPUT_END: u32 = 10;
const INPUT_SELECT_ALL: u32 = 11;
const INPUT_PASTE: u32 = 12;
const INPUT_COPY: u32 = 13;
const INPUT_CUT: u32 = 14;
const INPUT_ENTER: u32 = 15;

// ---------------------------------------------------------------------------
// Palette
// ---------------------------------------------------------------------------

const AMBER: u32 = 0xF59E0B;

fn text_primary() -> Rgba {
    rgb(0xE6EAF2)
}
fn accent() -> Rgba {
    rgb(AMBER)
}
fn success() -> Rgba {
    rgb(0x34D399)
}
fn danger() -> Rgba {
    rgb(0xFF8A8A)
}
fn json_key_color() -> Rgba {
    rgb(0x9CDCFE)
}
fn json_string_color() -> Rgba {
    rgb(0xCE9178)
}
fn json_number_color() -> Rgba {
    rgb(0xB5CEA8)
}
fn json_keyword_color() -> Rgba {
    rgb(0x569CD6)
}
fn json_punct_color() -> Rgba {
    rgb(0xD4D4D4)
}
fn editor_bg() -> Rgba {
    rgb(0x1E1E1E)
}
fn bar_bg() -> Rgba {
    rgb(0x303133)
}
fn filter_bg() -> Rgba {
    rgb(0x515151)
}
fn icon_color() -> Rgba {
    rgb(0xE2E2E2)
}
fn gutter_number_color() -> Rgba {
    rgb(0x858585)
}
fn gutter_active_number_color() -> Rgba {
    rgb(0xC6C6C6)
}

// ---------------------------------------------------------------------------
// JSON model (order-preserving)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    Number(String),
    Str(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

#[derive(Debug)]
struct JsonError {
    message: String,
    line: usize,
    col: usize,
}

impl JsonError {
    fn display(&self) -> String {
        format!("{}（第 {} 行，第 {} 列）", self.message, self.line, self.col)
    }
}

struct JsonParser<'a> {
    input: &'a str,
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(input: &'a str) -> Self {
        Self { input, pos: 0 }
    }

    fn peek(&self) -> Option<char> {
        self.input[self.pos..].chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }

    fn error(&self, message: &str) -> JsonError {
        let mut line = 1usize;
        let mut col = 1usize;
        for ch in self.input[..self.pos.min(self.input.len())].chars() {
            if ch == '\n' {
                line += 1;
                col = 1;
            } else {
                col += 1;
            }
        }
        JsonError {
            message: message.to_string(),
            line,
            col,
        }
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(ch) if ch.is_whitespace()) {
            self.bump();
        }
    }

    fn parse_value(&mut self) -> Result<Json, JsonError> {
        self.skip_ws();
        match self.peek() {
            Some('{') => self.parse_object(),
            Some('[') => self.parse_array(),
            Some('"') => Ok(Json::Str(self.parse_string()?)),
            Some('t') => {
                self.expect_literal("true")?;
                Ok(Json::Bool(true))
            }
            Some('f') => {
                self.expect_literal("false")?;
                Ok(Json::Bool(false))
            }
            Some('n') => {
                self.expect_literal("null")?;
                Ok(Json::Null)
            }
            Some(ch) if ch == '-' || ch.is_ascii_digit() => self.parse_number(),
            Some(ch) => Err(self.error(&format!("意外的字符 '{ch}'"))),
            None => Err(self.error("JSON 内容不完整")),
        }
    }

    fn expect_literal(&mut self, literal: &str) -> Result<(), JsonError> {
        let start = self.pos;
        for expected in literal.chars() {
            match self.bump() {
                Some(ch) if ch == expected => {}
                _ => {
                    self.pos = start;
                    return Err(self.error(&format!("无法识别的字面量，期望 {literal}")));
                }
            }
        }
        Ok(())
    }

    fn parse_string(&mut self) -> Result<String, JsonError> {
        if self.peek() != Some('"') {
            return Err(self.error("期望字符串"));
        }
        self.bump();
        let mut out = String::new();
        loop {
            let Some(ch) = self.bump() else {
                return Err(self.error("字符串未闭合"));
            };
            match ch {
                '"' => return Ok(out),
                '\\' => {
                    let Some(escape) = self.bump() else {
                        return Err(self.error("字符串未闭合"));
                    };
                    match escape {
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        '/' => out.push('/'),
                        'b' => out.push('\u{08}'),
                        'f' => out.push('\u{0c}'),
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        'u' => {
                            let code = self.parse_hex4()?;
                            if (0xD800..=0xDBFF).contains(&code) {
                                // High surrogate: a low surrogate must follow.
                                if self.peek() != Some('\\') {
                                    return Err(self.error("无效的 Unicode 代理对"));
                                }
                                self.bump();
                                if self.peek() != Some('u') {
                                    return Err(self.error("无效的 Unicode 代理对"));
                                }
                                self.bump();
                                let low = self.parse_hex4()?;
                                if !(0xDC00..=0xDFFF).contains(&low) {
                                    return Err(self.error("无效的 Unicode 代理对"));
                                }
                                let combined = 0x10000
                                    + ((code as u32 - 0xD800) << 10)
                                    + (low as u32 - 0xDC00);
                                match char::from_u32(combined) {
                                    Some(decoded) => out.push(decoded),
                                    None => return Err(self.error("无效的 Unicode 码位")),
                                }
                            } else if (0xDC00..=0xDFFF).contains(&code) {
                                return Err(self.error("无效的 Unicode 代理对"));
                            } else {
                                match char::from_u32(code as u32) {
                                    Some(decoded) => out.push(decoded),
                                    None => return Err(self.error("无效的 Unicode 码位")),
                                }
                            }
                        }
                        other => {
                            return Err(self.error(&format!("无效的转义序列 \\{other}")));
                        }
                    }
                }
                ch if (ch as u32) < 0x20 => {
                    return Err(self.error("字符串中包含未转义的控制字符"));
                }
                ch => out.push(ch),
            }
        }
    }

    fn parse_hex4(&mut self) -> Result<u16, JsonError> {
        let mut value = 0u16;
        for _ in 0..4 {
            let Some(ch) = self.bump() else {
                return Err(self.error("Unicode 转义不完整"));
            };
            let digit = match ch.to_digit(16) {
                Some(digit) => digit as u16,
                None => return Err(self.error("Unicode 转义只能包含十六进制字符")),
            };
            value = (value << 4) | digit;
        }
        Ok(value)
    }

    fn parse_number(&mut self) -> Result<Json, JsonError> {
        let start = self.pos;
        if self.peek() == Some('-') {
            self.bump();
        }
        match self.peek() {
            Some('0') => {
                self.bump();
                if matches!(self.peek(), Some(ch) if ch.is_ascii_digit()) {
                    return Err(self.error("数字不允许有前导零"));
                }
            }
            Some(ch) if ch.is_ascii_digit() => {
                while matches!(self.peek(), Some(ch) if ch.is_ascii_digit()) {
                    self.bump();
                }
            }
            _ => return Err(self.error("无效的数字")),
        }
        if self.peek() == Some('.') {
            self.bump();
            if !matches!(self.peek(), Some(ch) if ch.is_ascii_digit()) {
                return Err(self.error("小数点后缺少数字"));
            }
            while matches!(self.peek(), Some(ch) if ch.is_ascii_digit()) {
                self.bump();
            }
        }
        if matches!(self.peek(), Some('e' | 'E')) {
            self.bump();
            if matches!(self.peek(), Some('+' | '-')) {
                self.bump();
            }
            if !matches!(self.peek(), Some(ch) if ch.is_ascii_digit()) {
                return Err(self.error("指数部分缺少数字"));
            }
            while matches!(self.peek(), Some(ch) if ch.is_ascii_digit()) {
                self.bump();
            }
        }
        Ok(Json::Number(self.input[start..self.pos].to_string()))
    }

    fn parse_array(&mut self) -> Result<Json, JsonError> {
        self.bump(); // '['
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(']') {
            self.bump();
            return Ok(Json::Array(items));
        }
        loop {
            items.push(self.parse_value()?);
            self.skip_ws();
            match self.peek() {
                Some(',') => {
                    self.bump();
                    self.skip_ws();
                    if self.peek() == Some(']') {
                        return Err(self.error("数组末尾有多余的逗号"));
                    }
                }
                Some(']') => {
                    self.bump();
                    return Ok(Json::Array(items));
                }
                _ => return Err(self.error("数组中缺少 ',' 或 ']'")),
            }
        }
    }

    fn parse_object(&mut self) -> Result<Json, JsonError> {
        self.bump(); // '{'
        let mut entries: Vec<(String, Json)> = Vec::new();
        self.skip_ws();
        if self.peek() == Some('}') {
            self.bump();
            return Ok(Json::Object(entries));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some('"') {
                return Err(self.error("对象的 Key 必须是双引号字符串"));
            }
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(':') {
                return Err(self.error("对象的 Key 后缺少 ':'"));
            }
            self.bump();
            let value = self.parse_value()?;
            entries.push((key, value));
            self.skip_ws();
            match self.peek() {
                Some(',') => {
                    self.bump();
                    self.skip_ws();
                    if self.peek() == Some('}') {
                        return Err(self.error("对象末尾有多余的逗号"));
                    }
                }
                Some('}') => {
                    self.bump();
                    return Ok(Json::Object(entries));
                }
                _ => return Err(self.error("对象中缺少 ',' 或 '}'")),
            }
        }
    }
}

fn parse_json(input: &str) -> Result<Json, JsonError> {
    let mut parser = JsonParser::new(input);
    let value = parser.parse_value()?;
    parser.skip_ws();
    if parser.pos < input.len() {
        return Err(parser.error("JSON 末尾存在多余内容"));
    }
    Ok(value)
}

fn push_indent(out: &mut String, spaces: usize) {
    for _ in 0..spaces {
        out.push(' ');
    }
}

fn escape_json_into(text: &str, out: &mut String) {
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            ch if (ch as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => out.push(ch),
        }
    }
}

fn write_pretty(value: &Json, indent: usize, depth: usize, out: &mut String) {
    match value {
        Json::Null => out.push_str("null"),
        Json::Bool(true) => out.push_str("true"),
        Json::Bool(false) => out.push_str("false"),
        Json::Number(number) => out.push_str(number),
        Json::Str(text) => {
            out.push('"');
            escape_json_into(text, out);
            out.push('"');
        }
        Json::Array(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push_str("[\n");
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push_str(",\n");
                }
                push_indent(out, indent * (depth + 1));
                write_pretty(item, indent, depth + 1, out);
            }
            out.push('\n');
            push_indent(out, indent * depth);
            out.push(']');
        }
        Json::Object(entries) => {
            if entries.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push_str("{\n");
            for (index, (key, item)) in entries.iter().enumerate() {
                if index > 0 {
                    out.push_str(",\n");
                }
                push_indent(out, indent * (depth + 1));
                out.push('"');
                escape_json_into(key, out);
                out.push_str("\": ");
                write_pretty(item, indent, depth + 1, out);
            }
            out.push('\n');
            push_indent(out, indent * depth);
            out.push('}');
        }
    }
}

fn format_pretty(value: &Json, indent: usize) -> String {
    let mut out = String::new();
    write_pretty(value, indent, 0, &mut out);
    out
}

fn write_minified(value: &Json, out: &mut String) {
    match value {
        Json::Null => out.push_str("null"),
        Json::Bool(true) => out.push_str("true"),
        Json::Bool(false) => out.push_str("false"),
        Json::Number(number) => out.push_str(number),
        Json::Str(text) => {
            out.push('"');
            escape_json_into(text, out);
            out.push('"');
        }
        Json::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_minified(item, out);
            }
            out.push(']');
        }
        Json::Object(entries) => {
            out.push('{');
            for (index, (key, item)) in entries.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push('"');
                escape_json_into(key, out);
                out.push_str("\":");
                write_minified(item, out);
            }
            out.push('}');
        }
    }
}

fn format_minified(value: &Json) -> String {
    let mut out = String::new();
    write_minified(value, &mut out);
    out
}

#[allow(dead_code)]
fn sort_json(value: &Json) -> Json {
    match value {
        Json::Array(items) => Json::Array(items.iter().map(sort_json).collect()),
        Json::Object(entries) => {
            let mut sorted: Vec<(String, Json)> = entries
                .iter()
                .map(|(key, item)| (key.clone(), sort_json(item)))
                .collect();
            sorted.sort_by(|a, b| a.0.cmp(&b.0));
            Json::Object(sorted)
        }
        other => other.clone(),
    }
}

fn escape_as_json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    escape_json_into(text, &mut out);
    out.push('"');
    out
}

/// Decode backslash escape sequences in `text` (without surrounding quotes).
#[allow(dead_code)]
fn unescape_sequences(text: &str) -> Result<String, String> {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        let Some(next) = chars.next() else {
            return Err("末尾存在未完成的转义字符".into());
        };
        match next {
            '"' => out.push('"'),
            '\'' => out.push('\''),
            '\\' => out.push('\\'),
            '/' => out.push('/'),
            'b' => out.push('\u{08}'),
            'f' => out.push('\u{0c}'),
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            'u' => {
                let mut code = 0u32;
                for _ in 0..4 {
                    let Some(digit) = chars.next().and_then(|c| c.to_digit(16)) else {
                        return Err("Unicode 转义格式无效".into());
                    };
                    code = (code << 4) | digit;
                }
                if (0xD800..=0xDBFF).contains(&code) {
                    if chars.next() == Some('\\') && chars.next() == Some('u') {
                        let mut low = 0u32;
                        let mut ok = true;
                        for _ in 0..4 {
                            match chars.next().and_then(|c| c.to_digit(16)) {
                                Some(digit) => low = (low << 4) | digit,
                                None => {
                                    ok = false;
                                    break;
                                }
                            }
                        }
                        if ok && (0xDC00..=0xDFFF).contains(&low) {
                            code = 0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00);
                        } else {
                            return Err("无效的 Unicode 代理对".into());
                        }
                    } else {
                        return Err("无效的 Unicode 代理对".into());
                    }
                }
                match char::from_u32(code) {
                    Some(decoded) => out.push(decoded),
                    None => return Err("无效的 Unicode 码位".into()),
                }
            }
            other => {
                out.push('\\');
                out.push(other);
            }
        }
    }
    Ok(out)
}

#[allow(dead_code)]
fn unescape_text(text: &str) -> Result<String, String> {
    let trimmed = text.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        if let Ok(Json::Str(decoded)) = parse_json(trimmed) {
            return Ok(decoded);
        }
    }
    unescape_sequences(text)
}

/// Remove `//` and `/* ... */` comments outside JSON strings.
fn strip_json_comments(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    while i < chars.len() {
        let ch = chars[i];
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if ch == '"' {
            in_string = true;
            out.push(ch);
            i += 1;
            continue;
        }
        if ch == '/' && i + 1 < chars.len() && chars[i + 1] == '/' {
            i += 2;
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if ch == '/' && i + 1 < chars.len() && chars[i + 1] == '*' {
            i += 2;
            while i < chars.len() {
                if chars[i] == '*' && i + 1 < chars.len() && chars[i + 1] == '/' {
                    i += 2;
                    break;
                }
                if chars[i] == '\n' {
                    out.push('\n');
                }
                i += 1;
            }
            continue;
        }
        out.push(ch);
        i += 1;
    }
    out
}

fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

fn xml_tag_name(name: &str) -> String {
    let mut out = String::new();
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.') {
            out.push(ch);
        } else if !out.is_empty() {
            out.push('_');
        }
    }
    if out.is_empty() {
        out.push_str("item");
    }
    if out.chars().next().is_some_and(|ch| ch.is_ascii_digit()) {
        out.insert(0, '_');
    }
    out
}

fn xml_scalar(value: &Json) -> String {
    match value {
        Json::Null => String::new(),
        Json::Bool(true) => "true".into(),
        Json::Bool(false) => "false".into(),
        Json::Number(number) => number.clone(),
        Json::Str(text) => text.clone(),
        other => format_minified(other),
    }
}

fn write_xml(value: &Json, tag: &str, depth: usize, out: &mut String) {
    let indent = "  ".repeat(depth);
    match value {
        Json::Array(items) => {
            if items.is_empty() {
                out.push_str(&format!("{indent}<{tag}/>\n"));
            } else {
                for item in items {
                    write_xml(item, tag, depth, out);
                }
            }
        }
        Json::Object(entries) => {
            let tag = xml_tag_name(tag);
            let mut attrs: Vec<(String, String)> = Vec::new();
            let mut body: Vec<(&str, &Json)> = Vec::new();
            for (key, item) in entries {
                if let Some(attr) = key.strip_prefix('@') {
                    attrs.push((xml_tag_name(&attr.replace('/', "-")), xml_scalar(item)));
                } else {
                    body.push((key.as_str(), item));
                }
            }
            out.push_str(&indent);
            out.push('<');
            out.push_str(&tag);
            for (name, value) in &attrs {
                out.push_str(&format!(" {name}=\"{}\"", xml_escape(value)));
            }
            if body.is_empty() {
                out.push_str("/>\n");
                return;
            }
            let text_only = body
                .iter()
                .all(|&(key, _)| key == "#text" || key == "#cdata");
            out.push('>');
            if text_only {
                for &(key, item) in &body {
                    if key == "#cdata" {
                        out.push_str("<![CDATA[");
                        out.push_str(&xml_scalar(item));
                        out.push_str("]]>");
                    } else {
                        out.push_str(&xml_escape(&xml_scalar(item)));
                    }
                }
                out.push_str(&format!("</{tag}>\n"));
            } else {
                out.push('\n');
                for &(key, item) in &body {
                    if key == "#text" {
                        let text = xml_escape(&xml_scalar(item));
                        if !text.trim().is_empty() {
                            out.push_str(&format!("{indent}  {text}\n"));
                        }
                    } else if key == "#cdata" {
                        out.push_str(&format!(
                            "{indent}  <![CDATA[{}]]>\n",
                            xml_scalar(item)
                        ));
                    } else {
                        write_xml(item, key, depth + 1, out);
                    }
                }
                out.push_str(&format!("{indent}</{tag}>\n"));
            }
        }
        Json::Null => out.push_str(&format!("{indent}<{tag}/>\n")),
        Json::Bool(true) => out.push_str(&format!("{indent}<{tag}>true</{tag}>\n")),
        Json::Bool(false) => out.push_str(&format!("{indent}<{tag}>false</{tag}>\n")),
        Json::Number(number) => out.push_str(&format!("{indent}<{tag}>{number}</{tag}>\n")),
        Json::Str(text) => out.push_str(&format!(
            "{indent}<{tag}>{}</{tag}>\n",
            xml_escape(text)
        )),
    }
}

fn json_to_xml(value: &Json) -> String {
    let mut out = String::new();
    match value {
        Json::Array(items) => {
            out.push_str("<root>\n");
            for item in items {
                write_xml(item, "element", 1, &mut out);
            }
            out.push_str("</root>");
        }
        Json::Object(entries) => match entries.len() {
            0 => out.push_str("<root></root>"),
            1 => {
                let (key, item) = &entries[0];
                if let Json::Array(items) = item {
                    out.push_str("<root>\n");
                    for element in items {
                        write_xml(element, key, 1, &mut out);
                    }
                    out.push_str("</root>");
                } else {
                    write_xml(item, key, 0, &mut out);
                    while out.ends_with('\n') {
                        out.pop();
                    }
                }
            }
            _ => {
                out.push_str("<root>\n");
                for (key, item) in entries {
                    write_xml(item, key, 1, &mut out);
                }
                out.push_str("</root>");
            }
        },
        other => {
            write_xml(other, "root", 0, &mut out);
            while out.ends_with('\n') {
                out.pop();
            }
        }
    }
    out
}

fn ts_pascal(name: &str) -> String {
    let mut out = String::new();
    for part in name.split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '$' && ch != '_') {
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            if out.is_empty() && first.is_ascii_digit() {
                out.push('T');
            }
            out.push(first.to_ascii_uppercase());
            out.extend(chars);
        }
    }
    if out.is_empty() {
        out.push_str("Item");
    }
    out
}

fn ts_prop_key(key: &str) -> String {
    let valid = {
        let mut chars = key.chars();
        match chars.next() {
            Some(first) if first.is_ascii_alphabetic() || first == '_' || first == '$' => {
                chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '$')
            }
            _ => false,
        }
    };
    if valid {
        key.to_string()
    } else {
        format!("\"{}\"", key.replace('\\', "\\\\").replace('"', "\\\""))
    }
}

struct TsGenerator {
    used: Vec<String>,
    blocks: Vec<String>,
}

impl TsGenerator {
    fn new() -> Self {
        Self {
            used: Vec::new(),
            blocks: Vec::new(),
        }
    }

    fn unique_name(&mut self, base: &str) -> String {
        let mut name = base.to_string();
        let mut counter = 2usize;
        while self.used.iter().any(|used| used == &name) {
            name = format!("{base}{counter}");
            counter += 1;
        }
        self.used.push(name.clone());
        name
    }

    fn object_type(&mut self, entries: &[(String, Json)], hint: &str) -> String {
        let name = self.unique_name(&ts_pascal(hint));
        let mut lines = Vec::new();
        for (key, value) in entries {
            let property = ts_prop_key(key);
            let ty = self.type_of(value, &ts_pascal(key));
            lines.push(format!("  {property}: {ty};"));
        }
        let mut block = format!("interface {name} {{\n");
        for line in lines {
            block.push_str(&line);
            block.push('\n');
        }
        block.push('}');
        self.blocks.push(block);
        name
    }

    fn type_of(&mut self, value: &Json, hint: &str) -> String {
        match value {
            Json::Null => "null".into(),
            Json::Bool(_) => "boolean".into(),
            Json::Number(_) => "number".into(),
            Json::Str(_) => "string".into(),
            Json::Array(items) => {
                if items.is_empty() {
                    return "any[]".into();
                }
                if items.iter().all(|item| matches!(item, Json::Object(_))) {
                    if let Json::Object(entries) = &items[0] {
                        let name = self.object_type(entries, hint);
                        return format!("{name}[]");
                    }
                }
                let mut types: Vec<String> = Vec::new();
                for item in items {
                    let ty = self.type_of(item, hint);
                    if !types.contains(&ty) {
                        types.push(ty);
                    }
                }
                if types.len() == 1 {
                    format!("{}[]", types[0])
                } else {
                    format!("({})[]", types.join(" | "))
                }
            }
            Json::Object(entries) => self.object_type(entries, hint),
        }
    }
}

fn json_to_typescript(value: &Json) -> String {
    let mut generator = TsGenerator::new();
    let root = match value {
        Json::Object(entries) => generator.object_type(entries, "RootObject"),
        other => {
            let ty = generator.type_of(other, "Item");
            format!("type RootObject = {ty};")
        }
    };
    let mut blocks = generator.blocks;
    blocks.reverse();
    let mut out = String::new();
    if root.starts_with("type ") {
        for block in blocks {
            out.push_str(&block);
            out.push_str("\n\n");
        }
        out.push_str(&root);
    } else {
        for block in blocks {
            out.push_str(&block);
            out.push_str("\n\n");
        }
        while out.ends_with('\n') {
            out.pop();
        }
    }
    out
}

// ---------------------------------------------------------------------------
// URL query parameters -> JSON
// ---------------------------------------------------------------------------

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn percent_decode(input: &str, plus_as_space: bool) -> String {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                if let (Some(high), Some(low)) = (hex_value(bytes[i + 1]), hex_value(bytes[i + 2])) {
                    out.push((high << 4) | low);
                    i += 3;
                    continue;
                }
                out.push(b'%');
                i += 1;
            }
            b'+' if plus_as_space => {
                out.push(b' ');
                i += 1;
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[derive(Clone, Debug)]
enum ParamSegment {
    Key(String),
    Index(usize),
    Push,
}

fn parse_param_key(key: &str) -> Vec<ParamSegment> {
    let mut segments = Vec::new();
    let Some(open) = key.find('[') else {
        if !key.is_empty() {
            segments.push(ParamSegment::Key(key.to_string()));
        }
        return segments;
    };
    let base = &key[..open];
    if !base.is_empty() {
        segments.push(ParamSegment::Key(base.to_string()));
    }
    let rest = &key[open..];
    let mut chars = rest.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '[' {
            continue;
        }
        let mut content = String::new();
        let mut closed = false;
        while let Some(inner) = chars.next() {
            if inner == ']' {
                closed = true;
                break;
            }
            content.push(inner);
        }
        if !closed {
            segments.push(ParamSegment::Key(content));
            break;
        }
        if content.is_empty() {
            segments.push(ParamSegment::Push);
        } else if let Ok(index) = content.parse::<usize>() {
            segments.push(ParamSegment::Index(index));
        } else {
            segments.push(ParamSegment::Key(content));
        }
    }
    segments
}

fn append_value(existing: &mut Json, value: Json) {
    match existing {
        Json::Array(items) => items.push(value),
        _ => {
            let previous = std::mem::replace(existing, Json::Null);
            *existing = Json::Array(vec![previous, value]);
        }
    }
}

fn insert_param(target: &mut Json, segments: &[ParamSegment], value: Json) {
    let Some((first, rest)) = segments.split_first() else {
        return;
    };
    match first {
        ParamSegment::Key(key) => {
            if !matches!(target, Json::Object(_)) {
                *target = Json::Object(Vec::new());
            }
            let Json::Object(entries) = target else {
                return;
            };
            if rest.is_empty() {
                if let Some((_, existing)) = entries.iter_mut().find(|(name, _)| name == key) {
                    append_value(existing, value);
                } else {
                    entries.push((key.clone(), value));
                }
            } else {
                let need_array = matches!(rest.first(), Some(ParamSegment::Index(_) | ParamSegment::Push));
                let position = entries.iter().position(|(name, _)| name == key);
                let slot = if let Some(index) = position {
                    let slot = &mut entries[index].1;
                    if need_array && !matches!(slot, Json::Array(_)) {
                        *slot = Json::Array(Vec::new());
                    }
                    if !need_array && !matches!(slot, Json::Object(_)) {
                        *slot = Json::Object(Vec::new());
                    }
                    slot
                } else {
                    let fresh = if need_array {
                        Json::Array(Vec::new())
                    } else {
                        Json::Object(Vec::new())
                    };
                    entries.push((key.clone(), fresh));
                    &mut entries.last_mut().expect("entry just pushed").1
                };
                insert_param(slot, rest, value);
            }
        }
        ParamSegment::Index(index) => {
            if !matches!(target, Json::Array(_)) {
                *target = Json::Array(Vec::new());
            }
            let Json::Array(items) = target else {
                return;
            };
            while items.len() <= *index {
                items.push(Json::Null);
            }
            if rest.is_empty() {
                if matches!(items[*index], Json::Null) {
                    items[*index] = value;
                } else {
                    append_value(&mut items[*index], value);
                }
            } else {
                let need_array = matches!(rest.first(), Some(ParamSegment::Index(_) | ParamSegment::Push));
                if matches!(items[*index], Json::Null)
                    || (need_array && !matches!(items[*index], Json::Array(_)))
                    || (!need_array && !matches!(items[*index], Json::Object(_)))
                {
                    items[*index] = if need_array {
                        Json::Array(Vec::new())
                    } else {
                        Json::Object(Vec::new())
                    };
                }
                insert_param(&mut items[*index], rest, value);
            }
        }
        ParamSegment::Push => {
            if !matches!(target, Json::Array(_)) {
                *target = Json::Array(Vec::new());
            }
            let Json::Array(items) = target else {
                return;
            };
            if rest.is_empty() {
                items.push(value);
            } else {
                let need_array = matches!(rest.first(), Some(ParamSegment::Index(_) | ParamSegment::Push));
                let mut child = if need_array {
                    Json::Array(Vec::new())
                } else {
                    Json::Object(Vec::new())
                };
                insert_param(&mut child, rest, value);
                items.push(child);
            }
        }
    }
}

fn url_params_to_json(input: &str) -> Result<(Json, usize), String> {
    let trimmed = input.trim().trim_start_matches('?').trim();
    if trimmed.is_empty() {
        return Err("请输入 URL 参数，例如 a=1&b=2".into());
    }
    let mut root = Json::Object(Vec::new());
    let mut count = 0usize;
    for pair in trimmed.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (raw_key, raw_value) = match pair.split_once('=') {
            Some((key, value)) => (key, value),
            None => (pair, ""),
        };
        let key = percent_decode(raw_key, true);
        let value = percent_decode(raw_value, true);
        if key.is_empty() {
            continue;
        }
        let segments = parse_param_key(&key);
        insert_param(&mut root, &segments, Json::Str(value));
        count += 1;
    }
    if count == 0 {
        return Err("未找到有效的 URL 参数".into());
    }
    Ok((root, count))
}

// ---------------------------------------------------------------------------
// Path filter (small JS-like subset)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
enum FilterStep {
    Field(String),
    Index(i64),
    Map(Vec<FilterStep>),
    Filter(Condition),
}

#[derive(Clone, Debug)]
enum Condition {
    Truthy(Vec<FilterStep>),
    Compare(Vec<FilterStep>, CompareOp, Json),
}

#[derive(Clone, Copy, Debug)]
enum CompareOp {
    Eq,
    Ne,
    Gt,
    Lt,
    Ge,
    Le,
}

struct FilterParser<'a> {
    input: &'a str,
    pos: usize,
}

impl<'a> FilterParser<'a> {
    fn new(input: &'a str) -> Self {
        Self { input, pos: 0 }
    }

    fn remaining(&self) -> &'a str {
        &self.input[self.pos..]
    }

    fn peek(&self) -> Option<char> {
        self.remaining().chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(ch) if ch.is_whitespace()) {
            self.pos += 1;
        }
    }

    fn parse_path(&mut self) -> Result<Vec<FilterStep>, String> {
        let mut steps = Vec::new();
        let mut first = true;
        loop {
            self.skip_ws();
            match self.peek() {
                Some('.') => {
                    self.bump();
                    self.skip_ws();
                    if self.peek() == Some('[') {
                        steps.push(self.parse_bracket()?);
                    } else {
                        let name = self.parse_identifier()?;
                        steps.push(self.parse_identifier_step(name)?);
                    }
                }
                Some('[') => steps.push(self.parse_bracket()?),
                Some(ch) if first && (ch.is_alphabetic() || ch == '_' || ch == '$') => {
                    let name = self.parse_identifier()?;
                    steps.push(self.parse_identifier_step(name)?);
                }
                _ => break,
            }
            first = false;
        }
        if steps.is_empty() {
            return Err("过滤表达式为空".into());
        }
        self.skip_ws();
        if !self.remaining().is_empty() {
            return Err(format!("不支持的过滤表达式：{}", self.remaining().trim()));
        }
        Ok(steps)
    }

    fn parse_identifier(&mut self) -> Result<String, String> {
        let mut name = String::new();
        while let Some(ch) = self.peek() {
            if ch.is_alphanumeric() || ch == '_' || ch == '$' {
                name.push(ch);
                self.bump();
            } else {
                break;
            }
        }
        if name.is_empty() {
            Err("过滤表达式缺少字段名".into())
        } else {
            Ok(name)
        }
    }

    fn parse_identifier_step(&mut self, name: String) -> Result<FilterStep, String> {
        self.skip_ws();
        if self.peek() != Some('(') {
            return Ok(FilterStep::Field(name));
        }
        self.bump();
        let args = self.read_balanced('(', ')')?;
        match name.as_str() {
            "map" => {
                let (var, body) = split_arrow(&args)?;
                let steps = parse_relative_steps(&body, &var)?;
                Ok(FilterStep::Map(steps))
            }
            "filter" => {
                let (var, body) = split_arrow(&args)?;
                Ok(FilterStep::Filter(parse_condition(&body, &var)?))
            }
            "keys" => Ok(FilterStep::Field("__keys__".into())),
            "values" => Ok(FilterStep::Field("__values__".into())),
            "length" => Ok(FilterStep::Field("length".into())),
            other => Err(format!("不支持的过滤函数：{other}()")),
        }
    }

    fn parse_bracket(&mut self) -> Result<FilterStep, String> {
        if self.peek() != Some('[') {
            return Err("过滤表达式缺少 '['".into());
        }
        self.bump();
        let content = self.read_balanced('[', ']')?;
        let trimmed = content.trim();
        if trimmed.is_empty() {
            return Err("过滤表达式中的 [] 不能为空".into());
        }
        if (trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\''))
        {
            let inner = &trimmed[1..trimmed.len() - 1];
            return Ok(FilterStep::Field(inner.to_string()));
        }
        match trimmed.parse::<i64>() {
            Ok(index) => Ok(FilterStep::Index(index)),
            Err(_) => Ok(FilterStep::Field(trimmed.to_string())),
        }
    }

    /// Read until the matching closing delimiter. `self.pos` points just after
    /// the opening delimiter and is left just after the closing delimiter.
    fn read_balanced(&mut self, open: char, close: char) -> Result<String, String> {
        let mut depth = 1usize;
        let mut out = String::new();
        let mut quote: Option<char> = None;
        loop {
            let Some(ch) = self.bump() else {
                return Err("过滤表达式括号不匹配".into());
            };
            if let Some(active_quote) = quote {
                out.push(ch);
                if ch == active_quote && !out.ends_with(&format!("\\{active_quote}")) {
                    quote = None;
                }
                continue;
            }
            if ch == '"' || ch == '\'' || ch == '`' {
                quote = Some(ch);
                out.push(ch);
                continue;
            }
            if ch == open {
                depth += 1;
                out.push(ch);
            } else if ch == close {
                depth -= 1;
                if depth == 0 {
                    return Ok(out);
                }
                out.push(ch);
            } else {
                out.push(ch);
            }
        }
    }
}

fn split_arrow(args: &str) -> Result<(String, String), String> {
    let bytes = args.as_bytes();
    let mut quote: Option<u8> = None;
    let mut i = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        if let Some(active) = quote {
            if byte == b'\\' {
                i += 2;
                continue;
            }
            if byte == active {
                quote = None;
            }
            i += 1;
            continue;
        }
        if byte == b'"' || byte == b'\'' || byte == b'`' {
            quote = Some(byte);
            i += 1;
            continue;
        }
        if byte == b'=' && i + 1 < bytes.len() && bytes[i + 1] == b'>' {
            let left = args[..i].trim().to_string();
            let right = args[i + 2..].trim().to_string();
            if left.is_empty() || right.is_empty() {
                return Err("箭头函数的写法应为 x => x.field".into());
            }
            let var = left
                .strip_prefix('(')
                .and_then(|rest| rest.strip_suffix(')'))
                .unwrap_or(&left)
                .trim()
                .to_string();
            if var.is_empty() {
                return Err("箭头函数缺少参数名".into());
            }
            return Ok((var, right));
        }
        i += 1;
    }
    Err("仅支持 x => x.field 形式的箭头函数".into())
}

fn parse_relative_steps(body: &str, var: &str) -> Result<Vec<FilterStep>, String> {
    let trimmed = body.trim();
    if trimmed == var {
        return Ok(Vec::new());
    }
    let Some(rest) = trimmed.strip_prefix(var) else {
        return Err(format!("表达式需要以参数 {var} 开头"));
    };
    if rest.starts_with('.') || rest.starts_with('[') {
        let mut parser = FilterParser::new(rest);
        parser.parse_path()
    } else {
        Err(format!("不支持的映射表达式：{trimmed}（仅支持 {var}.field 形式）"))
    }
}

fn find_comparison(input: &str) -> Option<(usize, usize, CompareOp)> {
    let bytes = input.as_bytes();
    let mut quote: Option<u8> = None;
    let mut depth = 0usize;
    let mut i = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        if let Some(active) = quote {
            if byte == b'\\' {
                i += 2;
                continue;
            }
            if byte == active {
                quote = None;
            }
            i += 1;
            continue;
        }
        match byte {
            b'"' | b'\'' | b'`' => {
                quote = Some(byte);
                i += 1;
            }
            b'(' | b'[' | b'{' => {
                depth += 1;
                i += 1;
            }
            b')' | b']' | b'}' => {
                depth = depth.saturating_sub(1);
                i += 1;
            }
            b'=' | b'!' | b'>' | b'<' if depth == 0 => {
                let rest = &input[i..];
                let (len, op) = if rest.starts_with("===") {
                    (3, CompareOp::Eq)
                } else if rest.starts_with("!==") {
                    (3, CompareOp::Ne)
                } else if rest.starts_with("==") {
                    (2, CompareOp::Eq)
                } else if rest.starts_with("!=") {
                    (2, CompareOp::Ne)
                } else if rest.starts_with(">=") {
                    (2, CompareOp::Ge)
                } else if rest.starts_with("<=") {
                    (2, CompareOp::Le)
                } else if rest.starts_with('>') {
                    (1, CompareOp::Gt)
                } else if rest.starts_with('<') {
                    (1, CompareOp::Lt)
                } else {
                    i += 1;
                    continue;
                };
                return Some((i, len, op));
            }
            _ => i += 1,
        }
    }
    None
}

fn parse_condition(body: &str, var: &str) -> Result<Condition, String> {
    if let Some((op_start, op_len, op)) = find_comparison(body) {
        let left = body[..op_start].trim();
        let right = body[op_start + op_len..].trim();
        let steps = parse_relative_steps(left, var)?;
        let literal = parse_json(right).map_err(|err| format!("过滤条件右侧无法解析：{}", err.message))?;
        Ok(Condition::Compare(steps, op, literal))
    } else {
        let steps = parse_relative_steps(body.trim(), var)?;
        Ok(Condition::Truthy(steps))
    }
}

fn parse_filter(input: &str) -> Result<Vec<FilterStep>, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("过滤表达式为空".into());
    }
    let mut parser = FilterParser::new(trimmed);
    parser.parse_path()
}

fn json_number(value: &Json) -> Option<f64> {
    match value {
        Json::Number(text) => text.parse::<f64>().ok(),
        _ => None,
    }
}

fn is_truthy(value: &Json) -> bool {
    match value {
        Json::Null => false,
        Json::Bool(flag) => *flag,
        Json::Number(_) => json_number(value).is_some_and(|number| number != 0.0),
        Json::Str(text) => !text.is_empty(),
        Json::Array(_) | Json::Object(_) => true,
    }
}

fn compare_values(left: &Json, op: CompareOp, right: &Json) -> bool {
    let equality = match (left, right) {
        (Json::Number(_), Json::Number(_)) => json_number(left) == json_number(right),
        _ => left == right,
    };
    match op {
        CompareOp::Eq => equality,
        CompareOp::Ne => !equality,
        CompareOp::Gt | CompareOp::Lt | CompareOp::Ge | CompareOp::Le => {
            let ordering = if let (Some(a), Some(b)) = (json_number(left), json_number(right)) {
                a.partial_cmp(&b)
            } else if let (Json::Str(a), Json::Str(b)) = (left, right) {
                Some(a.cmp(b))
            } else {
                None
            };
            let Some(ordering) = ordering else {
                return false;
            };
            match op {
                CompareOp::Gt => ordering.is_gt(),
                CompareOp::Lt => ordering.is_lt(),
                CompareOp::Ge => ordering.is_ge(),
                CompareOp::Le => ordering.is_le(),
                _ => false,
            }
        }
    }
}

fn apply_steps(value: &Json, steps: &[FilterStep]) -> Result<Json, String> {
    let mut current = value.clone();
    for step in steps {
        current = match step {
            FilterStep::Field(name) => match &current {
                Json::Object(entries) => {
                    if let Some((_, found)) = entries.iter().find(|(key, _)| key == name) {
                        found.clone()
                    } else if name == "length" {
                        Json::Number(entries.len().to_string())
                    } else if name == "__keys__" {
                        Json::Array(entries.iter().map(|(key, _)| Json::Str(key.clone())).collect())
                    } else if name == "__values__" {
                        Json::Array(entries.iter().map(|(_, item)| item.clone()).collect())
                    } else {
                        Json::Null
                    }
                }
                Json::Array(items) => match name.as_str() {
                    "length" => Json::Number(items.len().to_string()),
                    "__keys__" => Json::Array(
                        (0..items.len())
                            .map(|index| Json::Str(index.to_string()))
                            .collect(),
                    ),
                    "__values__" => Json::Array(items.clone()),
                    other => match other.parse::<usize>() {
                        Ok(index) => items.get(index).cloned().unwrap_or(Json::Null),
                        Err(_) => {
                            return Err(format!("无法在数组上读取字段 .{other}"));
                        }
                    },
                },
                Json::Str(text) => match name.as_str() {
                    "length" => Json::Number(text.chars().count().to_string()),
                    other => return Err(format!("无法在字符串上读取字段 .{other}")),
                },
                Json::Null => {
                    return Err(format!("无法读取 null 的字段 .{name}"));
                }
                _ => {
                    return Err(format!("无法读取标量的字段 .{name}"));
                }
            },
            FilterStep::Index(index) => match &current {
                Json::Array(items) => {
                    let len = items.len() as i64;
                    let resolved = if *index < 0 { len + index } else { *index };
                    if resolved < 0 || resolved >= len {
                        Json::Null
                    } else {
                        items[resolved as usize].clone()
                    }
                }
                Json::Object(entries) => {
                    let key = index.to_string();
                    entries
                        .iter()
                        .find(|(name, _)| *name == key)
                        .map(|(_, item)| item.clone())
                        .unwrap_or(Json::Null)
                }
                _ => return Err("只能对数组或对象使用下标访问".into()),
            },
            FilterStep::Map(body) => match &current {
                Json::Array(items) => {
                    let mut mapped = Vec::with_capacity(items.len());
                    for item in items {
                        mapped.push(apply_steps(item, body)?);
                    }
                    Json::Array(mapped)
                }
                _ => return Err("map() 只能用于数组".into()),
            },
            FilterStep::Filter(condition) => match &current {
                Json::Array(items) => {
                    let mut kept = Vec::new();
                    for item in items {
                        let matches = match condition {
                            Condition::Truthy(steps) => is_truthy(&apply_steps(item, steps)?),
                            Condition::Compare(steps, op, literal) => {
                                let left = apply_steps(item, steps)?;
                                compare_values(&left, *op, literal)
                            }
                        };
                        if matches {
                            kept.push(item.clone());
                        }
                    }
                    Json::Array(kept)
                }
                _ => return Err("filter() 只能用于数组".into()),
            },
        };
    }
    Ok(current)
}

fn eval_filter(root: &Json, filter: &str) -> Result<Json, String> {
    let steps = parse_filter(filter)?;
    apply_steps(root, &steps)
}

// ---------------------------------------------------------------------------
// Syntax highlighting
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct LineInfo {
    start: usize,
    text: String,
    runs: Vec<(usize, Hsla)>,
}

fn tokenize_line(line: &str) -> Vec<(usize, Hsla)> {
    let bytes = line.as_bytes();
    let mut runs: Vec<(usize, Hsla)> = Vec::new();
    let push_run = |len: usize, color: Rgba, runs: &mut Vec<(usize, Hsla)>| {
        if len == 0 {
            return;
        }
        let color: Hsla = color.into();
        if let Some(last) = runs.last_mut() {
            if last.1 == color {
                last.0 += len;
                return;
            }
        }
        runs.push((len, color));
    };

    let mut i = 0usize;
    while i < bytes.len() {
        let byte = bytes[i];
        if byte == b'"' {
            let start = i;
            i += 1;
            while i < bytes.len() {
                match bytes[i] {
                    b'\\' => {
                        i += 1;
                        if i < bytes.len() {
                            let ch = line[i..].chars().next().unwrap_or('\\');
                            i += ch.len_utf8();
                        }
                    }
                    b'"' => {
                        i += 1;
                        break;
                    }
                    _ => {
                        let ch = line[i..].chars().next().unwrap_or(' ');
                        i += ch.len_utf8();
                    }
                }
            }
            let mut look = i;
            while look < bytes.len() && (bytes[look] as char).is_whitespace() {
                look += 1;
            }
            let color = if look < bytes.len() && bytes[look] == b':' {
                json_key_color()
            } else {
                json_string_color()
            };
            push_run(i - start, color, &mut runs);
        } else if byte.is_ascii_digit()
            || (byte == b'-' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit())
        {
            let start = i;
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_digit()
                    || matches!(bytes[i], b'.' | b'e' | b'E' | b'+' | b'-'))
            {
                i += 1;
            }
            push_run(i - start, json_number_color(), &mut runs);
        } else if byte.is_ascii_alphabetic() {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word = &line[start..i];
            let color = if matches!(word, "true" | "false" | "null") {
                json_keyword_color()
            } else {
                text_primary()
            };
            push_run(i - start, color, &mut runs);
        } else if matches!(byte, b'{' | b'}' | b'[' | b']' | b',' | b':') {
            push_run(1, json_punct_color(), &mut runs);
            i += 1;
        } else {
            let ch = line[i..].chars().next().unwrap_or(' ');
            let len = ch.len_utf8();
            push_run(len, text_primary(), &mut runs);
            i += len;
        }
    }
    runs
}

fn build_lines(text: &str) -> Vec<LineInfo> {
    let mut lines = Vec::new();
    let mut start = 0usize;
    for segment in text.split('\n') {
        lines.push(LineInfo {
            start,
            text: segment.to_string(),
            runs: tokenize_line(segment),
        });
        start += segment.len() + 1;
    }
    if lines.is_empty() {
        lines.push(LineInfo {
            start: 0,
            text: String::new(),
            runs: Vec::new(),
        });
    }
    lines
}

fn clamp_to_line(text: &str, mut index: usize) -> usize {
    index = index.min(text.len());
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn locate_line(lines: &[LineInfo], cursor: usize) -> (usize, usize) {
    let mut line_idx = 0usize;
    for (index, line) in lines.iter().enumerate() {
        if line.start <= cursor {
            line_idx = index;
        } else {
            break;
        }
    }
    let line = &lines[line_idx];
    let col = clamp_to_line(&line.text, cursor.saturating_sub(line.start));
    (line_idx, col)
}

// ---------------------------------------------------------------------------
// Folding helpers
// ---------------------------------------------------------------------------

/// Map each line index to the last line of the bracket block it opens (if any).
fn compute_folds(text: &str) -> Vec<Option<usize>> {
    let line_count = text.split('\n').count().max(1);
    let mut folds: Vec<Option<usize>> = vec![None; line_count];
    let mut stack: Vec<(usize, char)> = Vec::new();
    let mut line = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for ch in text.chars() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            } else if ch == '\n' {
                line += 1;
            }
            continue;
        }
        match ch {
            '\n' => line += 1,
            '"' => in_string = true,
            '{' | '[' => stack.push((line, ch)),
            '}' | ']' => {
                let expected = if ch == '}' { '{' } else { '[' };
                if let Some((open_line, open_ch)) = stack.pop() {
                    if open_ch == expected && line > open_line {
                        let slot = &mut folds[open_line];
                        if slot.is_none_or(|end| end < line) {
                            *slot = Some(line);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    folds
}

fn visible_rows(
    line_count: usize,
    folds: &[Option<usize>],
    collapsed: &HashSet<usize>,
) -> Vec<usize> {
    let mut rows = Vec::with_capacity(line_count);
    let mut line = 0usize;
    while line < line_count {
        rows.push(line);
        if collapsed.contains(&line) {
            if let Some(Some(end)) = folds.get(line) {
                if *end > line {
                    line = *end + 1;
                    continue;
                }
            }
        }
        line += 1;
    }
    rows
}

// ---------------------------------------------------------------------------
// Icon element (vector icons drawn with PathBuilder)
// ---------------------------------------------------------------------------

const ICON_SIZE: f32 = 20.0;

#[derive(Clone, Copy)]
enum IconKind {
    Braces,
    Fold,
    Unfold,
    Comment,
    Compress,
    Angle,
    Document,
}

struct IconElement {
    kind: IconKind,
    color: Rgba,
}

impl Element for IconElement {
    type RequestLayoutState = ();
    type PrepaintState = Option<Path>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = px(ICON_SIZE).into();
        style.size.height = px(ICON_SIZE).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        build_icon_path(self.kind, bounds)
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        _cx: &mut App,
    ) {
        if let Some(path) = prepaint.take() {
            window.paint_path(path, self.color);
        }
    }
}

/// Invisible 1px element placed after the filter text; it reports the caret
/// position of the JS filter field to the launcher for IME placement.
struct FilterCaretProbe {
    entity: Entity<JsonExtension>,
}

impl Element for FilterCaretProbe {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = px(1.).into();
        style.size.height = px(18.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        _window: &mut Window,
        cx: &mut App,
    ) {
        let _ = self.entity.update(cx, |ext, _| {
            if ext.filter_focused {
                ext.caret_bounds = Some([
                    bounds.left().as_f32(),
                    bounds.top().as_f32(),
                    1.0,
                    bounds.size.height.as_f32(),
                ]);
            }
        });
    }
}

fn stroke_path(width: f32) -> PathBuilder {
    PathBuilder::stroke(px(width)).with_style(PathStyle::Stroke(StrokeOptions {
        line_width: width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        miter_limit: 4.0,
    }))
}

fn rounded_rect_path(
    b: &mut PathBuilder,
    p: impl Fn(f32, f32) -> Point<Pixels>,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    r: f32,
) {
    b.move_to(p(x0 + r, y0));
    b.line_to(p(x1 - r, y0));
    b.curve_to(p(x1, y0 + r), p(x1, y0));
    b.line_to(p(x1, y1 - r));
    b.curve_to(p(x1 - r, y1), p(x1, y1));
    b.line_to(p(x0 + r, y1));
    b.curve_to(p(x0, y1 - r), p(x0, y1));
    b.line_to(p(x0, y0 + r));
    b.curve_to(p(x0 + r, y0), p(x0, y0));
    b.close();
}

fn build_icon_path(kind: IconKind, bounds: Bounds<Pixels>) -> Option<Path> {
    let ox = bounds.left().as_f32();
    let oy = bounds.top().as_f32();
    let scale = 1.22f32;
    let p = |x: f32, y: f32| {
        point(
            px(ox + 10.0 + (x - 10.0) * scale),
            px(oy + 10.0 + (y - 10.0) * scale),
        )
    };

    let b = match kind {
        IconKind::Braces => {
            let mut b = stroke_path(1.9);
            // Left brace
            b.move_to(p(8.2, 2.6));
            b.line_to(p(6.9, 2.6));
            b.curve_to(p(5.8, 3.7), p(5.8, 2.6));
            b.line_to(p(5.8, 7.2));
            b.curve_to(p(4.4, 10.0), p(5.8, 9.3));
            b.curve_to(p(5.8, 12.8), p(5.8, 10.7));
            b.line_to(p(5.8, 15.3));
            b.curve_to(p(6.9, 16.4), p(5.8, 16.4));
            b.line_to(p(8.2, 16.4));
            // Right brace
            b.move_to(p(11.8, 2.6));
            b.line_to(p(13.1, 2.6));
            b.curve_to(p(14.2, 3.7), p(14.2, 2.6));
            b.line_to(p(14.2, 7.2));
            b.curve_to(p(15.6, 10.0), p(14.2, 9.3));
            b.curve_to(p(14.2, 12.8), p(14.2, 10.7));
            b.line_to(p(14.2, 15.3));
            b.curve_to(p(13.1, 16.4), p(14.2, 16.4));
            b.line_to(p(11.8, 16.4));
            b
        }
        IconKind::Fold => {
            let mut b = stroke_path(2.0);
            b.move_to(p(4.8, 5.0));
            b.line_to(p(10.0, 8.9));
            b.line_to(p(15.2, 5.0));
            b.move_to(p(4.8, 15.0));
            b.line_to(p(10.0, 11.1));
            b.line_to(p(15.2, 15.0));
            b
        }
        IconKind::Unfold => {
            let mut b = stroke_path(2.0);
            b.move_to(p(5.2, 6.4));
            b.line_to(p(10.0, 2.6));
            b.line_to(p(14.8, 6.4));
            b.move_to(p(5.2, 13.6));
            b.line_to(p(10.0, 17.4));
            b.line_to(p(14.8, 13.6));
            b
        }
        IconKind::Comment => {
            let mut b = stroke_path(1.8);
            rounded_rect_path(&mut b, p, 3.0, 4.0, 16.8, 14.6, 1.8);
            b.move_to(p(6.6, 8.3));
            b.line_to(p(13.2, 8.3));
            b.move_to(p(6.6, 11.0));
            b.line_to(p(11.2, 11.0));
            b.move_to(p(3.6, 3.0));
            b.line_to(p(16.6, 17.0));
            b
        }
        IconKind::Compress => {
            let mut b = stroke_path(1.8);
            b.move_to(p(10.0, 2.8));
            b.line_to(p(10.0, 6.6));
            b.move_to(p(7.8, 4.5));
            b.line_to(p(10.0, 6.8));
            b.line_to(p(12.2, 4.5));
            b.move_to(p(4.6, 9.4));
            b.line_to(p(15.4, 9.4));
            b.move_to(p(4.6, 11.4));
            b.line_to(p(15.4, 11.4));
            b.move_to(p(10.0, 17.2));
            b.line_to(p(10.0, 13.4));
            b.move_to(p(7.8, 15.5));
            b.line_to(p(10.0, 13.2));
            b.line_to(p(12.2, 15.5));
            b
        }
        IconKind::Angle => {
            let mut b = stroke_path(2.0);
            b.move_to(p(7.6, 4.9));
            b.line_to(p(2.7, 10.0));
            b.line_to(p(7.6, 15.1));
            b.move_to(p(12.4, 4.9));
            b.line_to(p(17.3, 10.0));
            b.line_to(p(12.4, 15.1));
            b
        }
        IconKind::Document => {
            let mut b = PathBuilder::fill();
            b.add_polygon(
                &[
                    p(4.6, 2.4),
                    p(11.9, 2.4),
                    p(15.6, 6.1),
                    p(15.6, 17.6),
                    p(4.6, 17.6),
                ],
                true,
            );
            b.add_polygon(
                &[
                    p(7.0, 9.0),
                    p(13.6, 9.0),
                    p(13.6, 10.8),
                    p(7.0, 10.8),
                ],
                true,
            );
            b.add_polygon(
                &[
                    p(7.0, 12.3),
                    p(11.6, 12.3),
                    p(11.6, 14.1),
                    p(7.0, 14.1),
                ],
                true,
            );
            b
        }
    };
    b.build().ok()
}

// ---------------------------------------------------------------------------
// Editor element
// ---------------------------------------------------------------------------

const LINE_HEIGHT: f32 = 20.0;
const PAD_TOP: f32 = 6.0;
const GUTTER_WIDTH: f32 = 58.0;
const CODE_LEFT: f32 = 62.0;
const CODE_FONT_SIZE: f32 = 13.0;
const NUMBER_FONT_SIZE: f32 = 11.5;
const ESTIMATED_ROWS: usize = 20;

struct JsonEditorElement {
    entity: Entity<JsonExtension>,
    lines: Arc<Vec<LineInfo>>,
    display: Arc<Vec<usize>>,
    folds: Arc<Vec<Option<usize>>>,
    collapsed: Arc<HashSet<usize>>,
    cursor: usize,
    selection: Option<(usize, usize)>,
    scroll: usize,
    editable: bool,
    show_caret: bool,
    accent: Rgba,
}

struct EditorPrepaint {
    hitbox: Hitbox,
    shaped: Rc<Vec<Option<ShapedLine>>>,
    numbers: Rc<Vec<Option<ShapedLine>>>,
    caret: Option<kite_sdk::gpui::PaintQuad>,
    selection: Vec<kite_sdk::gpui::PaintQuad>,
    fold_icons: Vec<(Path, bool)>,
    scroll: usize,
}

impl Element for JsonEditorElement {
    type RequestLayoutState = ();
    type PrepaintState = EditorPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let line_height = px(LINE_HEIGHT);
        let pad_top = px(PAD_TOP);
        let font_size = px(CODE_FONT_SIZE);

        let text_style = window.text_style();
        let mut font = text_style.font();
        font.family = "Consolas".into();
        let mut number_font = font.clone();
        number_font.weight = kite_sdk::gpui::FontWeight::NORMAL;

        let display = self.display.clone();
        let total_rows = display.len();
        let rows = (((bounds.size.height - pad_top * 2.0).as_f32()) / LINE_HEIGHT)
            .floor()
            .max(1.0) as usize;
        let max_scroll = total_rows.saturating_sub(rows);
        let scroll = self.scroll.min(max_scroll);
        let end = (scroll + rows + 1).min(total_rows);

        let (cursor_line, cursor_col) = locate_line(&self.lines, self.cursor);
        let cursor_row = display.iter().position(|&idx| idx == cursor_line);
        let base_x = bounds.left() + px(CODE_LEFT);

        let mut shaped: Vec<Option<ShapedLine>> = Vec::with_capacity(end.saturating_sub(scroll));
        let mut numbers: Vec<Option<ShapedLine>> = Vec::with_capacity(end.saturating_sub(scroll));
        let mut selection_quads: Vec<kite_sdk::gpui::PaintQuad> = Vec::new();
        let mut caret: Option<kite_sdk::gpui::PaintQuad> = None;
        let mut caret_rect: Option<[f32; 4]> = None;
        let mut fold_icons: Vec<(Path, bool)> = Vec::new();

        for row in scroll..end {
            let orig = display[row];
            let line = &self.lines[orig];
            let y = bounds.top() + pad_top + px(((row - scroll) as f32) * LINE_HEIGHT);

            let runs: Vec<TextRun> = if line.text.is_empty() {
                vec![TextRun {
                    len: 0,
                    font: font.clone(),
                    color: text_primary().into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }]
            } else {
                line.runs
                    .iter()
                    .map(|(len, color)| TextRun {
                        len: *len,
                        font: font.clone(),
                        color: *color,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    })
                    .collect()
            };
            let shaped_line =
                window
                    .text_system()
                    .shape_line(line.text.clone().into(), font_size, &runs, None);

            if self.editable {
                if let Some((sel_start, sel_end)) = self.selection {
                    let line_start = line.start;
                    let line_end = line.start + line.text.len();
                    if sel_start < sel_end && sel_start <= line_end && sel_end >= line_start {
                        let local_start =
                            clamp_to_line(&line.text, sel_start.saturating_sub(line_start));
                        let local_end =
                            clamp_to_line(&line.text, sel_end.saturating_sub(line_start));
                        let covers_newline = sel_end > line_end;
                        if local_start < local_end || (covers_newline && local_end == line.text.len())
                        {
                            let x0 = base_x + shaped_line.x_for_index(local_start);
                            let mut x1 = base_x + shaped_line.x_for_index(local_end);
                            if covers_newline && local_end == line.text.len() {
                                x1 = x1.max(x0 + px(6.));
                            }
                            selection_quads.push(fill(
                                Bounds::new(
                                    point(x0, y),
                                    size((x1 - x0).max(px(2.)), line_height),
                                ),
                                rgba(0x264F78CC),
                            ));
                        }
                    }
                }

                if self.show_caret && cursor_row == Some(row) {
                    let x = base_x + shaped_line.x_for_index(cursor_col);
                    caret = Some(fill(
                        Bounds::new(
                            point(x, y + px(2.5)),
                            size(px(1.5), px(LINE_HEIGHT - 5.0)),
                        ),
                        self.accent,
                    ));
                    caret_rect = Some([
                        x.as_f32(),
                        (y + px(2.5)).as_f32(),
                        1.5,
                        LINE_HEIGHT - 5.0,
                    ]);
                }
            }
            shaped.push(Some(shaped_line));

            let label = (orig + 1).to_string();
            let label_runs = [TextRun {
                len: label.len(),
                font: number_font.clone(),
                color: if self.editable && self.show_caret && cursor_row == Some(row) {
                    gutter_active_number_color().into()
                } else {
                    gutter_number_color().into()
                },
                background_color: None,
                underline: None,
                strikethrough: None,
            }];
            let number_line = window.text_system().shape_line(
                label.clone().into(),
                px(NUMBER_FONT_SIZE),
                &label_runs,
                None,
            );
            numbers.push(Some(number_line));

            if let Some(Some(_)) = self.folds.get(orig) {
                let collapsed = self.collapsed.contains(&orig);
                let cx_f = bounds.left().as_f32() + 49.0;
                let cy_f = y.as_f32() + LINE_HEIGHT / 2.0;
                let q = |x: f32, y: f32| point(px(x), px(y));
                let mut b = stroke_path(1.3);
                if collapsed {
                    b.move_to(q(cx_f - 1.6, cy_f - 3.2));
                    b.line_to(q(cx_f + 1.7, cy_f));
                    b.line_to(q(cx_f - 1.6, cy_f + 3.2));
                } else {
                    b.move_to(q(cx_f - 3.2, cy_f - 1.5));
                    b.line_to(q(cx_f, cy_f + 1.7));
                    b.line_to(q(cx_f + 3.2, cy_f - 1.5));
                }
                if let Ok(path) = b.build() {
                    fold_icons.push((path, collapsed));
                }
            }
        }

        if let Some(rect) = caret_rect {
            let _ = self.entity.update(cx, |ext, _| ext.caret_bounds = Some(rect));
        }

        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        EditorPrepaint {
            hitbox,
            shaped: Rc::new(shaped),
            numbers: Rc::new(numbers),
            caret,
            selection: selection_quads,
            fold_icons,
            scroll,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let line_height = px(LINE_HEIGHT);
        let pad_top = px(PAD_TOP);
        let scroll = prepaint.scroll;
        if self.editable {
            window.set_cursor_style(CursorStyle::IBeam, &prepaint.hitbox);
        }
        let shaped = prepaint.shaped.clone();
        let numbers = prepaint.numbers.clone();

        // Gutter separator
        window.paint_quad(fill(
            Bounds::new(
                point(bounds.left() + px(GUTTER_WIDTH), bounds.top()),
                size(px(1.), bounds.size.height),
            ),
            rgb(0x2B2B2B),
        ));

        for (offset, number) in numbers.iter().enumerate() {
            if let Some(number) = number {
                let y = bounds.top() + pad_top + px((offset as f32) * LINE_HEIGHT);
                let _ = number.paint(
                    point(bounds.left() + px(4.), y),
                    line_height,
                    TextAlign::Right,
                    Some(px(30.)),
                    window,
                    cx,
                );
            }
        }

        for (path, _collapsed) in prepaint.fold_icons.drain(..) {
            window.paint_path(path, rgb(0xC5C5C5));
        }

        for quad in prepaint.selection.drain(..) {
            window.paint_quad(quad);
        }

        for (offset, line) in shaped.iter().enumerate() {
            if let Some(line) = line {
                let y = bounds.top() + pad_top + px((offset as f32) * LINE_HEIGHT);
                let _ = line.paint(
                    point(bounds.left() + px(CODE_LEFT), y),
                    line_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
        }

        if let Some(caret) = prepaint.caret.take() {
            window.paint_quad(caret);
        }

        // Mouse click -> caret placement / fold toggle.
        let entity = self.entity.clone();
        let lines = self.lines.clone();
        let display = self.display.clone();
        let folds = self.folds.clone();
        let editable = self.editable;
        let shared_shaped = shaped.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, _window, cx| {
            if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
                return;
            }
            if !bounds.contains(&event.position) {
                return;
            }
            if !editable {
                let _ = entity.update(cx, |ext, cx| ext.focus_editor(cx));
                return;
            }
            let rel_y = (event.position.y - bounds.top() - pad_top).as_f32();
            if rel_y < 0.0 {
                return;
            }
            let row = scroll + (rel_y / LINE_HEIGHT).floor() as usize;
            if row >= display.len() {
                let _ = entity.update(cx, |ext, cx| ext.click_editor_end(cx));
                return;
            }
            let orig = display[row];
            let local_x = (event.position.x - bounds.left()).as_f32();
            if local_x < GUTTER_WIDTH {
                if local_x >= GUTTER_WIDTH - 22.0
                    && folds.get(orig).and_then(|fold| *fold).is_some()
                {
                    let _ = entity.update(cx, |ext, cx| ext.toggle_fold(orig, cx));
                }
                return;
            }
            let col = match shared_shaped.get(row - scroll).and_then(|item| item.as_ref()) {
                Some(shaped_line) => {
                    let x = event.position.x - bounds.left() - px(CODE_LEFT);
                    let raw = if x <= px(0.) {
                        0
                    } else {
                        shaped_line.closest_index_for_x(x)
                    };
                    clamp_to_line(&lines[orig].text, raw)
                }
                None => 0,
            };
            let offset = lines[orig].start + col;
            let _ = entity.update(cx, |ext, cx| ext.click_editor(offset, cx));
        });
    }
}

// ---------------------------------------------------------------------------
// Extension state
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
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

struct JsonExtension {
    host: ExtensionHost,
    text: String,
    lines: Arc<Vec<LineInfo>>,
    folds: Vec<Option<usize>>,
    collapsed: HashSet<usize>,
    cursor: usize,
    sel_anchor: Option<usize>,
    preferred_col: Option<usize>,
    scroll: usize,
    filter: String,
    filter_focused: bool,
    notice: Option<(String, bool)>,
    /// Caret rectangle in window logical pixels, reported to the launcher
    /// through `kite_extension_caret_v1` so the IME candidate window follows.
    caret_bounds: Option<[f32; 4]>,
}

const SAMPLE_JSON: &str = r#"{
  "name": "Kite",
  "version": "0.2.0",
  "description": "原生 GPUI 启动器",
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
    "tags": ["launcher", "gpui", "windows"],
    "maintainer": null
  }
}"#;

const FILTER_PLACEHOLDER: &str =
    "JS 过滤; 示例 \".key.subkey\"、\"[0][1]\"、\".map(x=>x.val)\"";

fn looks_like_json(text: &str) -> bool {
    let trimmed = text.trim();
    (trimmed.starts_with('{') || trimmed.starts_with('[')) && parse_json(trimmed).is_ok()
}

fn looks_like_query(text: &str) -> bool {
    let trimmed = text.trim();
    trimmed.contains('=') && !trimmed.contains('\n')
}

impl JsonExtension {
    fn recompute(&mut self) {
        self.lines = Arc::new(build_lines(&self.text));
        self.folds = compute_folds(&self.text);
        let folds = self.folds.clone();
        self.collapsed
            .retain(|&line| folds.get(line).and_then(|fold| *fold).is_some());
        if self.cursor > self.text.len() {
            self.cursor = self.text.len();
        }
        while self.cursor > 0 && !self.text.is_char_boundary(self.cursor) {
            self.cursor -= 1;
        }
        let rows = visible_rows(self.lines.len(), &self.folds, &self.collapsed);
        self.scroll = self.scroll.min(rows.len().saturating_sub(1));
    }

    fn replace_all(&mut self, text: String) {
        self.text = text;
        self.cursor = 0;
        self.sel_anchor = None;
        self.preferred_col = None;
        self.scroll = 0;
        self.collapsed.clear();
        self.recompute();
    }

    fn selection(&self) -> Option<(usize, usize)> {
        let anchor = self.sel_anchor?;
        if anchor == self.cursor {
            return None;
        }
        Some(if anchor < self.cursor {
            (anchor, self.cursor)
        } else {
            (self.cursor, anchor)
        })
    }

    fn ensure_visible(&mut self) {
        let rows = visible_rows(self.lines.len(), &self.folds, &self.collapsed);
        let (line, _) = locate_line(&self.lines, self.cursor);
        let row = rows
            .iter()
            .position(|&idx| idx == line)
            .or_else(|| rows.iter().rposition(|&idx| idx < line))
            .unwrap_or(0);
        if row < self.scroll {
            self.scroll = row;
        } else if row >= self.scroll + ESTIMATED_ROWS {
            self.scroll = row + 1 - ESTIMATED_ROWS;
        }
    }

    fn normalize_after_fold(&mut self) {
        let rows = visible_rows(self.lines.len(), &self.folds, &self.collapsed);
        let (line, _) = locate_line(&self.lines, self.cursor);
        if !rows.contains(&line) {
            let target_cursor = rows
                .iter()
                .rev()
                .find(|&&idx| idx < line)
                .map(|&idx| {
                    let target = &self.lines[idx];
                    target.start + target.text.len()
                });
            if let Some(target_cursor) = target_cursor {
                self.cursor = target_cursor;
                self.sel_anchor = None;
                self.preferred_col = None;
            }
        }
        self.scroll = self.scroll.min(rows.len().saturating_sub(1));
    }

    fn toggle_fold(&mut self, line_idx: usize, cx: &mut Context<Self>) {
        if !matches!(self.folds.get(line_idx), Some(Some(_))) {
            return;
        }
        if !self.collapsed.remove(&line_idx) {
            self.collapsed.insert(line_idx);
        }
        self.filter_focused = false;
        self.notice = None;
        self.normalize_after_fold();
        self.host.notify(cx);
    }

    fn delete_selection(&mut self) -> bool {
        if let Some((start, end)) = self.selection() {
            self.text.replace_range(start..end, "");
            self.cursor = start;
            self.sel_anchor = None;
            self.preferred_col = None;
            self.recompute();
            true
        } else {
            false
        }
    }

    fn insert_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.notice = None;
        if let Some((start, end)) = self.selection() {
            self.text.replace_range(start..end, "");
            self.cursor = start;
            self.sel_anchor = None;
        }
        self.text.insert_str(self.cursor, text);
        self.cursor += text.len();
        self.preferred_col = None;
        self.recompute();
        self.ensure_visible();
    }

    fn backspace(&mut self) {
        self.notice = None;
        if self.delete_selection() {
            self.ensure_visible();
            return;
        }
        if self.cursor == 0 {
            return;
        }
        let previous = self.text[..self.cursor]
            .char_indices()
            .next_back()
            .map(|(index, _)| index)
            .unwrap_or(0);
        self.text.replace_range(previous..self.cursor, "");
        self.cursor = previous;
        self.preferred_col = None;
        self.recompute();
        self.ensure_visible();
    }

    fn delete_forward(&mut self) {
        self.notice = None;
        if self.delete_selection() {
            self.ensure_visible();
            return;
        }
        if self.cursor >= self.text.len() {
            return;
        }
        let next = self.text[self.cursor..]
            .chars()
            .next()
            .map(|ch| self.cursor + ch.len_utf8())
            .unwrap_or(self.cursor);
        self.text.replace_range(self.cursor..next, "");
        self.preferred_col = None;
        self.recompute();
        self.ensure_visible();
    }

    fn move_left(&mut self, shift: bool) {
        self.preferred_col = None;
        if shift {
            if self.sel_anchor.is_none() {
                self.sel_anchor = Some(self.cursor);
            }
            if self.cursor > 0 {
                let previous = self.text[..self.cursor]
                    .char_indices()
                    .next_back()
                    .map(|(index, _)| index)
                    .unwrap_or(0);
                self.cursor = previous;
            }
        } else if let Some((start, _)) = self.selection() {
            self.cursor = start;
            self.sel_anchor = None;
        } else if self.cursor > 0 {
            let previous = self.text[..self.cursor]
                .char_indices()
                .next_back()
                .map(|(index, _)| index)
                .unwrap_or(0);
            self.cursor = previous;
        }
        self.ensure_visible();
    }

    fn move_right(&mut self, shift: bool) {
        self.preferred_col = None;
        if shift {
            if self.sel_anchor.is_none() {
                self.sel_anchor = Some(self.cursor);
            }
            if self.cursor < self.text.len() {
                let next = self.text[self.cursor..]
                    .chars()
                    .next()
                    .map(|ch| self.cursor + ch.len_utf8())
                    .unwrap_or(self.cursor);
                self.cursor = next;
            }
        } else if let Some((_, end)) = self.selection() {
            self.cursor = end;
            self.sel_anchor = None;
        } else if self.cursor < self.text.len() {
            let next = self.text[self.cursor..]
                .chars()
                .next()
                .map(|ch| self.cursor + ch.len_utf8())
                .unwrap_or(self.cursor);
            self.cursor = next;
        }
        self.ensure_visible();
    }

    fn move_vertical(&mut self, delta: i32) {
        self.sel_anchor = None;
        let rows = visible_rows(self.lines.len(), &self.folds, &self.collapsed);
        if rows.is_empty() {
            return;
        }
        let (line_idx, col_bytes) = locate_line(&self.lines, self.cursor);
        let col_bytes = col_bytes.min(self.lines[line_idx].text.len());
        let col_chars = self.lines[line_idx].text[..col_bytes].chars().count();
        let preferred = *self.preferred_col.get_or_insert(col_chars);
        let row = rows.iter().position(|&idx| idx == line_idx).unwrap_or(0);
        let target_row = (row as i32 + delta).clamp(0, rows.len() as i32 - 1) as usize;
        let target = rows[target_row];
        let target_line = &self.lines[target];
        let target_chars = target_line.text.chars().count();
        let col = preferred.min(target_chars);
        let byte_in_line = target_line
            .text
            .char_indices()
            .nth(col)
            .map(|(index, _)| index)
            .unwrap_or(target_line.text.len());
        self.cursor = target_line.start + byte_in_line;
        self.ensure_visible();
    }

    fn move_home(&mut self) {
        self.sel_anchor = None;
        self.preferred_col = None;
        let (line_idx, _) = locate_line(&self.lines, self.cursor);
        self.cursor = self.lines[line_idx].start;
        self.ensure_visible();
    }

    fn move_end(&mut self) {
        self.sel_anchor = None;
        self.preferred_col = None;
        let (line_idx, _) = locate_line(&self.lines, self.cursor);
        let line = &self.lines[line_idx];
        self.cursor = line.start + line.text.len();
        self.ensure_visible();
    }

    fn select_all(&mut self) {
        self.sel_anchor = Some(0);
        self.cursor = self.text.len();
        self.preferred_col = None;
    }

    fn copy_selection_or_all(&mut self, cx: &mut Context<Self>) {
        let content = match self.selection() {
            Some((start, end)) => self.text[start..end].to_string(),
            None => self.text.clone(),
        };
        if content.is_empty() {
            return;
        }
        self.host.copy_to_clipboard(cx, content);
        self.notice = Some(("已复制到剪贴板".into(), false));
    }

    fn cut_selection(&mut self, cx: &mut Context<Self>) {
        if let Some((start, end)) = self.selection() {
            let content = self.text[start..end].to_string();
            self.host.copy_to_clipboard(cx, content);
            self.delete_selection();
            self.notice = Some(("已剪切到剪贴板".into(), false));
            self.ensure_visible();
        }
    }

    fn click_editor(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.filter_focused = false;
        self.filter.clear();
        self.notice = None;
        self.sel_anchor = None;
        self.preferred_col = None;
        self.cursor = clamp_to_line(&self.text, offset);
        self.ensure_visible();
        self.host.notify(cx);
    }

    fn click_editor_end(&mut self, cx: &mut Context<Self>) {
        self.filter_focused = false;
        self.filter.clear();
        self.notice = None;
        self.sel_anchor = None;
        self.preferred_col = None;
        self.cursor = self.text.len();
        self.ensure_visible();
        self.host.notify(cx);
    }

    fn focus_editor(&mut self, cx: &mut Context<Self>) {
        self.filter.clear();
        self.filter_focused = false;
        self.notice = None;
        self.sel_anchor = None;
        self.host.notify(cx);
    }

    fn handle_filter_input(&mut self, kind: u32, text: &str, cx: &mut Context<Self>) {
        match kind {
            INPUT_TEXT => {
                let single_line = text.replace(['\n', '\r'], " ");
                self.filter.push_str(&single_line);
                self.notice = None;
            }
            INPUT_BACKSPACE => {
                if self.filter.pop().is_none() {
                    self.filter_focused = false;
                    self.notice = None;
                }
            }
            INPUT_PASTE => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    let single_line = text.replace(['\n', '\r'], " ");
                    self.filter.push_str(&single_line);
                }
            }
            INPUT_COPY => {
                if !self.filter.is_empty() {
                    self.host.copy_to_clipboard(cx, self.filter.clone());
                    self.notice = Some(("已复制过滤表达式".into(), false));
                }
            }
            INPUT_CUT => {
                if !self.filter.is_empty() {
                    let filter = std::mem::take(&mut self.filter);
                    self.host.copy_to_clipboard(cx, filter);
                    self.notice = Some(("已剪切过滤表达式".into(), false));
                }
            }
            INPUT_ENTER => {
                self.filter_focused = false;
            }
            _ => {}
        }
    }

    fn on_input_event(&mut self, kind: u32, text: &str, cx: &mut Context<Self>) {
        if self.filter_focused {
            self.handle_filter_input(kind, text, cx);
            return;
        }
        if !self.filter.is_empty() {
            self.filter.clear();
        }
        match kind {
            INPUT_TEXT => {
                let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
                self.insert_text(&normalized);
            }
            INPUT_ENTER => self.insert_text("\n"),
            INPUT_BACKSPACE => self.backspace(),
            INPUT_DELETE => self.delete_forward(),
            INPUT_LEFT => self.move_left(false),
            INPUT_RIGHT => self.move_right(false),
            INPUT_SELECT_LEFT => self.move_left(true),
            INPUT_SELECT_RIGHT => self.move_right(true),
            INPUT_UP => self.move_vertical(-1),
            INPUT_DOWN => self.move_vertical(1),
            INPUT_HOME => self.move_home(),
            INPUT_END => self.move_end(),
            INPUT_SELECT_ALL => self.select_all(),
            INPUT_PASTE => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
                    self.insert_text(&normalized);
                }
            }
            INPUT_COPY => self.copy_selection_or_all(cx),
            INPUT_CUT => self.cut_selection(cx),
            _ => {}
        }
    }

    fn parse_error_notice(error: &JsonError) -> (String, bool) {
        (format!("JSON 解析失败：{}", error.display()), true)
    }

    fn apply_json_transform(&mut self, ok_message: &str, transform: impl Fn(&Json) -> String) {
        match parse_json(&self.text) {
            Ok(value) => {
                let transformed = transform(&value);
                self.replace_all(transformed);
                self.notice = Some((ok_message.to_string(), false));
            }
            Err(error) => {
                self.notice = Some(Self::parse_error_notice(&error));
            }
        }
    }

    fn copy_with<F: Fn(&Json) -> String>(
        &mut self,
        cx: &mut Context<Self>,
        ok_message: &str,
        render: F,
    ) {
        match parse_json(&self.text) {
            Ok(value) => {
                let content = render(&value);
                self.host.copy_to_clipboard(cx, content);
                self.notice = Some((ok_message.to_string(), false));
            }
            Err(error) => {
                self.notice = Some(Self::parse_error_notice(&error));
            }
        }
    }

    fn run_tool(&mut self, action: ToolAction, cx: &mut Context<Self>) {
        match action {
            ToolAction::Format => {
                self.apply_json_transform("已格式化 JSON", |value| format_pretty(value, 2));
            }
            ToolAction::CollapseAll => {
                for (line, fold) in self.folds.iter().enumerate() {
                    if fold.is_some() {
                        self.collapsed.insert(line);
                    }
                }
                self.filter_focused = false;
                self.normalize_after_fold();
                self.notice = None;
            }
            ToolAction::ExpandAll => {
                self.collapsed.clear();
                self.filter_focused = false;
                self.normalize_after_fold();
                self.notice = None;
            }
            ToolAction::StripComments => {
                let stripped = strip_json_comments(&self.text);
                match parse_json(&stripped) {
                    Ok(value) => {
                        let pretty = format_pretty(&value, 2);
                        self.replace_all(pretty);
                        self.notice = Some(("已去除注释".into(), false));
                    }
                    Err(error) => {
                        self.replace_all(stripped);
                        self.notice = Some(Self::parse_error_notice(&error));
                    }
                }
            }
            ToolAction::MinifyCopy => {
                self.copy_with(cx, "已复制压缩 JSON", format_minified);
            }
            ToolAction::MinifyQuoteCopy => {
                self.copy_with(cx, "已复制压缩转义 JSON", |value| {
                    let minified = format_minified(value);
                    let quoted = escape_as_json_string(&minified);
                    if quoted.len() >= 2 {
                        quoted[1..quoted.len() - 1].to_string()
                    } else {
                        quoted
                    }
                });
            }
            ToolAction::XmlCopy => {
                self.copy_with(cx, "已复制转换 XML", json_to_xml);
            }
            ToolAction::TsCopy => {
                self.copy_with(cx, "已复制转换 TypeScript", json_to_typescript);
            }
        }
        self.host.notify(cx);
    }

    fn icon(kind: IconKind) -> IconElement {
        IconElement {
            kind,
            color: icon_color(),
        }
    }

    fn icon_button(
        id: &'static str,
        icon: impl IntoElement + 'static,
        action: ToolAction,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(SharedString::from(format!("json-icon-{id}")))
            .w(px(36.))
            .h(px(38.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .bg(bar_bg())
            .cursor_pointer()
            .hover(|style| style.bg(rgb(0x3C3D40)))
            .active(|style| style.bg(rgb(0x28292B)))
            .child(icon)
            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                this.run_tool(action, cx);
            }))
    }
}

impl Extension for JsonExtension {
    fn new(cx: &mut Context<Self>, host: &ExtensionHost) -> Self {
        let keyword = host.keyword().to_lowercase();
        let args = host.args().trim().to_string();
        let clipboard = cx.read_from_clipboard().and_then(|item| item.text());

        let mut text = String::new();
        let mut notice: Option<(String, bool)> = None;

        if keyword.starts_with("urlparams") {
            let source = if !args.is_empty() {
                args
            } else if let Some(clip) = clipboard.filter(|clip| looks_like_query(clip)) {
                clip
            } else {
                String::new()
            };
            if source.is_empty() {
                notice = Some(("输入 a=1&b=2 形式的 URL 参数后自动转换".into(), false));
            } else {
                match url_params_to_json(&source) {
                    Ok((value, count)) => {
                        text = format_pretty(&value, 2);
                        notice = Some((format!("已转换 {count} 个 URL 参数"), false));
                    }
                    Err(error) => {
                        text = source;
                        notice = Some((error, true));
                    }
                }
            }
        } else {
            let from_args = !args.is_empty();
            let source = if from_args {
                Some(args)
            } else if let Some(clip) = clipboard.filter(|clip| looks_like_json(clip)) {
                Some(clip)
            } else {
                None
            };
            match source {
                Some(raw) => match parse_json(&raw) {
                    Ok(value) => {
                        text = format_pretty(&value, 2);
                        notice = Some(("已自动格式化输入的 JSON".into(), false));
                    }
                    Err(error) => {
                        text = raw;
                        notice = Some((format!("JSON 解析失败：{}", error.display()), true));
                    }
                },
                None => {
                    text = SAMPLE_JSON.to_string();
                }
            }
        }

        let lines = Arc::new(build_lines(&text));
        let folds = compute_folds(&text);
        let cursor = if keyword.starts_with("urlparams") {
            text.len()
        } else {
            0
        };
        Self {
            host: host.clone(),
            text,
            lines,
            folds,
            collapsed: HashSet::new(),
            cursor,
            sel_anchor: None,
            preferred_col: None,
            scroll: 0,
            filter: String::new(),
            filter_focused: false,
            notice,
            caret_bounds: None,
        }
    }

    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let filter_trimmed = self.filter.trim().to_string();
        let preview: Option<Result<String, String>> = if filter_trimmed.is_empty() {
            None
        } else {
            Some(match parse_json(&self.text) {
                Ok(value) => eval_filter(&value, &filter_trimmed)
                    .map(|result| format_pretty(&result, 2)),
                Err(error) => Err(format!("JSON 解析失败：{}", error.display())),
            })
        };
        let (display_lines, editable, preview_error) = match &preview {
            Some(Ok(formatted)) => (Arc::new(build_lines(formatted)), false, None),
            Some(Err(error)) => (self.lines.clone(), false, Some(error.clone())),
            None => (self.lines.clone(), true, None),
        };

        let rows: Arc<Vec<usize>> = if editable {
            Arc::new(visible_rows(
                display_lines.len(),
                &self.folds,
                &self.collapsed,
            ))
        } else {
            Arc::new((0..display_lines.len()).collect())
        };
        let folds: Arc<Vec<Option<usize>>> = if editable {
            Arc::new(self.folds.clone())
        } else {
            Arc::new(vec![None; display_lines.len()])
        };
        let collapsed: Arc<HashSet<usize>> = if editable {
            Arc::new(self.collapsed.clone())
        } else {
            Arc::new(HashSet::new())
        };

        let notice = self
            .notice
            .clone()
            .or_else(|| preview_error.map(|error| (error, true)));
        let selection = self.selection();
        let cursor = self.cursor;
        let scroll = self.scroll.min(rows.len().saturating_sub(1));
        let filter_focused = self.filter_focused;
        let filter_empty = self.filter.is_empty();
        let filter_text = self.filter.clone();

        let editor = JsonEditorElement {
            entity: cx.entity(),
            lines: display_lines,
            display: rows,
            folds,
            collapsed,
            cursor,
            selection,
            scroll,
            editable,
            show_caret: editable && !filter_focused,
            accent: accent(),
        };

        // ---- Bottom bar: `this` | JS filter | icon buttons ----------------
        let filter_display = if filter_empty && !filter_focused {
            FILTER_PLACEHOLDER.to_string()
        } else if filter_focused {
            format!("{filter_text}▏")
        } else {
            filter_text.clone()
        };
        let filter_color = if filter_empty && !filter_focused {
            rgb(0xABABAB)
        } else {
            rgb(0xD8D8D8)
        };

        let bottom = div()
            .h(px(38.))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .child(
                div()
                    .w(px(40.))
                    .h(px(38.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(bar_bg())
                    .text_size(px(12.))
                    .text_color(rgb(0x9B9B9B))
                    .child("this"),
            )
            .child(
                div()
                    .id("json-filter")
                    .flex_1()
                    .min_w(px(0.))
                    .h(px(38.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .bg(filter_bg())
                    .cursor_text()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, _window, cx| {
                            this.filter_focused = true;
                            this.notice = None;
                            this.host.notify(cx);
                        }),
                    )
                    .child(
                        div()
                            .flex_none()
                            .font_family("Consolas")
                            .text_size(px(12.))
                            .text_color(filter_color)
                            .truncate()
                            .child(filter_display),
                    )
                    .child(FilterCaretProbe {
                        entity: cx.entity(),
                    }),
            )
            .child(Self::icon_button(
                "format",
                Self::icon(IconKind::Braces),
                ToolAction::Format,
                cx,
            ))
            .child(Self::icon_button(
                "collapse",
                Self::icon(IconKind::Fold),
                ToolAction::CollapseAll,
                cx,
            ))
            .child(Self::icon_button(
                "expand",
                Self::icon(IconKind::Unfold),
                ToolAction::ExpandAll,
                cx,
            ))
            .child(Self::icon_button(
                "comments",
                Self::icon(IconKind::Comment),
                ToolAction::StripComments,
                cx,
            ))
            .child(div().w(px(1.)).h(px(24.)).flex_none().bg(rgb(0x56575A)))
            .child(Self::icon_button(
                "compress",
                Self::icon(IconKind::Compress),
                ToolAction::MinifyCopy,
                cx,
            ))
            .child(Self::icon_button(
                "quote",
                div()
                    .flex_none()
                    .h(px(28.))
                    .text_size(px(25.))
                    .font_weight(kite_sdk::gpui::FontWeight::BOLD)
                    .text_color(icon_color())
                    .child("”"),
                ToolAction::MinifyQuoteCopy,
                cx,
            ))
            .child(Self::icon_button(
                "xml",
                Self::icon(IconKind::Angle),
                ToolAction::XmlCopy,
                cx,
            ))
            .child(Self::icon_button(
                "ts",
                Self::icon(IconKind::Document),
                ToolAction::TsCopy,
                cx,
            ));

        let mut editor_area = div()
            .id("json-editor-scroll")
            .relative()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .bg(editor_bg())
            .overflow_hidden()
            .on_scroll(cx.listener(
                |this: &mut JsonExtension, event: &ScrollEvent, _window, cx| {
                    let delta = match event.delta {
                        ScrollDelta::Lines(point) => point.y,
                        ScrollDelta::Pixels(point) => point.y.as_f32() / LINE_HEIGHT,
                    };
                    let rows =
                        visible_rows(this.lines.len(), &this.folds, &this.collapsed).len();
                    let max_scroll = rows.saturating_sub(1);
                    let next = (this.scroll as f32 - delta)
                        .round()
                        .clamp(0.0, max_scroll as f32) as usize;
                    if next != this.scroll {
                        this.scroll = next;
                        this.host.notify(cx);
                    }
                },
            ))
            .child(editor);

        if let Some((message, is_error)) = &notice {
            editor_area = editor_area.child(
                div()
                    .absolute()
                    .right(px(12.))
                    .bottom(px(10.))
                    .px(px(10.))
                    .py(px(5.))
                    .bg(rgb(0x252526))
                    .border_1()
                    .border_color(if *is_error {
                        rgba(0xFF8A8A66)
                    } else {
                        rgba(0x34D39966)
                    })
                    .text_size(px(11.5))
                    .text_color(if *is_error { danger() } else { success() })
                    .child(message.clone()),
            );
        }

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(editor_bg())
            .child(editor_area)
            .child(bottom)
    }
}

export_extension! {
    extension: JsonExtension,
    id: "kite.json",
    name: "JSON 编辑器",
    version: "0.1.2",
    author: "Kite",
    description: "JSON 格式化处理：格式化、折叠/展开、去注释、压缩复制、转 XML/TypeScript 与路径过滤",
    icon: "icons/code.svg",
    accent: AMBER,
    commands: [
        {
            keyword: "json",
            keywords: "jsoneditor,json编辑器,json格式化,格式化json,jsonformat,json工具,jsongj,gj",
            title: "JSON 编辑器",
            subtitle: "格式化、压缩复制、转换与路径过滤",
            icon: "icons/code.svg",
            accent: AMBER,
        },
        {
            keyword: "urlparams2json",
            keywords: "urlparams,url参数转json,url参数,params2json,query2json,参数转json",
            title: "URL Params 转 JSON",
            subtitle: "将 a=1&b=2 形式的 URL 参数转换为 JSON",
            icon: "icons/link.svg",
            accent: AMBER,
        }
    ],
}

// ---------------------------------------------------------------------------
// Keyboard / text input bridge
// ---------------------------------------------------------------------------
//
// The launcher invokes `kite_extension_input_v1` on the instance pointer it
// received from `HostView` whenever the extension is open. The macro-generated
// `__KiteInstance` (from `export_extension!` above) owns the extension entity,
// which lets this shim update it without changing the published SDK ABI.

#[unsafe(no_mangle)]
pub extern "C" fn kite_extension_input_v1(
    instance: *mut std::ffi::c_void,
    kind: u32,
    text_ptr: *const u8,
    text_len: usize,
    cx: &mut App,
) {
    if instance.is_null() {
        return;
    }
    let text = if text_ptr.is_null() || text_len == 0 {
        String::new()
    } else {
        // SAFETY: the launcher passes a pointer to a UTF-8 string that lives
        // for the duration of this call.
        let bytes = unsafe { std::slice::from_raw_parts(text_ptr, text_len) };
        String::from_utf8_lossy(bytes).into_owned()
    };
    // SAFETY: the instance pointer is created by `__kite_create` and stays
    // valid while the host view is alive.
    let instance = unsafe { &*(instance as *const __KiteInstance) };
    let host = instance._host.clone();
    instance.entity.update(cx, |ext, cx| {
        ext.on_input_event(kind, &text, cx);
    });
    host.notify(cx);
}

/// Report the caret rectangle (window logical pixels) to the launcher so the
/// IME candidate window is shown next to it. Returns false when unknown.
#[unsafe(no_mangle)]
pub extern "C" fn kite_extension_caret_v1(
    instance: *mut std::ffi::c_void,
    cx: &mut App,
    out: *mut [f32; 4],
) -> bool {
    if instance.is_null() || out.is_null() {
        return false;
    }
    // SAFETY: the instance pointer is created by `__kite_create` and stays
    // valid while the host view is alive; `out` is a valid 4-float buffer.
    let instance = unsafe { &*(instance as *const __KiteInstance) };
    let rect = instance.entity.read(cx).caret_bounds;
    match rect {
        Some(rect) => {
            unsafe { *out = rect };
            true
        }
        None => false,
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_formats_preserving_key_order() {
        let input = r#"{"b":1,"a":[true,null,"x"]}"#;
        let value = parse_json(input).unwrap();
        assert_eq!(
            format_pretty(&value, 2),
            "{\n  \"b\": 1,\n  \"a\": [\n    true,\n    null,\n    \"x\"\n  ]\n}"
        );
        assert_eq!(format_minified(&value), r#"{"b":1,"a":[true,null,"x"]}"#);
    }

    #[test]
    fn sorts_keys_recursively() {
        let value = parse_json(r#"{"b":1,"a":{"d":2,"c":3}}"#).unwrap();
        assert_eq!(
            format_minified(&sort_json(&value)),
            r#"{"a":{"c":3,"d":2},"b":1}"#
        );
    }

    #[test]
    fn reports_parse_errors_with_position() {
        let error = parse_json("{\n  \"a\": 1,\n}").unwrap_err();
        assert!(error.message.contains("多余的逗号"), "{}", error.message);
        assert_eq!(error.line, 3);
    }

    #[test]
    fn unicode_escapes_decode() {
        let value = parse_json(r#""\u4f60\u597d \ud83d\ude00""#).unwrap();
        assert_eq!(value, Json::Str("你好 😀".into()));
    }

    #[test]
    fn escape_and_unescape_roundtrip() {
        let original = "{\"a\":1}\n第二行\t\"quoted\"";
        let escaped = escape_as_json_string(original);
        assert!(escaped.starts_with('"') && escaped.ends_with('"'));
        assert_eq!(unescape_text(&escaped).unwrap(), original);
        assert_eq!(unescape_text(r"a\nb").unwrap(), "a\nb");
    }

    #[test]
    fn url_params_nested_and_repeated() {
        let (value, count) = url_params_to_json("?a=1&b=hello+world&a=2&user[name]=kite&list[]=x&list[]=y").unwrap();
        assert_eq!(count, 6);
        let minified = format_minified(&value);
        assert!(minified.contains(r#""a":["1","2"]"#), "{minified}");
        assert!(minified.contains(r#""b":"hello world""#), "{minified}");
        assert!(minified.contains(r#""user":{"name":"kite"}"#), "{minified}");
        assert!(minified.contains(r#""list":["x","y"]"#), "{minified}");
        let (encoded, _) = url_params_to_json("name=%E4%BD%A0%E5%A5%BD").unwrap();
        assert_eq!(format_minified(&encoded), r#"{"name":"你好"}"#);
    }

    #[test]
    fn filter_paths_and_map_filter() {
        let root = parse_json(
            r#"{"key":{"subkey":[10,20]},"items":[{"name":"a","active":true,"val":1},{"name":"b","active":false,"val":2}]}"#,
        )
        .unwrap();
        assert_eq!(format_minified(&eval_filter(&root, ".key.subkey").unwrap()), "[10,20]");
        assert_eq!(format_minified(&eval_filter(&root, ".key.subkey.[1]").unwrap()), "20");
        assert_eq!(format_minified(&eval_filter(&root, ".key.subkey[0]").unwrap()), "10");
        assert_eq!(
            format_minified(&eval_filter(&root, ".items.map(x => x.name)").unwrap()),
            r#"["a","b"]"#
        );
        assert_eq!(
            format_minified(&eval_filter(&root, ".items.filter(x => x.active == true).length").unwrap()),
            "1"
        );
        assert_eq!(format_minified(&eval_filter(&root, ".items[1].val").unwrap()), "2");
        assert_eq!(format_minified(&eval_filter(&root, ".missing").unwrap()), "null");
        assert!(eval_filter(&root, ".items.map(x => x.val + 1)").is_err());
    }

    #[test]
    fn highlight_runs_cover_line() {
        let line = r#"{"key": "value", "n": 12, "ok": true}"#;
        let runs = tokenize_line(line);
        let total: usize = runs.iter().map(|(len, _)| *len).sum();
        assert_eq!(total, line.len());
    }

    #[test]
    fn line_index_maps_cursor() {
        let lines = build_lines("ab\ncd\n");
        assert_eq!(locate_line(&lines, 0), (0, 0));
        assert_eq!(locate_line(&lines, 2), (0, 2));
        assert_eq!(locate_line(&lines, 4), (1, 1));
        assert_eq!(locate_line(&lines, 6), (2, 0));
    }

    #[test]
    fn strips_comments_outside_strings() {
        let dirty = "{\n  // line comment\n  \"a\": 1, /* block */\n  \"b\": \"http://x/*y*/\"\n}";
        let stripped = strip_json_comments(dirty);
        let value = parse_json(&stripped).unwrap();
        assert_eq!(
            format_minified(&value),
            r#"{"a":1,"b":"http://x/*y*/"}"#
        );
    }

    #[test]
    fn converts_json_to_xml() {
        let value = parse_json(
            r##"{"name":"Kite","tags":["a","b"],"user":{"@id":"1","#text":"hi"}}"##,
        )
        .unwrap();
        let xml = json_to_xml(&value);
        assert!(xml.contains("<name>Kite</name>"), "{xml}");
        assert!(xml.contains("<tags>a</tags>\n  <tags>b</tags>"), "{xml}");
        assert!(xml.contains("<user id=\"1\">hi</user>"), "{xml}");
        let array = parse_json(r#"[{"id":1},{"id":2}]"#).unwrap();
        let xml = json_to_xml(&array);
        assert_eq!(xml.matches("<element>").count(), 2, "{xml}");
    }

    #[test]
    fn converts_json_to_typescript() {
        let value = parse_json(
            r#"{"name":"Kite","stars":128,"enabled":true,"tags":["a"],"extensions":[{"id":"kite.json","enabled":true}]}"#,
        )
        .unwrap();
        let ts = json_to_typescript(&value);
        assert!(ts.contains("interface RootObject {"), "{ts}");
        assert!(ts.contains("name: string;"), "{ts}");
        assert!(ts.contains("stars: number;"), "{ts}");
        assert!(ts.contains("enabled: boolean;"), "{ts}");
        assert!(ts.contains("tags: string[];"), "{ts}");
        assert!(ts.contains("extensions: Extensions[];"), "{ts}");
        assert!(ts.contains("interface Extensions {"), "{ts}");
    }

    #[test]
    fn folds_and_visible_rows() {
        let text = "{\n  \"a\": {\n    \"b\": 1\n  },\n  \"c\": [\n    1\n  ]\n}";
        let folds = compute_folds(text);
        assert_eq!(folds[0], Some(7));
        assert_eq!(folds[1], Some(3));
        assert_eq!(folds[4], Some(6));
        let mut collapsed = HashSet::new();
        assert_eq!(visible_rows(8, &folds, &collapsed), vec![0, 1, 2, 3, 4, 5, 6, 7]);
        collapsed.insert(1);
        assert_eq!(visible_rows(8, &folds, &collapsed), vec![0, 1, 4, 5, 6, 7]);
        collapsed.insert(0);
        assert_eq!(visible_rows(8, &folds, &collapsed), vec![0]);
    }
}
