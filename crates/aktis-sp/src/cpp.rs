//! A small C-style preprocessor for shader-pack `.properties` files, and the expression
//! evaluator it shares with program enable expressions (`program.<name>.enabled`).
//!
//! Shader sources themselves go through glslang's preprocessor (M5 task 3); this one only
//! has to handle what packs put in properties files: `#if`, `#ifdef`, `#ifndef`, `#elif`,
//! `#else`, `#endif`, `#define`, `#undef`. Any other line starting with `#` is a comment and
//! is kept as is (in properties files `#` starts a comment).

use std::collections::BTreeMap;

/// Macro definitions: name → replacement text (`""` for a bare `#define NAME`).
pub type Defines = BTreeMap<String, String>;

/// How deep macro values may refer to other macros before evaluation gives up.
const MAX_EXPANSION_DEPTH: usize = 16;

/// Runs the directives in `text` and returns the lines of the active branches (directive
/// lines themselves are dropped). `defines` is updated by `#define` / `#undef`.
///
/// Problems (unbalanced `#endif`, unreadable conditions) are logged and handled leniently:
/// an unreadable condition counts as false.
pub fn preprocess(text: &str, defines: &mut Defines) -> String {
    // Each open #if: (this branch active, some earlier branch was taken, parent active).
    let mut stack: Vec<(bool, bool, bool)> = Vec::new();
    let active = |stack: &[(bool, bool, bool)]| stack.last().is_none_or(|s| s.0);
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        let Some((directive, rest)) = directive(line) else {
            if active(&stack) {
                out.push_str(line);
                out.push('\n');
            }
            continue;
        };
        let rest = rest.trim();
        match directive {
            "if" | "ifdef" | "ifndef" => {
                let parent = active(&stack);
                let cond = parent
                    && match directive {
                        "ifdef" => defines.contains_key(first_word(rest)),
                        "ifndef" => !defines.contains_key(first_word(rest)),
                        _ => condition(rest, defines),
                    };
                stack.push((cond, cond, parent));
            }
            "elif" => match stack.last_mut() {
                Some((this, taken, parent)) => {
                    let cond = *parent && !*taken && condition(rest, defines);
                    *this = cond;
                    *taken |= cond;
                }
                None => log::warn!("#elif without #if: {line}"),
            },
            "else" => match stack.last_mut() {
                Some((this, taken, parent)) => {
                    *this = *parent && !*taken;
                    *taken = true;
                }
                None => log::warn!("#else without #if: {line}"),
            },
            "endif" => {
                if stack.pop().is_none() {
                    log::warn!("#endif without #if: {line}");
                }
            }
            "define" if active(&stack) => {
                let name = first_word(rest);
                if !name.is_empty() {
                    let value = rest[name.len()..].trim();
                    defines.insert(name.to_string(), value.to_string());
                }
            }
            "undef" if active(&stack) => {
                defines.remove(first_word(rest));
            }
            _ => {}
        }
    }
    if !stack.is_empty() {
        log::warn!("{} #if block(s) not closed", stack.len());
    }
    out
}

fn condition(expr: &str, defines: &Defines) -> bool {
    match eval(expr, defines) {
        Ok(v) => v != 0.0,
        Err(e) => {
            log::warn!("can't evaluate `{expr}` ({e}); treating it as false");
            false
        }
    }
}

/// `#name rest` → (`name`, `rest`) for the directives this preprocessor handles.
fn directive(line: &str) -> Option<(&str, &str)> {
    let rest = line.trim_start().strip_prefix('#')?.trim_start();
    let name = first_word(rest);
    let known = matches!(
        name,
        "if" | "ifdef" | "ifndef" | "elif" | "else" | "endif" | "define" | "undef"
    );
    known.then(|| (name, &rest[name.len()..]))
}

fn first_word(s: &str) -> &str {
    let s = s.trim_start();
    let end = s
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(s.len());
    &s[..end]
}

/// Evaluates a preprocessor condition or enable expression.
///
/// Numbers (integer, float, `0x` hex), identifiers (a defined macro evaluates its
/// replacement text, an empty one counts as 1, an undefined one as 0; `true` = 1,
/// `false` = 0), `defined X` / `defined(X)`, unary `! - +`, `* / %`, `+ -`,
/// `< <= > >=`, `== !=`, `&&`, `||` and parentheses, with C precedence.
pub fn eval(expr: &str, defines: &Defines) -> Result<f64, String> {
    eval_depth(expr, defines, 0)
}

fn eval_depth(expr: &str, defines: &Defines, depth: usize) -> Result<f64, String> {
    if depth > MAX_EXPANSION_DEPTH {
        return Err("macro expansion too deep".into());
    }
    let tokens = lex(expr)?;
    let mut p = Parser {
        tokens: &tokens,
        pos: 0,
        defines,
        depth,
    };
    let v = p.or()?;
    if p.pos != tokens.len() {
        return Err(format!("unexpected `{}`", tokens[p.pos].text()));
    }
    Ok(v)
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Ident(String),
    Op(&'static str),
}

impl Tok {
    fn text(&self) -> String {
        match self {
            Tok::Num(n) => n.to_string(),
            Tok::Ident(s) => s.clone(),
            Tok::Op(o) => (*o).to_string(),
        }
    }
}

const OPS: &[&str] = &[
    "&&", "||", "==", "!=", "<=", ">=", "<", ">", "!", "+", "-", "*", "/", "%", "(", ")",
];

fn lex(s: &str) -> Result<Vec<Tok>, String> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() || (c == b'.' && b.get(i + 1).is_some_and(u8::is_ascii_digit))
        {
            let start = i;
            if s[i..].starts_with("0x") || s[i..].starts_with("0X") {
                i += 2;
                while i < b.len() && b[i].is_ascii_hexdigit() {
                    i += 1;
                }
                let v = u64::from_str_radix(&s[start + 2..i], 16).map_err(|e| e.to_string())?;
                out.push(Tok::Num(v as f64));
            } else {
                while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
                    i += 1;
                }
                let v: f64 = s[start..i]
                    .parse()
                    .map_err(|_| format!("bad number `{}`", &s[start..i]))?;
                // Number suffixes (1.0f, 2u, 3L) carry no meaning here.
                while i < b.len() && matches!(b[i], b'f' | b'F' | b'u' | b'U' | b'l' | b'L') {
                    i += 1;
                }
                out.push(Tok::Num(v));
            }
        } else if c.is_ascii_alphabetic() || c == b'_' {
            let start = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            out.push(Tok::Ident(s[start..i].to_string()));
        } else if let Some(op) = OPS.iter().find(|op| s[i..].starts_with(**op)) {
            out.push(Tok::Op(op));
            i += op.len();
        } else if s[i..].starts_with("//") {
            break; // trailing comment
        } else {
            return Err(format!("unexpected character `{}`", c as char));
        }
    }
    Ok(out)
}

struct Parser<'a> {
    tokens: &'a [Tok],
    pos: usize,
    defines: &'a Defines,
    depth: usize,
}

impl Parser<'_> {
    fn take_op(&mut self, ops: &[&'static str]) -> Option<&'static str> {
        if let Some(Tok::Op(o)) = self.tokens.get(self.pos)
            && ops.contains(o)
        {
            self.pos += 1;
            return Some(o);
        }
        None
    }

    fn or(&mut self) -> Result<f64, String> {
        let mut v = self.and()?;
        while self.take_op(&["||"]).is_some() {
            let r = self.and()?;
            v = f64::from(v != 0.0 || r != 0.0);
        }
        Ok(v)
    }

    fn and(&mut self) -> Result<f64, String> {
        let mut v = self.equality()?;
        while self.take_op(&["&&"]).is_some() {
            let r = self.equality()?;
            v = f64::from(v != 0.0 && r != 0.0);
        }
        Ok(v)
    }

    fn equality(&mut self) -> Result<f64, String> {
        let mut v = self.relational()?;
        while let Some(op) = self.take_op(&["==", "!="]) {
            let r = self.relational()?;
            v = f64::from(if op == "==" { v == r } else { v != r });
        }
        Ok(v)
    }

    fn relational(&mut self) -> Result<f64, String> {
        let mut v = self.additive()?;
        while let Some(op) = self.take_op(&["<=", ">=", "<", ">"]) {
            let r = self.additive()?;
            v = f64::from(match op {
                "<=" => v <= r,
                ">=" => v >= r,
                "<" => v < r,
                _ => v > r,
            });
        }
        Ok(v)
    }

    fn additive(&mut self) -> Result<f64, String> {
        let mut v = self.multiplicative()?;
        while let Some(op) = self.take_op(&["+", "-"]) {
            let r = self.multiplicative()?;
            v = if op == "+" { v + r } else { v - r };
        }
        Ok(v)
    }

    fn multiplicative(&mut self) -> Result<f64, String> {
        let mut v = self.unary()?;
        while let Some(op) = self.take_op(&["*", "/", "%"]) {
            let r = self.unary()?;
            v = match op {
                "*" => v * r,
                _ if r == 0.0 => return Err("division by zero".into()),
                "/" => v / r,
                _ => v % r,
            };
        }
        Ok(v)
    }

    fn unary(&mut self) -> Result<f64, String> {
        match self.take_op(&["!", "-", "+"]) {
            Some("!") => Ok(f64::from(self.unary()? == 0.0)),
            Some("-") => Ok(-self.unary()?),
            Some(_) => self.unary(),
            None => self.primary(),
        }
    }

    fn primary(&mut self) -> Result<f64, String> {
        let tok = self
            .tokens
            .get(self.pos)
            .cloned()
            .ok_or("expression ends early")?;
        self.pos += 1;
        match tok {
            Tok::Num(n) => Ok(n),
            Tok::Op("(") => {
                let v = self.or()?;
                if self.take_op(&[")"]).is_none() {
                    return Err("missing `)`".into());
                }
                Ok(v)
            }
            Tok::Ident(name) if name == "defined" => {
                let paren = self.take_op(&["("]).is_some();
                let Some(Tok::Ident(target)) = self.tokens.get(self.pos).cloned() else {
                    return Err("`defined` needs a name".into());
                };
                self.pos += 1;
                if paren && self.take_op(&[")"]).is_none() {
                    return Err("missing `)` after defined(".into());
                }
                Ok(f64::from(self.defines.contains_key(&target)))
            }
            Tok::Ident(name) if name == "true" => Ok(1.0),
            Tok::Ident(name) if name == "false" => Ok(0.0),
            Tok::Ident(name) => match self.defines.get(&name) {
                Some(v) if v.trim().is_empty() => Ok(1.0),
                Some(v) => eval_depth(v, self.defines, self.depth + 1),
                None => Ok(0.0),
            },
            Tok::Op(o) => Err(format!("unexpected `{o}`")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defs(pairs: &[(&str, &str)]) -> Defines {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn evaluates_with_c_precedence() {
        let d = defs(&[("MC_VERSION", "260300"), ("SHADOW", "1"), ("EMPTY", "")]);
        assert_eq!(eval("MC_VERSION >= 11800", &d), Ok(1.0));
        assert_eq!(eval("1 + 2 * 3 == 7", &d), Ok(1.0));
        assert_eq!(eval("SHADOW && MISSING", &d), Ok(0.0));
        assert_eq!(eval("SHADOW && !MISSING", &d), Ok(1.0));
        assert_eq!(eval("defined SHADOW && defined(EMPTY)", &d), Ok(1.0));
        assert_eq!(eval("!defined MISSING || 0", &d), Ok(1.0));
        assert_eq!(eval("EMPTY", &d), Ok(1.0));
        assert_eq!(eval("(1 || 0) && (2 > 1.5)", &d), Ok(1.0));
        assert_eq!(eval("-3 + 0x10 % 5", &d), Ok(-2.0));
        assert_eq!(eval("1.0f < 2u", &d), Ok(1.0));
        assert_eq!(eval("true && !false", &d), Ok(1.0));
        assert!(eval("1 +", &d).is_err());
        assert!(eval("(1", &d).is_err());
        assert!(eval("1 / 0", &d).is_err());
    }

    #[test]
    fn macros_expand_recursively_with_a_limit() {
        let d = defs(&[("A", "B * 2"), ("B", "3"), ("LOOP", "LOOP")]);
        assert_eq!(eval("A", &d), Ok(6.0));
        assert!(eval("LOOP", &d).is_err());
    }

    #[test]
    fn preprocess_picks_branches() {
        let text = "#Comment line\n\
                    a=1\n\
                    #if MC_VERSION >= 11800\n\
                    b=new\n\
                    #elif MC_VERSION >= 11600\n\
                    b=mid\n\
                    #else\n\
                    b=old\n\
                    #endif\n\
                    #ifdef OPT\n\
                    c=on\n\
                    #ifndef OPT\n\
                    never\n\
                    #endif\n\
                    #endif\n\
                    #ifndef OPT\n\
                    d=off\n\
                    #define LATE 5\n\
                    #endif\n\
                    #if LATE == 5\n\
                    e=late\n\
                    #endif\n";
        let mut d = defs(&[("MC_VERSION", "260300")]);
        let out = preprocess(text, &mut d);
        assert_eq!(out, "#Comment line\na=1\nb=new\nd=off\ne=late\n");
        let mut d = defs(&[("MC_VERSION", "11605"), ("OPT", "")]);
        let out = preprocess(text, &mut d);
        assert_eq!(out, "#Comment line\na=1\nb=mid\nc=on\n");
        assert!(!d.contains_key("LATE"));
    }

    #[test]
    fn undef_and_unbalanced_blocks_are_tolerated() {
        let mut d = defs(&[("X", "1")]);
        let out = preprocess(
            "#undef X\n#if X\nhidden\n#endif\n#endif\nshown\n#if 1\n",
            &mut d,
        );
        assert_eq!(out, "shown\n");
    }
}
