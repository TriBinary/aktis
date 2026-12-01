//! A GLSL tokenizer for preprocessed source (no comments left, directives on their own
//! lines). Whitespace is kept as tokens so the patcher can write the source back with its
//! line structure intact (`#line` directives keep error messages pointing at pack files).

/// One token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tok<'a> {
    /// Identifier or keyword.
    Ident(&'a str),
    /// Number literal (`1`, `0.5`, `1e-3`, `2u`, `0x1F`, `1.0f`, `.5`).
    Number(&'a str),
    /// Punctuation / operator (`(`, `+=`, `&&`, `.`, …).
    Punct(&'a str),
    /// Spaces, tabs and newlines.
    Space(&'a str),
    /// A whole preprocessor line, without its newline (`#line 3 "lib/a.glsl"`).
    Directive(&'a str),
}

impl<'a> Tok<'a> {
    /// The token's text.
    pub fn text(&self) -> &'a str {
        match *self {
            Tok::Ident(s) | Tok::Number(s) | Tok::Punct(s) | Tok::Space(s) | Tok::Directive(s) => s,
        }
    }

    /// Whether this is whitespace.
    pub fn is_space(&self) -> bool {
        matches!(self, Tok::Space(_))
    }

    /// Whether this is the identifier `name`.
    pub fn is_ident(&self, name: &str) -> bool {
        matches!(self, Tok::Ident(s) if *s == name)
    }

    /// Whether this is the punctuation `p`.
    pub fn is_punct(&self, p: &str) -> bool {
        matches!(self, Tok::Punct(s) if *s == p)
    }
}

const PUNCT: &[&str] = &[
    "<<=", ">>=", "++", "--", "<<", ">>", "<=", ">=", "==", "!=", "&&", "||", "^^", "+=", "-=",
    "*=", "/=", "%=", "&=", "|=", "^=", "(", ")", "[", "]", "{", "}", ".", ",", ";", ":", "?", "+",
    "-", "*", "/", "%", "<", ">", "=", "!", "~", "&", "|", "^",
];

/// Splits preprocessed GLSL into tokens. Unknown characters become one-character
/// punctuation (glslang reports them later).
pub fn tokenize(src: &str) -> Vec<Tok<'_>> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let mut line_start = true;
    while i < b.len() {
        let c = b[i];
        let start = i;
        if c.is_ascii_whitespace() {
            while i < b.len() && b[i].is_ascii_whitespace() {
                if b[i] == b'\n' {
                    line_start = true;
                }
                i += 1;
            }
            out.push(Tok::Space(&src[start..i]));
            continue;
        }
        if c == b'#' && line_start {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            out.push(Tok::Directive(&src[start..i]));
            continue;
        }
        line_start = false;
        if c.is_ascii_alphabetic() || c == b'_' {
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            out.push(Tok::Ident(&src[start..i]));
        } else if c.is_ascii_digit() || (c == b'.' && b.get(i + 1).is_some_and(u8::is_ascii_digit))
        {
            i += 1;
            while i < b.len() {
                let d = b[i];
                let exp_sign = matches!(d, b'+' | b'-')
                    && matches!(b[i - 1], b'e' | b'E')
                    && !src[start..i].starts_with("0x");
                if d.is_ascii_alphanumeric() || d == b'.' || exp_sign {
                    i += 1;
                } else {
                    break;
                }
            }
            out.push(Tok::Number(&src[start..i]));
        } else {
            let p = PUNCT
                .iter()
                .find(|p| src[i..].starts_with(**p))
                .map_or(&src[i..i + 1], |p| &src[i..i + p.len()]);
            // Keep multi-byte characters whole.
            let len = if p.len() == 1 {
                src[i..].chars().next().map_or(1, char::len_utf8)
            } else {
                p.len()
            };
            i += len;
            out.push(Tok::Punct(&src[start..i]));
        }
    }
    out
}

/// Writes tokens back as text.
pub fn join(tokens: &[Tok<'_>]) -> String {
    tokens.iter().map(Tok::text).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_classifies() {
        let src = "#version 450\n#line 1 \"a.glsl\"\nvec4 a = vec4(1.0, .5, 2e-3, 0x1Fu);\n\
                   a.x += b[2] >> 1; # not a directive\nif (x && !y) {}\n";
        let toks = tokenize(src);
        assert_eq!(join(&toks), src);
        let kinds: Vec<_> = toks.iter().filter(|t| !t.is_space()).take(12).collect();
        assert_eq!(kinds[0], &Tok::Directive("#version 450"));
        assert_eq!(kinds[1], &Tok::Directive("#line 1 \"a.glsl\""));
        assert_eq!(kinds[2], &Tok::Ident("vec4"));
        assert_eq!(kinds[7], &Tok::Number("1.0"));
        assert_eq!(kinds[9], &Tok::Number(".5"));
        assert!(toks.contains(&Tok::Number("2e-3")));
        assert!(toks.contains(&Tok::Number("0x1Fu")));
        assert!(toks.contains(&Tok::Punct("+=")));
        assert!(toks.contains(&Tok::Punct(">>")));
        assert!(toks.contains(&Tok::Punct("&&")));
        assert!(toks.contains(&Tok::Punct("#")), "# mid-line is punctuation");
    }

    #[test]
    fn hex_minus_is_not_an_exponent() {
        let toks: Vec<_> = tokenize("0xE-1").into_iter().collect();
        assert_eq!(
            toks,
            [Tok::Number("0xE"), Tok::Punct("-"), Tok::Number("1")]
        );
    }
}
