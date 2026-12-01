//! Directive comments (`/* DRAWBUFFERS:01 */`, `/* RENDERTARGETS: 0,3 */`,
//! `const int colortex0Format = RGBA16;` inside a comment) survive glslang's preprocessor,
//! which drops comments, by becoming `#pragma` lines before it runs.
//!
//! [`lift`] runs on every raw source file (main file and includes): after the line where a
//! comment with directives ends it inserts `#pragma aktis_directive x_<hex>` lines and a
//! `#line` that restores the numbering. A directive inside an inactive `#if` branch is
//! dropped by the preprocessor along with its pragma, as packs expect. The text is
//! hex-encoded so the preprocessor can't re-spell it (it re-prints pragma tokens).

/// The pragma name carrying a lifted directive.
pub const PRAGMA: &str = "aktis_directive";

/// Lifts directive comments of a raw source file (see the module docs).
///
/// A comment that has its lines to itself is replaced in place: each of its lines becomes
/// a `#pragma` (if it holds one directive) or an empty line, so line numbers don't change
/// even inside an inactive `#if` branch. Otherwise (code on the same line, or two
/// directives on one line) the pragmas go after the line, followed by a `#line` that
/// restores the numbering (exact in active code).
pub fn lift(src: &str) -> String {
    let mut out = String::with_capacity(src.len() + 64);
    let mut copied = 0;
    for (start, end) in comments(src) {
        let text = &src[start..end];
        let found = find(text);
        if found.is_empty() {
            continue;
        }
        let line_start = src[..start].rfind('\n').map_or(0, |i| i + 1);
        let line_end = src[end..].find('\n').map_or(src.len(), |i| end + i);
        let alone =
            src[line_start..start].trim().is_empty() && src[end..line_end].trim().is_empty();
        let per_line: Vec<Vec<String>> = src[line_start..line_end].split('\n').map(find).collect();
        let fits = per_line.iter().all(|d| d.len() <= 1)
            && per_line.iter().map(Vec::len).sum::<usize>() == found.len();
        if alone && fits {
            out.push_str(&src[copied..line_start]);
            let lines: Vec<String> = per_line
                .into_iter()
                .map(|d| d.first().map(|d| pragma(d)).unwrap_or_default())
                .collect();
            out.push_str(&lines.join("\n"));
            copied = line_end;
        } else {
            // After the line, then a #line for the line after it.
            out.push_str(&src[copied..line_end]);
            copied = line_end;
            let line = src[..line_end].matches('\n').count() + 2;
            out.push('\n');
            for d in found {
                out.push_str(&pragma(&d));
                out.push('\n');
            }
            if line_end < src.len() {
                out.push_str(&format!("#line {line}"));
            }
        }
    }
    out.push_str(&src[copied..]);
    out
}

fn pragma(directive: &str) -> String {
    format!("#pragma {PRAGMA} x_{}", hex(directive))
}

/// Byte ranges of the comments in `src` (`//` to the end of the line, `/* … */`).
fn comments(src: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < src.len() {
        if src[i..].starts_with("//") {
            let end = src[i..].find('\n').map_or(src.len(), |e| i + e);
            out.push((i, end));
            i = end;
        } else if src[i..].starts_with("/*") {
            let end = src[i + 2..].find("*/").map_or(src.len(), |e| i + 2 + e + 2);
            out.push((i, end));
            i = end;
        } else {
            i += src[i..].chars().next().map_or(1, char::len_utf8);
        }
    }
    out
}

/// The directives in one comment's text, normalised: `DRAWBUFFERS:013`,
/// `RENDERTARGETS:0,3`, `const int colortex0Format = RGBA16`.
fn find(comment: &str) -> Vec<String> {
    let mut out = Vec::new();
    for keyword in ["DRAWBUFFERS", "RENDERTARGETS"] {
        let mut rest = comment;
        while let Some(pos) = rest.find(keyword) {
            let after = rest[pos + keyword.len()..].trim_start();
            rest = &rest[pos + keyword.len()..];
            let Some(value) = after.strip_prefix(':') else {
                continue;
            };
            let value = value.trim_start();
            let value: String = if keyword == "DRAWBUFFERS" {
                value
                    .chars()
                    .take_while(char::is_ascii_alphanumeric)
                    .collect()
            } else {
                value
                    .chars()
                    .take_while(|c| c.is_ascii_digit() || *c == ',' || *c == ' ')
                    .filter(|c| *c != ' ')
                    .collect()
            };
            out.push(format!("{keyword}:{}", value.trim_end_matches(',')));
        }
    }
    // const <type> <name> = <value>;
    let mut rest = comment;
    while let Some(pos) = rest.find("const") {
        let before_ok = rest[..pos]
            .chars()
            .next_back()
            .is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_'));
        let tail = &rest[pos + 5..];
        rest = tail;
        if !before_ok || !tail.starts_with(char::is_whitespace) {
            continue;
        }
        let Some(semi) = tail.find(';') else { break };
        let decl = tail[..semi].trim();
        let mut words = decl.splitn(2, char::is_whitespace);
        let (Some(ty), Some(rest_decl)) = (words.next(), words.next()) else {
            continue;
        };
        let Some((name, value)) = rest_decl.split_once('=') else {
            continue;
        };
        let (name, value) = (name.trim(), value.trim());
        let name_ok =
            !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if name_ok && !value.is_empty() && !value.contains('\n') {
            out.push(format!("const {ty} {name} = {value}"));
        }
    }
    out
}

fn hex(s: &str) -> String {
    s.bytes().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<String> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    let bytes: Option<Vec<u8>> = (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect();
    String::from_utf8(bytes?).ok()
}

/// The directive text of a preprocessed `#pragma aktis_directive x_…` line.
pub fn decode(line: &str) -> Option<String> {
    let rest = line.trim().strip_prefix('#')?.trim_start();
    let rest = rest.strip_prefix("pragma")?.trim_start();
    let rest = rest.strip_prefix(PRAGMA)?.trim();
    unhex(rest.strip_prefix("x_")?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pragmas(out: &str) -> Vec<String> {
        out.lines().filter_map(decode).collect()
    }

    #[test]
    fn finds_directives_in_comments() {
        assert_eq!(find(" DRAWBUFFERS:013 "), ["DRAWBUFFERS:013"]);
        assert_eq!(find("DRAWBUFFERS: 7"), ["DRAWBUFFERS:7"]);
        assert_eq!(find(" RENDERTARGETS: 0, 3 ,12 "), ["RENDERTARGETS:0,3,12"]);
        assert_eq!(
            find(
                "\nconst int colortex0Format = R11F_G11F_B10F; //main\nconst bool colortex1Clear = false;\n"
            ),
            [
                "const int colortex0Format = R11F_G11F_B10F",
                "const bool colortex1Clear = false"
            ]
        );
        assert_eq!(
            find("const vec4 colortex2ClearColor = vec4(0.0, 0.0, 0.0, 1.0);"),
            ["const vec4 colortex2ClearColor = vec4(0.0, 0.0, 0.0, 1.0)"]
        );
        assert!(find("constant talk; nonconst x = 1;").is_empty());
        assert!(find("just words").is_empty());
    }

    #[test]
    fn lift_replaces_comments_on_their_own_lines() {
        let src = "line1\n/*\nconst int colortex0Format = RGBA16; // main\nplain text\n*/\n    /* DRAWBUFFERS:01 */\nline7\n";
        let out = lift(src);
        assert_eq!(
            pragmas(&out),
            ["const int colortex0Format = RGBA16", "DRAWBUFFERS:01"]
        );
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), src.lines().count(), "same number of lines");
        assert_eq!(lines[0], "line1");
        assert_eq!(lines[1], "");
        assert!(lines[2].starts_with("#pragma"));
        assert_eq!(lines[3], "");
        assert!(lines[5].starts_with("#pragma"));
        assert_eq!(lines[6], "line7");
    }

    #[test]
    fn lift_inserts_after_shared_lines_and_restores_numbering() {
        let src = "line1\nx = 1; /* DRAWBUFFERS:01 */ y = 2;\nline3\n";
        let out = lift(src);
        assert_eq!(pragmas(&out), ["DRAWBUFFERS:01"]);
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines[1], "x = 1; /* DRAWBUFFERS:01 */ y = 2;");
        assert!(lines[2].starts_with("#pragma"));
        assert_eq!(lines[3], "#line 3");
        assert_eq!(lines[4], "line3");
        // Two directives on one line also take the insertion path.
        let out = lift("// DRAWBUFFERS:0 RENDERTARGETS: 1\nnext\n");
        assert_eq!(pragmas(&out), ["DRAWBUFFERS:0", "RENDERTARGETS:1"]);
        assert!(out.contains("#line 2\nnext"));
    }

    #[test]
    fn lift_handles_a_comment_on_the_last_line() {
        assert_eq!(pragmas(&lift("a // DRAWBUFFERS:2")), ["DRAWBUFFERS:2"]);
        assert_eq!(pragmas(&lift("// DRAWBUFFERS:2")), ["DRAWBUFFERS:2"]);
        assert_eq!(lift("no comments\n"), "no comments\n");
        assert_eq!(
            lift("/* plain */ code // more\n"),
            "/* plain */ code // more\n"
        );
    }

    #[test]
    fn decode_tolerates_spacing() {
        let d = format!("#  pragma   {PRAGMA}   x_{}", hex("RENDERTARGETS:1"));
        assert_eq!(decode(&d).as_deref(), Some("RENDERTARGETS:1"));
        assert_eq!(decode("#pragma once"), None);
        assert_eq!(decode("#pragma aktis_directive x_zz"), None);
    }
}
