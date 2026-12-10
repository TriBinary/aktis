use std::path::{Path, PathBuf};

use super::*;

#[test]
fn fill_replaces_named_placeholders() {
    assert_eq!(
        fill("Save changes to {name}?", &[("name", &"Castle")]),
        "Save changes to Castle?"
    );
    assert_eq!(
        fill("{n} of {total}, {n} again", &[("n", &3), ("total", &8)]),
        "3 of 8, 3 again"
    );
    assert_eq!(fill("{{literal}} {x}", &[("x", &1.5)]), "{literal} 1.5");
    assert_eq!(fill("{unknown} stays", &[]), "{unknown} stays");
    assert_eq!(fill("a } b {", &[]), "a } b {", "lone braces are kept");
}

#[test]
fn the_language_round_trips() {
    assert_eq!(lang(), Lang::En);
    set_lang(Lang::En);
    assert_eq!(tr().save, "Save");
    let ron = ron::to_string(&Lang::En).unwrap();
    assert_eq!(ron::from_str::<Lang>(&ron).unwrap(), Lang::En);
}

/// Every placeholder in the English table is a plain `{name}` (no format specs, which
/// [`fill`] doesn't read), and no string is empty.
#[test]
fn english_placeholders_are_plain_names() {
    let src = include_str!("en.rs");
    let entries = src
        .lines()
        .filter(|l| l.trim_start().starts_with(char::is_lowercase) && l.contains(": \""));
    for line in entries {
        let value = &line[line.find('"').unwrap()..];
        assert!(value.len() > 3, "empty string: {line}");
        let mut rest = value.replace("{{", "").replace("}}", "");
        while let Some(i) = rest.find('{') {
            let end = rest[i..].find('}').expect("closed placeholder") + i;
            let name = &rest[i + 1..end];
            assert!(
                !name.is_empty()
                    && name
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
                "placeholder {{{name}}} in {line}"
            );
            rest = rest[end + 1..].to_owned();
        }
    }
}

/// `name: "text"` lines of a table's source, as (name, text).
fn table_entries(src: &str) -> Vec<(&str, &str)> {
    src.lines()
        .map(str::trim_start)
        .filter(|l| l.starts_with(char::is_lowercase) && l.contains(": \""))
        .map(|l| {
            let (name, rest) = l.split_once(": ").unwrap();
            (name, rest.trim_end_matches(','))
        })
        .collect()
}

/// The `{placeholders}` of a string, sorted.
fn placeholders(text: &str) -> Vec<String> {
    let mut rest = text.replace("{{", "").replace("}}", "");
    let mut out = Vec::new();
    while let Some(i) = rest.find('{') {
        let Some(end) = rest[i..].find('}').map(|e| e + i) else {
            break;
        };
        out.push(rest[i + 1..end].to_owned());
        rest = rest[end + 1..].to_owned();
    }
    out.sort();
    out
}

/// Every Chinese string (M23 task 5) has the English one's placeholders, so [`fill`]
/// fills it the same way, and keeps a line break where the English starts with one.
#[test]
fn chinese_strings_keep_the_english_placeholders() {
    let en = table_entries(include_str!("en.rs"));
    let zh: std::collections::BTreeMap<_, _> = table_entries(include_str!("zh_hans.rs"))
        .into_iter()
        .collect();
    assert_eq!(en.len(), zh.len(), "the tables list the same strings");
    for (name, en_text) in en {
        let zh_text = zh[name];
        assert_eq!(
            placeholders(en_text),
            placeholders(zh_text),
            "{name}: {en_text} vs {zh_text}"
        );
        assert_eq!(
            en_text.starts_with("\"\\n"),
            zh_text.starts_with("\"\\n"),
            "{name}"
        );
        assert!(zh_text.len() > 2, "{name} is empty");
    }
}

/// Every language has a name in its own words and a Minecraft language code.
#[test]
fn languages_have_names_and_codes() {
    assert_eq!(Lang::ALL.len(), 2);
    assert_eq!(Lang::ZhHans.name(), "简体中文");
    assert_eq!(Lang::ZhHans.minecraft_code(), "zh_cn");
    assert_eq!(Lang::ZhHans.strings().save, "保存");
    let ron = ron::to_string(&Lang::ZhHans).unwrap();
    assert_eq!(ron::from_str::<Lang>(&ron).unwrap(), Lang::ZhHans);
}

// --- The source check (M21 task 9: every UI string comes from this module) ---

/// Files that show no UI text, or only command-line text (out of scope).
const SKIP_FILES: [&str; 2] = ["cli.rs", "headless.rs"];

/// Calls whose string arguments are not UI text: logs, panics, ids, paths, errors (error
/// chains are shown as they are, like the library crates' errors), process arguments.
const NOT_UI_CALLS: &[&str] = &[
    "warn!",
    "info!",
    "debug!",
    "error!",
    "trace!",
    "println!",
    "eprintln!",
    "eprint!",
    "panic!",
    "unreachable!",
    "todo!",
    "unimplemented!",
    "assert!",
    "assert_eq!",
    "assert_ne!",
    "debug_assert!",
    "debug_assert_eq!",
    "expect",
    "env!",
    "include_str!",
    "include_bytes!",
    "ns_string!",
    "concat!",
    "matches!",
    "cfg!",
    "new",
    "unique",
    "id_salt",
    "from_id_salt",
    "push_id",
    "make_persistent_id",
    "id",
    "with",
    "set_extension",
    "with_extension",
    "join",
    "extension",
    "ends_with",
    "starts_with",
    "strip_suffix",
    "strip_prefix",
    "set_file_name",
    "with_file_name",
    "file_name",
    "split",
    "contains",
    "get",
    "remove",
    "insert",
    "entry",
    "find",
    "rsplit_once",
    "split_once",
    "trim_end_matches",
    "trim_start_matches",
    "replace",
    "arg",
    "args",
    "env",
    "var",
    "var_os",
    "key",
    "context",
    "with_context",
    "bail!",
    "anyhow!",
    "map_err",
    "ok_or",
    "ok_or_else",
    "Err",
    "fail",
    "name",
    "debug_struct",
    "add_font",
    "storage_dir",
    "run_native",
    "with_title",
    "load_texture",
    "json",
    "Corrupt",
    "Mismatch",
    "from",
];

/// Calls whose first argument is a format string.
const FORMAT_CALLS: [&str; 4] = ["format!", "write!", "writeln!", "format_args!"];

/// UI-looking literals that are not UI text: names that stay as they are in every language.
const ALLOWED: &[&str] = &[
    "Aktis",
    "Inter",
    "JetBrains Mono",
    "Inter SemiBold",
    "GFS Didot",
    // The copied keys' clipboard header and a widget id.
    "# aktis keys 1",
    "prop item",
];

/// A string literal and the calls it sits in, innermost last.
struct Literal {
    line: usize,
    text: String,
    calls: Vec<String>,
    first_arg: bool,
    after_eq: bool,
}

/// The string literals of `src` outside its test module.
fn literals(src: &str) -> Vec<Literal> {
    let end = test_module_start(src).unwrap_or(src.len());
    let b = &src.as_bytes()[..end];
    let mut out = Vec::new();
    // (opener, callee, argument index)
    let mut stack: Vec<(u8, String, usize)> = Vec::new();
    let mut prev = String::new();
    let mut prev2 = String::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if b[i..].starts_with(b"//") {
            i = b[i..]
                .iter()
                .position(|&c| c == b'\n')
                .map_or(b.len(), |p| i + p);
            continue;
        }
        if b[i..].starts_with(b"/*") {
            let mut depth = 1;
            i += 2;
            while i < b.len() && depth > 0 {
                if b[i..].starts_with(b"/*") {
                    depth += 1;
                    i += 2;
                } else if b[i..].starts_with(b"*/") {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            continue;
        }
        let ident_before = i > 0 && (b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_');
        // Raw and byte strings: never UI text here; skipped whole.
        if !ident_before && (c == b'r' || c == b'b') {
            let mut j = i + 1;
            if c == b'b' && j < b.len() && b[j] == b'r' {
                j += 1;
            }
            let hashes = b[j..].iter().take_while(|&&c| c == b'#').count();
            if j + hashes < b.len() && b[j + hashes] == b'"' && (c == b'b' || b[i + 1] == b'r') {
                let close: Vec<u8> = std::iter::once(b'"')
                    .chain(std::iter::repeat_n(b'#', hashes))
                    .collect();
                let mut k = j + hashes + 1;
                if hashes == 0 && (c == b'b' && b[i + 1] != b'r') {
                    while b[k] != b'"' {
                        k += if b[k] == b'\\' { 2 } else { 1 };
                    }
                    i = k + 1;
                } else {
                    while !b[k..].starts_with(&close) {
                        k += 1;
                    }
                    i = k + close.len();
                }
                prev2 = std::mem::take(&mut prev);
                prev = "\"".into();
                continue;
            }
        }
        if c == b'"' {
            let mut k = i + 1;
            while b[k] != b'"' {
                k += if b[k] == b'\\' { 2 } else { 1 };
            }
            let calls: Vec<String> = stack
                .iter()
                .filter(|(_, callee, _)| !callee.is_empty())
                .map(|(_, callee, _)| callee.clone())
                .collect();
            out.push(Literal {
                line: src[..i].matches('\n').count() + 1,
                text: src[i + 1..k].to_owned(),
                calls,
                first_arg: stack.last().is_some_and(|(_, _, arg)| *arg == 0),
                after_eq: prev == "=" && prev2 == "=" || prev == "=" && prev2 == "!",
            });
            i = k + 1;
            prev2 = std::mem::take(&mut prev);
            prev = "\"".into();
            continue;
        }
        if c == b'\'' {
            // A char literal ('x', '\n', '\u{..}'), else a lifetime.
            let rest = &src[i + 1..end];
            let len = if rest.starts_with('\\') {
                rest.find('\'').map(|p| p + 2)
            } else {
                rest.chars()
                    .next()
                    .filter(|_| rest.chars().nth(1) == Some('\''))
                    .map(|ch| ch.len_utf8() + 2)
            };
            i += len.unwrap_or(1);
            continue;
        }
        if c.is_ascii_alphabetic() || c == b'_' {
            let start = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            if i < b.len() && b[i] == b'!' {
                i += 1;
            }
            prev2 = std::mem::take(&mut prev);
            prev = src[start..i].to_owned();
            continue;
        }
        if c.is_ascii_whitespace() || !c.is_ascii() {
            i += 1;
            continue;
        }
        match c {
            b'(' | b'[' | b'{' => {
                let callee = if c == b'(' && prev.starts_with(|c: char| c.is_alphabetic()) {
                    prev.clone()
                } else if c == b'[' && prev == "#" {
                    "#attr".to_owned()
                } else {
                    String::new()
                };
                stack.push((c, callee, 0));
            }
            b')' | b']' | b'}' => {
                stack.pop();
            }
            b',' => {
                if let Some(top) = stack.last_mut() {
                    top.2 += 1;
                }
            }
            _ => {}
        }
        prev2 = std::mem::take(&mut prev);
        prev = (c as char).to_string();
        i += 1;
    }
    out
}

/// Where `#[cfg(test)] mod name {` starts, if the file has an inline test module.
fn test_module_start(src: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(p) = src[from..].find("#[cfg(test)]") {
        let at = from + p;
        let after = src[at + "#[cfg(test)]".len()..].trim_start();
        let after = after.strip_prefix("pub(crate) ").unwrap_or(after);
        if after.starts_with("mod ") && after.lines().next().is_some_and(|l| l.ends_with('{')) {
            return Some(at);
        }
        from = at + 1;
    }
    None
}

/// Whether `lit` reads as UI text that should come from the table.
fn is_ui_text(lit: &Literal) -> bool {
    if lit.calls.iter().any(|c| c == "#attr") {
        return false;
    }
    if lit.calls.iter().any(|c| NOT_UI_CALLS.contains(&c.as_str())) {
        return false;
    }
    let words = strip_placeholders(&lit.text);
    let letters = words
        .as_bytes()
        .windows(2)
        .any(|w| w[0].is_ascii_alphabetic() && w[1].is_ascii_alphabetic());
    if !letters || lit.after_eq || ALLOWED.contains(&lit.text.as_str()) {
        return false;
    }
    let file_like = [".png", ".exr", ".toml", ".jpg", ".mp4", ".mov", ".hex"]
        .iter()
        .any(|ext| lit.text.ends_with(ext))
        || lit.text.contains("://")
        || lit.text.contains(" = ")
        || lit.text.starts_with("aktis ")
        || lit.text.starts_with("assets/")
        || lit.text.starts_with('-') && lit.text[1..].starts_with(|c: char| c.is_lowercase())
        || lit.text.starts_with('+');
    if file_like {
        return false;
    }
    let in_format = lit
        .calls
        .last()
        .is_some_and(|c| FORMAT_CALLS.contains(&c.as_str()))
        && lit.first_arg;
    if in_format {
        return true;
    }
    let identifier = !words.contains(' ')
        && (words.starts_with(|c: char| c.is_lowercase())
            || words.contains('/')
            || words.trim_end_matches('…').contains('.')
            || words.contains('_'));
    !identifier
}

/// `text` without `{…}` placeholders.
fn strip_placeholders(text: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for c in text.chars() {
        match c {
            '{' => depth += 1,
            '}' => depth = (depth - 1).max(0),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

/// The app's source files the check reads.
fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if path.is_dir() {
            if name != "strings" {
                sources(&path, out);
            }
        } else if name.ends_with(".rs")
            && name != "tests.rs"
            && name != "bench.rs"
            && !(dir.ends_with("src") && SKIP_FILES.contains(&name.as_str()))
        {
            out.push(path);
        }
    }
}

#[test]
fn every_ui_string_comes_from_the_table() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    sources(&root, &mut files);
    files.sort();
    assert!(files.len() > 50, "found the sources");
    let mut found = Vec::new();
    for path in files {
        let src = std::fs::read_to_string(&path).unwrap();
        for lit in literals(&src).iter().filter(|l| is_ui_text(l)) {
            found.push(format!(
                "{}:{}  \"{}\"",
                path.strip_prefix(&root).unwrap().display(),
                lit.line,
                lit.text
            ));
        }
    }
    assert!(
        found.is_empty(),
        "UI text outside crate::strings (add it to strings/en.rs and use tr()):\n{}",
        found.join("\n")
    );
}

#[test]
fn the_check_tells_ui_text_from_other_strings() {
    let src = r#"
        fn ui(ui: &mut egui::Ui) {
            ui.label("Save changes");
            ui.label(format!("{n} frames"));
            log::warn!("Can't read {}", path);
            let id = egui::Id::new("Some id");
            let file = dir.join("thumbnail.png");
            let key = "fog_layer";
            if text == "Done" {}
            let n = format!("{:.1}", x);
        }
        #[cfg(test)]
        mod tests {
            fn t() { ui.label("In a test"); }
        }
    "#;
    let ui: Vec<String> = literals(src)
        .into_iter()
        .filter(is_ui_text)
        .map(|l| l.text)
        .collect();
    assert_eq!(ui, ["Save changes", "{n} frames"]);
}
