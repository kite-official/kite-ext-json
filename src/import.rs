use crate::json_core::{format_pretty, url_params_to_json};
use serde_json::{Map, Value};

// A single element becomes a scalar unless attributes or child elements require
// an object. Use the same @ and #text conventions as the XML exporter.
fn element(node: roxmltree::Node<'_, '_>, depth: usize) -> Option<Value> {
    if depth > 48 {
        return None;
    }
    let mut fields = Map::new();
    for attr in node.attributes() {
        fields.insert(format!("@{}", attr.name()), attr.value().into());
    }
    let mut text = String::new();
    for child in node.children() {
        if child.is_text() {
            text.push_str(child.text()?);
        } else if child.is_element() {
            let key = child.tag_name().name();
            let value = element(child, depth + 1)?;
            match fields.get_mut(key) {
                Some(Value::Array(values)) => values.push(value),
                Some(old) => *old = Value::Array(vec![old.take(), value]),
                None => {
                    fields.insert(key.into(), value);
                }
            }
        }
    }
    if fields.is_empty() {
        return Some(text.into());
    }
    if !text.trim().is_empty() {
        fields.insert("#text".into(), text.into());
    }
    Some(Value::Object(fields))
}

pub fn convert(input: &str) -> Option<(String, &'static str)> {
    let s = input.trim();
    if s.is_empty() || s.len() > 1024 * 1024 || s.starts_with(['{', '[', '"']) {
        return None;
    }
    let (value, kind) = if s.starts_with('<') {
        let opts = roxmltree::ParsingOptions {
            nodes_limit: 50_000,
            ..Default::default()
        };
        let doc = roxmltree::Document::parse_with_options(s, opts).ok()?;
        let root = doc.root_element();
        let mut fields = Map::new();
        fields.insert(root.tag_name().name().into(), element(root, 0)?);
        (Value::Object(fields), "XML")
    } else if s.starts_with("- ") || s.starts_with("---\n") || s.contains(": ") || s.contains(":\n")
    {
        let value: Value = yaml_serde::from_str(s).ok()?;
        if !value.is_object() && !value.is_array() {
            return None;
        }
        (value, "YAML")
    } else {
        let params = if s.starts_with("http://") || s.starts_with("https://") {
            s.split_once('?')?.1.split('#').next()?
        } else {
            s.trim_start_matches('?')
        };
        if params.contains(char::is_whitespace)
            || !params.split('&').all(|p| {
                p.split_once('=')
                    .is_some_and(|(key, _)| !key.is_empty() && !key.contains([':', '/', '<', '>']))
            })
        {
            return None;
        }
        return Some((
            format_pretty(&url_params_to_json(params).ok()?.0, 2),
            "URL 参数",
        ));
    };
    Some((serde_json::to_string_pretty(&value).ok()?, kind))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn read(s: &str) -> Value {
        serde_json::from_str(&convert(s).unwrap().0).unwrap()
    }
    #[test]
    fn nested_documents() {
        let v = read("<r id='7'><a>一</a><a>二</a></r>");
        assert_eq!(v["r"]["@id"], "7");
        assert_eq!(v["r"]["a"][1], "二");
        assert_eq!(read("a:\n  - 1\n  - 2")["a"][1], 2);
        assert_eq!(
            read("https://example.org/?a=hello+world&b=2#x")["a"],
            "hello world"
        );
    }
    #[test]
    fn leave_ambiguous_or_invalid_input_untouched() {
        for s in [
            "hello",
            "42",
            "{invalid}",
            "<x>",
            "foo[999999999]=x",
            "a = 3",
            "https://example.org",
        ] {
            assert!(convert(s).is_none(), "{s}");
        }
    }
}
