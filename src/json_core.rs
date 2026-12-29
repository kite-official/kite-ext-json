//! 纯 Rust 的 JSON 模型与变换逻辑（不依赖任何 UI 框架，可直接单元测试）。
//!
//! 覆盖：保序 JSON 解析（错误带行列号）、格式化 / 压缩、去注释、转义、JSON → XML、
//! JSON → TypeScript、URL 参数 → JSON（嵌套 key / 重复 key）、JS 风格路径过滤子集。

// ---------------------------------------------------------------------------
// JSON model (order-preserving)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Json {
    Null,
    Bool(bool),
    Number(String),
    Str(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

#[derive(Debug)]
pub(crate) struct JsonError {
    pub(crate) message: String,
    pub(crate) line: usize,
    pub(crate) col: usize,
}

impl JsonError {
    pub(crate) fn display(&self) -> String {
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

pub(crate) fn parse_json(input: &str) -> Result<Json, JsonError> {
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

pub(crate) fn format_pretty(value: &Json, indent: usize) -> String {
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

pub(crate) fn format_minified(value: &Json) -> String {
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

pub(crate) fn escape_as_json_string(text: &str) -> String {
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
pub(crate) fn strip_json_comments(text: &str) -> String {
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

pub(crate) fn json_to_xml(value: &Json) -> String {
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

pub(crate) fn json_to_typescript(value: &Json) -> String {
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

pub(crate) fn url_params_to_json(input: &str) -> Result<(Json, usize), String> {
    let trimmed = input.trim().trim_start_matches('?').trim();
    if trimmed.is_empty() {
        return Err("请输入 URL 参数，例如 a=1&b=2".into());
    }
    let mut root = Json::Object(Vec::new());
    let mut count = 0usize;
    let mut budget = 65_536usize;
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
        if segments.len() > 48 || count >= 4096 {
            return Err("URL 参数过多或嵌套过深".into());
        }
        for segment in &segments {
            let cost = match segment {
                ParamSegment::Index(i) => i.saturating_add(1),
                _ => 1,
            };
            budget = budget.checked_sub(cost).ok_or("URL 参数数组过大")?;
        }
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

pub(crate) fn eval_filter(root: &Json, filter: &str) -> Result<Json, String> {
    let steps = parse_filter(filter)?;
    apply_steps(root, &steps)
}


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
}
