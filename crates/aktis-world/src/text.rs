//! Text components (M16): the styled text of signs, read from NBT.
//!
//! Since 1.21.5 a component is stored as NBT: a plain string, a compound
//! `{text, color, bold, …, extra: […]}` or a list (the first element is the parent of the
//! rest). Older saves store the same structure as a JSON string. Both are flattened into
//! [`TextSpan`]s: runs of text with their effective style. Only what Aktis can show is kept:
//! `text`, `translate` (shown as its `fallback`, else the key), `keybind` (the key name), the
//! colour and the five format flags. Scores, selectors and NBT components show nothing.

use std::collections::BTreeMap;

use fastnbt::Value;

/// A run of text with one style.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TextSpan {
    /// The text.
    pub text: String,
    /// Its style.
    pub style: TextStyle,
}

/// A text component's style, after inheritance from its parents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TextStyle {
    /// Colour (sRGB); `None` uses the default colour of where the text is drawn (a sign's
    /// dye colour).
    pub color: Option<[u8; 3]>,
    /// Bold.
    pub bold: bool,
    /// Italic.
    pub italic: bool,
    /// Underlined.
    pub underlined: bool,
    /// Struck through.
    pub strikethrough: bool,
    /// Obfuscated (Aktis draws it as plain text).
    pub obfuscated: bool,
}

/// The text of every span joined (no styles).
pub fn plain_text(spans: &[TextSpan]) -> String {
    spans.iter().map(|s| s.text.as_str()).collect()
}

/// Reads a component stored as NBT (or as a JSON string, before 1.21.5).
pub fn read_component(v: &Value) -> Vec<TextSpan> {
    let mut out = Vec::new();
    flatten(&Node::from_nbt(v), TextStyle::default(), &mut out);
    out.retain(|s| !s.text.is_empty());
    out
}

/// A component tree independent of where it was stored.
#[derive(Debug, Clone, PartialEq)]
enum Node {
    Str(String),
    Bool(bool),
    Num(f64),
    List(Vec<Node>),
    Obj(BTreeMap<String, Node>),
}

impl Node {
    fn from_nbt(v: &Value) -> Self {
        match v {
            Value::String(s) => Self::from_string(s),
            Value::Byte(b) => Self::Num(f64::from(*b)),
            Value::Short(x) => Self::Num(f64::from(*x)),
            Value::Int(x) => Self::Num(f64::from(*x)),
            Value::Long(x) => Self::Num(*x as f64),
            Value::Float(x) => Self::Num(f64::from(*x)),
            Value::Double(x) => Self::Num(*x),
            Value::List(items) => Self::List(items.iter().map(Self::from_nbt_inner).collect()),
            Value::Compound(map) => Self::Obj(
                map.iter()
                    .map(|(k, v)| (k.clone(), Self::from_nbt_inner(v)))
                    .collect(),
            ),
            _ => Self::Str(String::new()),
        }
    }

    /// Like [`Self::from_nbt`], but strings inside a component are always literal text.
    fn from_nbt_inner(v: &Value) -> Self {
        match v {
            Value::String(s) => Self::Str(s.clone()),
            other => Self::from_nbt(other),
        }
    }

    /// A top-level string: JSON (older saves) when it parses as an object, list or string,
    /// else the text itself.
    fn from_string(s: &str) -> Self {
        let t = s.trim_start();
        if t.starts_with(['{', '[', '"'])
            && let Ok(json) = serde_json::from_str::<serde_json::Value>(s)
            && (json.is_object() || json.is_array() || json.is_string())
        {
            return Self::from_json(&json);
        }
        Self::Str(s.to_owned())
    }

    fn from_json(v: &serde_json::Value) -> Self {
        match v {
            serde_json::Value::Null => Self::Str(String::new()),
            serde_json::Value::Bool(b) => Self::Bool(*b),
            serde_json::Value::Number(n) => Self::Num(n.as_f64().unwrap_or(0.0)),
            serde_json::Value::String(s) => Self::Str(s.clone()),
            serde_json::Value::Array(a) => Self::List(a.iter().map(Self::from_json).collect()),
            serde_json::Value::Object(m) => Self::Obj(
                m.iter()
                    .map(|(k, v)| (k.clone(), Self::from_json(v)))
                    .collect(),
            ),
        }
    }

    fn truthy(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            Self::Num(n) => Some(*n != 0.0),
            Self::Str(s) => match s.as_str() {
                "true" => Some(true),
                "false" => Some(false),
                _ => None,
            },
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s),
            _ => None,
        }
    }
}

fn flatten(node: &Node, parent: TextStyle, out: &mut Vec<TextSpan>) {
    match node {
        Node::Str(s) => out.push(TextSpan {
            text: s.clone(),
            style: parent,
        }),
        Node::Num(n) => out.push(TextSpan {
            text: n.to_string(),
            style: parent,
        }),
        Node::Bool(b) => out.push(TextSpan {
            text: b.to_string(),
            style: parent,
        }),
        Node::List(items) => {
            // The first element is the parent of the others: they inherit its style.
            let Some((first, rest)) = items.split_first() else {
                return;
            };
            let style = own_style(first, parent);
            flatten(first, parent, out);
            for item in rest {
                flatten(item, style, out);
            }
        }
        Node::Obj(map) => {
            let style = own_style(node, parent);
            let text = if let Some(t) = map.get("text") {
                match t {
                    Node::Str(s) => s.clone(),
                    Node::Num(n) => n.to_string(),
                    Node::Bool(b) => b.to_string(),
                    _ => String::new(),
                }
            } else if let Some(key) = map.get("translate").and_then(Node::as_str) {
                map.get("fallback")
                    .and_then(Node::as_str)
                    .unwrap_or(key)
                    .to_owned()
            } else if let Some(key) = map.get("keybind").and_then(Node::as_str) {
                key.to_owned()
            } else {
                String::new()
            };
            out.push(TextSpan { text, style });
            if let Some(Node::List(extra)) = map.get("extra") {
                for e in extra {
                    flatten(e, style, out);
                }
            }
        }
    }
}

/// The style a node sets on top of `parent` (a list takes its first element's style).
fn own_style(node: &Node, parent: TextStyle) -> TextStyle {
    let map = match node {
        Node::Obj(map) => map,
        Node::List(items) => match items.first() {
            Some(first) => return own_style(first, parent),
            None => return parent,
        },
        _ => return parent,
    };
    let mut s = parent;
    if let Some(c) = map
        .get("color")
        .and_then(Node::as_str)
        .and_then(parse_color)
    {
        s.color = Some(c);
    }
    let flag = |key: &str, current: bool| map.get(key).and_then(Node::truthy).unwrap_or(current);
    s.bold = flag("bold", s.bold);
    s.italic = flag("italic", s.italic);
    s.underlined = flag("underlined", s.underlined);
    s.strikethrough = flag("strikethrough", s.strikethrough);
    s.obfuscated = flag("obfuscated", s.obfuscated);
    s
}

/// A colour: one of the 16 formatting names or `#RRGGBB`.
pub fn parse_color(name: &str) -> Option<[u8; 3]> {
    if let Some(hex) = name.strip_prefix('#') {
        if hex.len() != 6 {
            return None;
        }
        let v = u32::from_str_radix(hex, 16).ok()?;
        return Some([(v >> 16) as u8, (v >> 8) as u8, v as u8]);
    }
    let v: u32 = match name {
        "black" => 0x000000,
        "dark_blue" => 0x0000AA,
        "dark_green" => 0x00AA00,
        "dark_aqua" => 0x00AAAA,
        "dark_red" => 0xAA0000,
        "dark_purple" => 0xAA00AA,
        "gold" => 0xFFAA00,
        "gray" => 0xAAAAAA,
        "dark_gray" => 0x555555,
        "blue" => 0x5555FF,
        "green" => 0x55FF55,
        "aqua" => 0x55FFFF,
        "red" => 0xFF5555,
        "light_purple" => 0xFF55FF,
        "yellow" => 0xFFFF55,
        "white" => 0xFFFFFF,
        _ => return None,
    };
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn compound(entries: Vec<(&str, Value)>) -> Value {
        Value::Compound(
            entries
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v))
                .collect::<HashMap<_, _>>(),
        )
    }

    fn s(text: &str) -> Value {
        Value::String(text.to_owned())
    }

    #[test]
    fn a_plain_string_is_its_text() {
        let spans = read_component(&s("Hello"));
        assert_eq!(plain_text(&spans), "Hello");
        assert_eq!(spans[0].style, TextStyle::default());
        // Not JSON: kept literally, braces and all.
        assert_eq!(plain_text(&read_component(&s("{oops"))), "{oops");
        assert!(read_component(&s("")).is_empty());
    }

    #[test]
    fn nbt_compounds_carry_style_and_extras_inherit_it() {
        let v = compound(vec![
            ("text", s("A")),
            ("color", s("red")),
            ("bold", Value::Byte(1)),
            (
                "extra",
                Value::List(vec![
                    s("B"),
                    compound(vec![("text", s("C")), ("color", s("#102030"))]),
                    compound(vec![("text", s("D")), ("bold", Value::Byte(0))]),
                ]),
            ),
        ]);
        let spans = read_component(&v);
        assert_eq!(plain_text(&spans), "ABCD");
        assert_eq!(spans[0].style.color, Some([0xFF, 0x55, 0x55]));
        assert!(spans[0].style.bold);
        assert_eq!(spans[1].style, spans[0].style);
        assert_eq!(spans[2].style.color, Some([0x10, 0x20, 0x30]));
        assert!(spans[2].style.bold);
        assert!(!spans[3].style.bold);
        assert_eq!(spans[3].style.color, Some([0xFF, 0x55, 0x55]));
    }

    #[test]
    fn json_strings_of_older_saves_are_parsed() {
        let v = s(r#"{"text":"Hi","italic":true,"extra":[{"text":"!","color":"gold"}]}"#);
        let spans = read_component(&v);
        assert_eq!(plain_text(&spans), "Hi!");
        assert!(spans[0].style.italic);
        assert!(spans[1].style.italic);
        assert_eq!(spans[1].style.color, Some([0xFF, 0xAA, 0x00]));
        assert_eq!(plain_text(&read_component(&s(r#""quoted""#))), "quoted");
        assert!(read_component(&s(r#""""#)).is_empty());
    }

    #[test]
    fn a_list_s_first_element_styles_the_rest() {
        let v = Value::List(vec![
            compound(vec![("text", s("x")), ("underlined", Value::Byte(1))]),
            s("y"),
        ]);
        let spans = read_component(&v);
        assert_eq!(plain_text(&spans), "xy");
        assert!(spans[1].style.underlined);
    }

    #[test]
    fn translations_show_their_fallback_or_key() {
        let v = compound(vec![("translate", s("block.minecraft.stone"))]);
        assert_eq!(plain_text(&read_component(&v)), "block.minecraft.stone");
        let v = compound(vec![("translate", s("x.y")), ("fallback", s("Stone"))]);
        assert_eq!(plain_text(&read_component(&v)), "Stone");
    }

    #[test]
    fn colours_parse_names_and_hex() {
        assert_eq!(parse_color("dark_aqua"), Some([0, 0xAA, 0xAA]));
        assert_eq!(parse_color("#FFFFFF"), Some([255; 3]));
        assert_eq!(parse_color("#FFF"), None);
        assert_eq!(parse_color("teal"), None);
    }
}
