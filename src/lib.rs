//! Kite 扩展：JSON 编辑器（复刻 uTools JSON 编辑器）。
//!
//! 功能：
//! * 带行号与语法高亮的原生 JSON 文本编辑器（插入、删除、方向键、选区、复制/粘贴）；
//! * 工具栏：格式化、压缩、排序、转义、去转义、复制、清空；
//! * 路径过滤（JS 过滤子集）：`.key.subkey`、`.[0][1]`、`.items.map(x => x.name)`、
//!   `.items.filter(x => x.active == true).length` 等；
//! * 附加命令 `urlparams2json`：把 `a=1&b[c]=2` 形式的 URL 参数转换为 JSON。
//!
//! 键盘/文本输入由启动器通过可选的 `kite_extension_input_v1` 导出转发进来，
//! 这样扩展可以在不升级 ABI 的情况下接收完整的编辑事件。

use kite_sdk::gpui::{
    App, Bounds, ClickEvent, DispatchPhase, Element, ElementId, GlobalElementId, Hsla,
    InspectorElementId, LayoutId, MouseButton, MouseDownEvent, Pixels, Rgba, ScrollDelta,
    ScrollEvent, ShapedLine, SharedString, Style, TextAlign, TextRun, Window, div, fill, point,
    prelude::*, px, relative, rgb, rgba, size,
};
use kite_sdk::prelude::*;
use kite_sdk::{Extension, ExtensionHost, export_extension};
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
fn text_muted() -> Rgba {
    rgb(0x8D96AD)
}
fn text_dim() -> Rgba {
    rgb(0x5F6880)
}
fn white(alpha: u8) -> Rgba {
    rgba((0xFFFFFF << 8) | alpha as u32)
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
    rgb(0xC586C0)
}
fn json_punct_color() -> Rgba {
    rgb(0xB6BDCC)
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

fn unescape_text(text: &str) -> Result<String, String> {
    let trimmed = text.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        if let Ok(Json::Str(decoded)) = parse_json(trimmed) {
            return Ok(decoded);
        }
    }
    unescape_sequences(text)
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
// Editor element
// ---------------------------------------------------------------------------

const LINE_HEIGHT: f32 = 20.0;
const PAD_TOP: f32 = 8.0;
const PAD_LEFT: f32 = 10.0;
const GUTTER_WIDTH: f32 = 46.0;
const CODE_FONT_SIZE: f32 = 13.0;
const ESTIMATED_ROWS: usize = 20;

struct JsonEditorElement {
    entity: Entity<JsonExtension>,
    lines: Arc<Vec<LineInfo>>,
    cursor: usize,
    selection: Option<(usize, usize)>,
    scroll: usize,
    editable: bool,
    show_caret: bool,
    accent: Rgba,
}

struct EditorPrepaint {
    shaped: Rc<Vec<Option<ShapedLine>>>,
    numbers: Rc<Vec<Option<ShapedLine>>>,
    caret: Option<kite_sdk::gpui::PaintQuad>,
    selection: Vec<kite_sdk::gpui::PaintQuad>,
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
        _cx: &mut App,
    ) -> Self::PrepaintState {
        let line_height = px(LINE_HEIGHT);
        let pad_top = px(PAD_TOP);
        let pad_left = px(PAD_LEFT);
        let gutter = px(GUTTER_WIDTH);
        let font_size = px(CODE_FONT_SIZE);

        let text_style = window.text_style();
        let mut font = text_style.font();
        font.family = "Consolas".into();
        let mut number_font = font.clone();

        let rows = (((bounds.size.height - pad_top * 2.0).as_f32()) / LINE_HEIGHT)
            .floor()
            .max(1.0) as usize;
        let max_scroll = self.lines.len().saturating_sub(rows);
        let scroll = self.scroll.min(max_scroll);
        let end = (scroll + rows + 1).min(self.lines.len());

        let (cursor_line, cursor_col) = locate_line(&self.lines, self.cursor);
        let base_x = bounds.left() + pad_left + gutter;

        let mut shaped: Vec<Option<ShapedLine>> = Vec::with_capacity(end - scroll);
        let mut numbers: Vec<Option<ShapedLine>> = Vec::with_capacity(end - scroll);
        let mut selection_quads: Vec<kite_sdk::gpui::PaintQuad> = Vec::new();
        let mut caret: Option<kite_sdk::gpui::PaintQuad> = None;
        number_font.weight = kite_sdk::gpui::FontWeight::NORMAL;

        for line_idx in scroll..end {
            let line = &self.lines[line_idx];
            let y = bounds.top() + pad_top + px(((line_idx - scroll) as f32) * LINE_HEIGHT);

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
                                rgba(0xF59E0B38),
                            ));
                        }
                    }
                }

                if self.show_caret && line_idx == cursor_line {
                    let x = base_x + shaped_line.x_for_index(cursor_col);
                    caret = Some(fill(
                        Bounds::new(
                            point(x, y + px(2.5)),
                            size(px(1.5), px(LINE_HEIGHT - 5.0)),
                        ),
                        self.accent,
                    ));
                }
            }
            shaped.push(Some(shaped_line));

            let label = (line_idx + 1).to_string();
            let label_runs = [TextRun {
                len: label.len(),
                font: number_font.clone(),
                color: if self.editable && self.show_caret && line_idx == cursor_line {
                    text_muted().into()
                } else {
                    text_dim().into()
                },
                background_color: None,
                underline: None,
                strikethrough: None,
            }];
            let number_line = window.text_system().shape_line(
                label.clone().into(),
                px(12.),
                &label_runs,
                None,
            );
            numbers.push(Some(number_line));
        }

        EditorPrepaint {
            shaped: Rc::new(shaped),
            numbers: Rc::new(numbers),
            caret,
            selection: selection_quads,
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
        let pad_left = px(PAD_LEFT);
        let gutter = px(GUTTER_WIDTH);
        let scroll = prepaint.scroll;
        let shaped = prepaint.shaped.clone();
        let numbers = prepaint.numbers.clone();

        for (offset, number) in numbers.iter().enumerate() {
            if let Some(number) = number {
                let y = bounds.top() + pad_top + px((offset as f32) * LINE_HEIGHT);
                let _ = number.paint(
                    point(bounds.left() + pad_left, y),
                    line_height,
                    TextAlign::Right,
                    Some(gutter - px(10.)),
                    window,
                    cx,
                );
            }
        }

        for quad in prepaint.selection.drain(..) {
            window.paint_quad(quad);
        }

        for (offset, line) in shaped.iter().enumerate() {
            if let Some(line) = line {
                let y = bounds.top() + pad_top + px((offset as f32) * LINE_HEIGHT);
                let _ = line.paint(
                    point(bounds.left() + pad_left + gutter, y),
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

        // Mouse click -> caret placement (or leave filter preview on click).
        let entity = self.entity.clone();
        let lines = self.lines.clone();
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
            let row = (rel_y / LINE_HEIGHT).floor() as usize;
            let line_idx = scroll + row;
            if line_idx >= lines.len() {
                let _ = entity.update(cx, |ext, cx| ext.click_editor_end(cx));
                return;
            }
            let col = match shared_shaped.get(row).and_then(|item| item.as_ref()) {
                Some(shaped_line) => {
                    let x = event.position.x - bounds.left() - pad_left - gutter;
                    let raw = if x <= px(0.) {
                        0
                    } else {
                        shaped_line.closest_index_for_x(x)
                    };
                    clamp_to_line(&lines[line_idx].text, raw)
                }
                None => 0,
            };
            let offset = lines[line_idx].start + col;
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
    Minify,
    Sort,
    Escape,
    Unescape,
    Copy,
    Clear,
}

struct JsonExtension {
    host: ExtensionHost,
    text: String,
    lines: Arc<Vec<LineInfo>>,
    cursor: usize,
    sel_anchor: Option<usize>,
    preferred_col: Option<usize>,
    scroll: usize,
    filter: String,
    filter_focused: bool,
    notice: Option<(String, bool)>,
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
        if self.cursor > self.text.len() {
            self.cursor = self.text.len();
        }
        while self.cursor > 0 && !self.text.is_char_boundary(self.cursor) {
            self.cursor -= 1;
        }
        self.scroll = self.scroll.min(self.lines.len().saturating_sub(1));
    }

    fn replace_all(&mut self, text: String) {
        self.text = text;
        self.cursor = 0;
        self.sel_anchor = None;
        self.preferred_col = None;
        self.scroll = 0;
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
        let (line, _) = locate_line(&self.lines, self.cursor);
        if line < self.scroll {
            self.scroll = line;
        } else if line >= self.scroll + ESTIMATED_ROWS {
            self.scroll = line + 1 - ESTIMATED_ROWS;
        }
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
        let (line_idx, col_bytes) = locate_line(&self.lines, self.cursor);
        let col_bytes = col_bytes.min(self.lines[line_idx].text.len());
        let col_chars = self.lines[line_idx].text[..col_bytes].chars().count();
        let preferred = *self.preferred_col.get_or_insert(col_chars);
        let target = (line_idx as i32 + delta).clamp(0, self.lines.len() as i32 - 1) as usize;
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

    fn apply_json_transform(&mut self, ok_message: &str, transform: impl Fn(&Json) -> String) {
        match parse_json(&self.text) {
            Ok(value) => {
                let transformed = transform(&value);
                self.replace_all(transformed);
                self.notice = Some((ok_message.to_string(), false));
            }
            Err(error) => {
                self.notice = Some((format!("JSON 解析失败：{}", error.display()), true));
            }
        }
    }

    fn run_tool(&mut self, action: ToolAction, cx: &mut Context<Self>) {
        match action {
            ToolAction::Format => {
                self.apply_json_transform("已格式化 JSON", |value| format_pretty(value, 2));
            }
            ToolAction::Minify => {
                self.apply_json_transform("已压缩 JSON", format_minified);
            }
            ToolAction::Sort => {
                self.apply_json_transform("已按 Key 排序", |value| format_pretty(&sort_json(value), 2));
            }
            ToolAction::Escape => {
                if self.text.is_empty() {
                    self.notice = Some(("没有可转义的内容".into(), true));
                } else {
                    let escaped = escape_as_json_string(&self.text);
                    self.replace_all(escaped);
                    self.notice = Some(("已转义为 JSON 字符串".into(), false));
                }
            }
            ToolAction::Unescape => match unescape_text(&self.text) {
                Ok(decoded) => {
                    self.replace_all(decoded);
                    self.notice = Some(("已去转义".into(), false));
                }
                Err(error) => {
                    self.notice = Some((error, true));
                }
            },
            ToolAction::Copy => {
                self.copy_selection_or_all(cx);
            }
            ToolAction::Clear => {
                self.replace_all(String::new());
                self.notice = None;
            }
        }
        self.host.notify(cx);
    }

    fn tool_button(
        id: &'static str,
        label: &'static str,
        action: ToolAction,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(SharedString::from(format!("json-tool-{id}")))
            .h(px(28.))
            .px(px(10.))
            .rounded(px(6.))
            .flex()
            .items_center()
            .justify_center()
            .bg(white(0x08))
            .border_1()
            .border_color(white(0x14))
            .text_size(px(12.))
            .font_weight(kite_sdk::gpui::FontWeight::MEDIUM)
            .text_color(text_muted())
            .cursor_pointer()
            .hover(|style| style.bg(white(0x16)).text_color(text_primary()))
            .active(|style| style.opacity(0.8))
            .child(label)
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
        let cursor = if keyword.starts_with("urlparams") {
            text.len()
        } else {
            0
        };
        Self {
            host: host.clone(),
            text,
            lines,
            cursor,
            sel_anchor: None,
            preferred_col: None,
            scroll: 0,
            filter: String::new(),
            filter_focused: false,
            notice,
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
        let notice = self
            .notice
            .clone()
            .or_else(|| preview_error.map(|error| (error, true)));
        let selection = self.selection();
        let cursor = self.cursor;
        let scroll = self.scroll.min(self.lines.len().saturating_sub(1));
        let filter_focused = self.filter_focused;
        let filter_empty = self.filter.is_empty();
        let filter_text = self.filter.clone();
        let line_count = self.lines.len();
        let char_count = self.text.chars().count();

        let (notice_text, notice_color) = match &notice {
            Some((message, true)) => (message.clone(), danger()),
            Some((message, false)) => (message.clone(), success()),
            None => (String::new(), text_dim()),
        };

        // ---- Toolbar -------------------------------------------------------
        let mut toolbar = div()
            .h(px(38.))
            .w_full()
            .flex_none()
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(6.))
            .child(Self::tool_button("format", "格式化", ToolAction::Format, cx))
            .child(Self::tool_button("minify", "压缩", ToolAction::Minify, cx))
            .child(Self::tool_button("sort", "排序", ToolAction::Sort, cx))
            .child(div().w(px(1.)).h(px(18.)).flex_none().bg(white(0x12)))
            .child(Self::tool_button("escape", "转义", ToolAction::Escape, cx))
            .child(Self::tool_button("unescape", "去转义", ToolAction::Unescape, cx))
            .child(div().flex_1());

        if !notice_text.is_empty() {
            toolbar = toolbar.child(
                div()
                    .flex_none()
                    .max_w(px(250.))
                    .truncate()
                    .text_size(px(11.5))
                    .text_color(notice_color)
                    .child(notice_text),
            );
        }
        toolbar = toolbar
            .child(Self::tool_button("copy", "复制", ToolAction::Copy, cx))
            .child(Self::tool_button("clear", "清空", ToolAction::Clear, cx));

        // ---- Editor --------------------------------------------------------
        let editor = JsonEditorElement {
            entity: cx.entity(),
            lines: display_lines,
            cursor,
            selection,
            scroll,
            editable,
            show_caret: editable && !filter_focused,
            accent: accent(),
        };

        // ---- Bottom bar: path filter + counts ------------------------------
        let filter_display = if filter_empty {
            "示例：.key.subkey | .[0][1] | .items.map(x => x.name)".to_string()
        } else if filter_focused {
            format!("{filter_text}▏")
        } else {
            filter_text
        };
        let bottom = div()
            .h(px(34.))
            .w_full()
            .flex_none()
            .px(px(10.))
            .pb(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex_none()
                    .text_size(px(11.))
                    .font_weight(kite_sdk::gpui::FontWeight::SEMIBOLD)
                    .text_color(text_dim())
                    .child("JS 过滤"),
            )
            .child(
                div()
                    .id("json-filter")
                    .flex_1()
                    .min_w(px(0.))
                    .h(px(24.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .bg(white(0x06))
                    .border_1()
                    .border_color(if filter_focused {
                        rgba(0xF59E0B66)
                    } else {
                        white(0x12)
                    })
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
                            .font_family("Consolas")
                            .text_size(px(11.5))
                            .text_color(if filter_empty { text_dim() } else { text_primary() })
                            .truncate()
                            .child(filter_display),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(11.))
                    .text_color(text_dim())
                    .child(format!("{line_count} 行 · {char_count} 字符")),
            );

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x10131A))
            .child(toolbar)
            .child(
                div()
                    .id("json-editor-scroll")
                    .flex_1()
                    .min_h(px(0.))
                    .mx(px(10.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(white(0x14))
                    .bg(rgb(0x14171F))
                    .overflow_hidden()
                    .on_scroll(cx.listener(
                        |this: &mut JsonExtension, event: &ScrollEvent, _window, cx| {
                            let delta = match event.delta {
                                ScrollDelta::Lines(point) => point.y,
                                ScrollDelta::Pixels(point) => point.y.as_f32() / LINE_HEIGHT,
                            };
                            let max_scroll = this.lines.len().saturating_sub(1);
                            let next = (this.scroll as f32 - delta)
                                .round()
                                .clamp(0.0, max_scroll as f32)
                                as usize;
                            if next != this.scroll {
                                this.scroll = next;
                                this.host.notify(cx);
                            }
                        },
                    ))
                    .child(editor),
            )
            .child(bottom)
    }
}

export_extension! {
    extension: JsonExtension,
    id: "kite.json",
    name: "JSON 编辑器",
    version: "0.1.0",
    author: "Kite",
    description: "JSON 格式化处理：格式化、压缩、排序、转义/去转义、路径过滤与 URL Params 转 JSON",
    icon: "icons/code.svg",
    accent: AMBER,
    commands: [
        {
            keyword: "json",
            keywords: "jsoneditor,json编辑器,json格式化,格式化json,jsonformat,json工具,jsongj,gj",
            title: "JSON 编辑器",
            subtitle: "格式化、压缩、排序、转义与路径过滤",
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
}
