//! Custom uniforms: `uniform.<type>.<name>=<expression>` and `variable.<type>.<name>=…` in
//! `shaders.properties` (OptiFine's expression language; Iris as the behavioural
//! reference, no code copied).
//!
//! | Part | Supported |
//! |---|---|
//! | Values | Numbers, `true`/`false`, `pi`; scalars and `vec2`–`vec4` (`vec3(1, 2, 3)`), swizzles `.x .y .z .w` / `.r .g .b .a` / `.s .t .p .q`; numeric indexes `.0`–`.3` (a vector's component, a matrix's column: `m.1.2` = GLSL `m[1][2]`) |
//! | Names | Earlier custom uniforms and variables, built-in uniforms ([`super::frame`]), `BIOME_<NAME>` (−1 for biomes the version doesn't have) |
//! | Operators | `! - +` (unary), `* / %`, `+ -`, `< <= > >=`, `== !=`, `&&`, `\|\|`; vectors element-wise, scalars broadcast |
//! | Functions | `sin cos tan asin acos atan atan2 torad todeg min max clamp abs floor ceil round exp exp2 log log2 sqrt pow frac signum fmod`, `if(c, v, [c2, v2, …], [else])`, `between(x, lo, hi)`, `equals(a, b, eps)`, `in(x, a, b, …)`, `smooth([id,] x, [up, [down]])`, `random()` |
//!
//! `smooth` returns its target value: a still image is rendered after the smoothing has
//! settled. `random()` is fixed at 0.5 so images repeat exactly.

use std::collections::BTreeMap;

use glam::{IVec2, IVec3, Vec2, Vec3, Vec4};

use super::{Uniforms, Value};
use crate::properties::CustomUniform;

/// A custom uniform that couldn't be parsed or evaluated.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("custom uniform {name}: {message}")]
pub struct CustomError {
    /// The uniform or variable.
    pub name: String,
    /// What went wrong.
    pub message: String,
}

#[derive(Debug, Clone, PartialEq)]
enum Expr {
    Num(f64),
    Name(String),
    Unary(char, Box<Expr>),
    Binary(&'static str, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
    Swizzle(Box<Expr>, Vec<usize>),
    /// `.n`: a vector's component n, or a matrix's column n (so `m.1.2` is GLSL's
    /// `m[1][2]`, as Photon writes it; M24 task 1).
    Index(Box<Expr>, usize),
}

#[derive(Debug, Clone)]
struct Entry {
    uniform: bool,
    ty: String,
    name: String,
    expr: Expr,
}

/// A pack's parsed custom uniforms, in file order.
#[derive(Debug, Clone, Default)]
pub struct CustomUniforms {
    entries: Vec<Entry>,
}

impl CustomUniforms {
    /// Parses the custom uniforms of `shaders.properties`; those that don't parse are
    /// returned as errors and skipped.
    pub fn parse(list: &[CustomUniform]) -> (Self, Vec<CustomError>) {
        let mut entries = Vec::new();
        let mut errors = Vec::new();
        for u in list {
            match parse(&u.expression) {
                Ok(expr) => entries.push(Entry {
                    uniform: u.uniform,
                    ty: u.ty.clone(),
                    name: u.name.clone(),
                    expr,
                }),
                Err(message) => errors.push(CustomError {
                    name: u.name.clone(),
                    message,
                }),
            }
        }
        (Self { entries }, errors)
    }

    /// Number of parsed entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Evaluates every entry in order: uniforms are added to `uniforms` (as their declared
    /// type), variables are only visible to later expressions. An entry that fails is set
    /// to zero and reported.
    pub fn evaluate(&self, uniforms: &mut Uniforms) -> Vec<CustomError> {
        let mut locals: BTreeMap<String, Vec<f64>> = BTreeMap::new();
        let mut errors = Vec::new();
        for e in &self.entries {
            let value = eval(
                &e.expr,
                &Scope {
                    locals: &locals,
                    uniforms,
                },
            )
            .unwrap_or_else(|message| {
                errors.push(CustomError {
                    name: e.name.clone(),
                    message,
                });
                vec![0.0]
            });
            let typed = convert(&value, &e.ty);
            locals.insert(
                e.name.clone(),
                typed
                    .components()
                    .map_or(value, |c| c.into_iter().map(f64::from).collect()),
            );
            if e.uniform {
                uniforms.set(e.name.clone(), typed);
            }
        }
        errors
    }
}

/// A value as a uniform of type `ty` (missing components are 0, extra ones dropped).
fn convert(v: &[f64], ty: &str) -> Value {
    let c = |i: usize| v.get(i).copied().unwrap_or(0.0) as f32;
    let first = c(0);
    match ty {
        "int" => Value::Int(first.trunc() as i32),
        "bool" => Value::Bool(first != 0.0),
        "vec2" => Value::Vec2(Vec2::new(c(0), c(1))),
        "vec3" => Value::Vec3(Vec3::new(c(0), c(1), c(2))),
        "vec4" => Value::Vec4(Vec4::new(c(0), c(1), c(2), c(3))),
        "ivec2" => Value::IVec2(IVec2::new(c(0) as i32, c(1) as i32)),
        "ivec3" => Value::IVec3(IVec3::new(c(0) as i32, c(1) as i32, c(2) as i32)),
        _ => Value::Float(first),
    }
}

struct Scope<'a> {
    locals: &'a BTreeMap<String, Vec<f64>>,
    uniforms: &'a Uniforms,
}

impl Scope<'_> {
    fn lookup(&self, name: &str) -> Result<Vec<f64>, String> {
        if let Some(v) = self.locals.get(name) {
            return Ok(v.clone());
        }
        if let Some(v) = self.uniforms.get(name) {
            return v
                .components()
                .map(|c| c.into_iter().map(f64::from).collect())
                .ok_or_else(|| format!("{name} is a matrix"));
        }
        match name {
            "true" => return Ok(vec![1.0]),
            "false" => return Ok(vec![0.0]),
            "pi" | "PI" => return Ok(vec![std::f64::consts::PI]),
            _ => {}
        }
        // `biome_category` and `biome_precipitation` values (M24 task 1: Photon), in
        // OptiFine's order.
        if let Some(cat) = name.strip_prefix("CAT_") {
            const CATEGORIES: &[&str] = &[
                "NONE",
                "TAIGA",
                "EXTREME_HILLS",
                "JUNGLE",
                "MESA",
                "PLAINS",
                "SAVANNA",
                "ICY",
                "THE_END",
                "BEACH",
                "FOREST",
                "OCEAN",
                "DESERT",
                "RIVER",
                "SWAMP",
                "MUSHROOM",
                "NETHER",
                "MOUNTAIN",
                "UNDERGROUND",
            ];
            if let Some(i) = CATEGORIES.iter().position(|c| *c == cat) {
                return Ok(vec![i as f64]);
            }
        }
        if let Some(ppt) = name.strip_prefix("PPT_")
            && let Some(i) = ["NONE", "RAIN", "SNOW"].iter().position(|p| *p == ppt)
        {
            return Ok(vec![i as f64]);
        }
        if let Some(biome) = name.strip_prefix("BIOME_") {
            let lower = biome.to_ascii_lowercase();
            // A biome the game version doesn't have (another version's or a mod's) can't
            // be the current one: −1.
            let id = super::BIOMES
                .iter()
                .position(|b| *b == lower)
                .map_or(-1.0, |i| i as f64);
            return Ok(vec![id]);
        }
        Err(format!("unknown name {name}"))
    }
}

// --- parsing ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Ident(String),
    Op(&'static str),
}

const OPS: &[&str] = &[
    "&&", "||", "==", "!=", "<=", ">=", "<", ">", "!", "+", "-", "*", "/", "%", "(", ")", ",", ".",
];

fn lex(s: &str) -> Result<Vec<Tok>, String> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    // The last token was a name, `)` or an index, so `.0` is an index, not a number.
    let mut indexable = false;
    while i < b.len() {
        let c = b[i];
        if c == b'.' && indexable && b.get(i + 1).is_some_and(u8::is_ascii_digit) {
            let start = i + 1;
            i = start;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            out.push(Tok::Op("."));
            out.push(Tok::Num(s[start..i].parse().expect("digits")));
            continue;
        }
        indexable = false;
        if c.is_ascii_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() || (c == b'.' && b.get(i + 1).is_some_and(u8::is_ascii_digit))
        {
            let start = i;
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
                i += 1;
            }
            if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
                let mut j = i + 1;
                if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
                    j += 1;
                }
                if j < b.len() && b[j].is_ascii_digit() {
                    i = j;
                    while i < b.len() && b[i].is_ascii_digit() {
                        i += 1;
                    }
                }
            }
            let v = s[start..i]
                .parse()
                .map_err(|_| format!("bad number {}", &s[start..i]))?;
            out.push(Tok::Num(v));
        } else if c.is_ascii_alphabetic() || c == b'_' {
            let start = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            out.push(Tok::Ident(s[start..i].to_string()));
            indexable = true;
        } else if let Some(op) = OPS.iter().find(|op| s[i..].starts_with(**op)) {
            out.push(Tok::Op(op));
            i += op.len();
            indexable = *op == ")";
        } else {
            return Err(format!("unexpected character {:?}", c as char));
        }
    }
    Ok(out)
}

fn parse(s: &str) -> Result<Expr, String> {
    let toks = lex(s)?;
    let mut p = Parser {
        toks: &toks,
        pos: 0,
    };
    let e = p.binary(0)?;
    if p.pos != toks.len() {
        return Err(format!("unexpected {:?}", toks[p.pos]));
    }
    Ok(e)
}

struct Parser<'a> {
    toks: &'a [Tok],
    pos: usize,
}

/// Binary operators by precedence level, lowest first.
const LEVELS: &[&[&str]] = &[
    &["||"],
    &["&&"],
    &["==", "!="],
    &["<", "<=", ">", ">="],
    &["+", "-"],
    &["*", "/", "%"],
];

impl Parser<'_> {
    fn op(&self) -> Option<&'static str> {
        match self.toks.get(self.pos) {
            Some(Tok::Op(o)) => Some(o),
            _ => None,
        }
    }

    fn expect(&mut self, op: &str) -> Result<(), String> {
        if self.op() == Some(op) {
            self.pos += 1;
            Ok(())
        } else {
            Err(format!("expected {op}"))
        }
    }

    fn binary(&mut self, level: usize) -> Result<Expr, String> {
        if level == LEVELS.len() {
            return self.unary();
        }
        let mut lhs = self.binary(level + 1)?;
        while let Some(op) = self.op().filter(|o| LEVELS[level].contains(o)) {
            self.pos += 1;
            let rhs = self.binary(level + 1)?;
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn unary(&mut self) -> Result<Expr, String> {
        match self.op() {
            Some(o @ ("!" | "-" | "+")) => {
                self.pos += 1;
                let inner = self.unary()?;
                Ok(Expr::Unary(o.chars().next().expect("op"), Box::new(inner)))
            }
            _ => self.postfix(),
        }
    }

    fn postfix(&mut self) -> Result<Expr, String> {
        let mut e = self.primary()?;
        while self.op() == Some(".") {
            self.pos += 1;
            if let Some(Tok::Num(n)) = self.toks.get(self.pos) {
                self.pos += 1;
                e = Expr::Index(Box::new(e), *n as usize);
                continue;
            }
            let Some(Tok::Ident(sw)) = self.toks.get(self.pos) else {
                return Err("expected a swizzle after .".into());
            };
            self.pos += 1;
            let idx: Option<Vec<usize>> = sw
                .chars()
                .map(|c| match c {
                    'x' | 'r' | 's' => Some(0),
                    'y' | 'g' | 't' => Some(1),
                    'z' | 'b' | 'p' => Some(2),
                    'w' | 'a' | 'q' => Some(3),
                    _ => None,
                })
                .collect();
            match idx {
                Some(i) if (1..=4).contains(&i.len()) => e = Expr::Swizzle(Box::new(e), i),
                _ => return Err(format!("bad swizzle .{sw}")),
            }
        }
        Ok(e)
    }

    fn primary(&mut self) -> Result<Expr, String> {
        let tok = self
            .toks
            .get(self.pos)
            .cloned()
            .ok_or("expression ends early")?;
        self.pos += 1;
        match tok {
            Tok::Num(n) => Ok(Expr::Num(n)),
            Tok::Op("(") => {
                let e = self.binary(0)?;
                self.expect(")")?;
                Ok(e)
            }
            Tok::Ident(name) => {
                if self.op() == Some("(") {
                    self.pos += 1;
                    let mut args = Vec::new();
                    if self.op() != Some(")") {
                        loop {
                            args.push(self.binary(0)?);
                            if self.op() == Some(",") {
                                self.pos += 1;
                            } else {
                                break;
                            }
                        }
                    }
                    self.expect(")")?;
                    Ok(Expr::Call(name, args))
                } else {
                    Ok(Expr::Name(name))
                }
            }
            Tok::Op(o) => Err(format!("unexpected {o}")),
        }
    }
}

// --- evaluation ------------------------------------------------------------------------

fn truthy(v: &[f64]) -> bool {
    v.first().is_some_and(|&x| x != 0.0)
}

fn zip(a: &[f64], b: &[f64], f: impl Fn(f64, f64) -> f64) -> Vec<f64> {
    let n = a.len().max(b.len());
    let get = |v: &[f64], i: usize| {
        if v.len() == 1 {
            v[0]
        } else {
            v.get(i).copied().unwrap_or(0.0)
        }
    };
    (0..n).map(|i| f(get(a, i), get(b, i))).collect()
}

fn map(a: &[f64], f: impl Fn(f64) -> f64) -> Vec<f64> {
    a.iter().map(|&x| f(x)).collect()
}

fn eval(e: &Expr, scope: &Scope<'_>) -> Result<Vec<f64>, String> {
    Ok(match e {
        Expr::Num(n) => vec![*n],
        Expr::Name(n) => scope.lookup(n)?,
        Expr::Unary(op, inner) => {
            let v = eval(inner, scope)?;
            match op {
                '!' => vec![f64::from(u8::from(!truthy(&v)))],
                '-' => map(&v, |x| -x),
                _ => v,
            }
        }
        Expr::Binary(op, a, b) => {
            let (a, b) = (eval(a, scope)?, eval(b, scope)?);
            let bool_of = |x: bool| vec![f64::from(u8::from(x))];
            match *op {
                "+" => zip(&a, &b, |x, y| x + y),
                "-" => zip(&a, &b, |x, y| x - y),
                "*" => zip(&a, &b, |x, y| x * y),
                "/" => zip(&a, &b, |x, y| if y == 0.0 { 0.0 } else { x / y }),
                "%" => zip(&a, &b, |x, y| if y == 0.0 { 0.0 } else { x % y }),
                "<" => bool_of(a[0] < b[0]),
                "<=" => bool_of(a[0] <= b[0]),
                ">" => bool_of(a[0] > b[0]),
                ">=" => bool_of(a[0] >= b[0]),
                "==" => bool_of(a == b),
                "!=" => bool_of(a != b),
                "&&" => bool_of(truthy(&a) && truthy(&b)),
                _ => bool_of(truthy(&a) || truthy(&b)),
            }
        }
        Expr::Swizzle(inner, idx) => {
            let v = eval(inner, scope)?;
            idx.iter()
                .map(|&i| {
                    v.get(i)
                        .copied()
                        .ok_or_else(|| format!("swizzle past a {}-component value", v.len()))
                })
                .collect::<Result<_, _>>()?
        }
        Expr::Index(inner, i) => {
            // A matrix uniform's column.
            if let Expr::Name(name) = &**inner
                && !scope.locals.contains_key(name)
            {
                let column = match scope.uniforms.get(name) {
                    Some(Value::Mat3(m)) => (*i < 3).then(|| m.col(*i).to_array().to_vec()),
                    Some(Value::Mat4(m)) => (*i < 4).then(|| m.col(*i).to_array().to_vec()),
                    _ => None,
                };
                if let Some(c) = column {
                    return Ok(c.into_iter().map(f64::from).collect());
                }
            }
            let v = eval(inner, scope)?;
            vec![
                *v.get(*i)
                    .ok_or_else(|| format!("index {i} past a {}-component value", v.len()))?,
            ]
        }
        Expr::Call(name, args) => call(name, args, scope)?,
    })
}

fn call(name: &str, args: &[Expr], scope: &Scope<'_>) -> Result<Vec<f64>, String> {
    // `if` evaluates lazily: (cond, value)… pairs and an optional else.
    if name == "if" {
        let mut i = 0;
        while i + 1 < args.len() {
            if truthy(&eval(&args[i], scope)?) {
                return eval(&args[i + 1], scope);
            }
            i += 2;
        }
        return if i < args.len() {
            eval(&args[i], scope)
        } else {
            Ok(vec![0.0])
        };
    }
    let v: Vec<Vec<f64>> = args
        .iter()
        .map(|a| eval(a, scope))
        .collect::<Result<_, _>>()?;
    let arity = |n: usize| -> Result<(), String> {
        if v.len() == n {
            Ok(())
        } else {
            Err(format!("{name} takes {n} argument(s), got {}", v.len()))
        }
    };
    let one = |f: fn(f64) -> f64| -> Result<Vec<f64>, String> {
        arity(1)?;
        Ok(map(&v[0], f))
    };
    let bool_of = |x: bool| vec![f64::from(u8::from(x))];
    match name {
        "sin" => one(f64::sin),
        "cos" => one(f64::cos),
        "tan" => one(f64::tan),
        "asin" => one(f64::asin),
        "acos" => one(f64::acos),
        "atan" if v.len() == 2 => Ok(zip(&v[0], &v[1], f64::atan2)),
        "atan" => one(f64::atan),
        "atan2" => {
            arity(2)?;
            Ok(zip(&v[0], &v[1], f64::atan2))
        }
        "torad" => one(f64::to_radians),
        "todeg" => one(f64::to_degrees),
        "abs" => one(f64::abs),
        "floor" => one(f64::floor),
        "ceil" => one(f64::ceil),
        "round" => one(f64::round),
        "exp" => one(f64::exp),
        "exp2" => one(f64::exp2),
        "log" => one(f64::ln),
        "log2" => one(f64::log2),
        "sqrt" => one(f64::sqrt),
        "frac" => one(|x| x - x.floor()),
        "signum" => one(|x| if x == 0.0 { 0.0 } else { x.signum() }),
        "pow" => {
            arity(2)?;
            Ok(zip(&v[0], &v[1], f64::powf))
        }
        "fmod" => {
            arity(2)?;
            Ok(zip(&v[0], &v[1], |x, y| {
                if y == 0.0 {
                    0.0
                } else {
                    x - y * (x / y).floor()
                }
            }))
        }
        "min" | "max" if !v.is_empty() => Ok(v[1..].iter().fold(v[0].clone(), |acc, x| {
            zip(&acc, x, if name == "min" { f64::min } else { f64::max })
        })),
        "clamp" => {
            arity(3)?;
            Ok(zip(&zip(&v[0], &v[1], f64::max), &v[2], f64::min))
        }
        "between" => {
            arity(3)?;
            Ok(bool_of(v[0][0] >= v[1][0] && v[0][0] <= v[2][0]))
        }
        "equals" => {
            arity(3)?;
            Ok(bool_of((v[0][0] - v[1][0]).abs() <= v[2][0]))
        }
        "in" if !v.is_empty() => Ok(bool_of(v[1..].iter().any(|x| *x == v[0]))),
        // A still image is rendered once smoothing has settled: the target value.
        "smooth" => match v.len() {
            1..=3 => Ok(v[0].clone()),
            4 => Ok(v[1].clone()),
            n => Err(format!("smooth takes 1–4 arguments, got {n}")),
        },
        "random" => Ok(vec![0.5]),
        "vec2" | "vec3" | "vec4" => {
            let n = usize::from(name.as_bytes()[3] - b'0');
            let flat: Vec<f64> = v.concat();
            match flat.len() {
                1 => Ok(vec![flat[0]; n]),
                l if l == n => Ok(flat),
                l => Err(format!("{name} needs {n} components, got {l}")),
            }
        }
        _ => Err(format!("unknown function {name}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(list: &[(&str, bool, &str, &str)], base: &Uniforms) -> (Uniforms, Vec<CustomError>) {
        let list: Vec<CustomUniform> = list
            .iter()
            .map(|(ty, uniform, name, expr)| CustomUniform {
                uniform: *uniform,
                ty: ty.to_string(),
                name: name.to_string(),
                expression: expr.to_string(),
            })
            .collect();
        let (c, parse_errors) = CustomUniforms::parse(&list);
        let mut u = base.clone();
        let mut errors = c.evaluate(&mut u);
        errors.extend(parse_errors);
        (u, errors)
    }

    fn eval_str(s: &str) -> Vec<f64> {
        let mut base = Uniforms::default();
        base.set("frameCounter", Value::Int(13));
        base.set("cameraPosition", Value::Vec3(Vec3::new(1.0, 120.5, -3.0)));
        base.set("biome", Value::Int(40));
        base.set(
            "gbufferModelViewInverse",
            Value::Mat4(glam::Mat4::from_cols_array(&[
                1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0, 13.0, 14.0, 15.0,
                16.0,
            ])),
        );
        eval(
            &parse(s).unwrap(),
            &Scope {
                locals: &BTreeMap::new(),
                uniforms: &base,
            },
        )
        .unwrap()
    }

    #[test]
    fn arithmetic_precedence_and_logic() {
        assert_eq!(eval_str("1 + 2 * 3 - 4 / 2"), [5.0]);
        assert_eq!(eval_str("-(2 + 3) * 2"), [-10.0]);
        assert_eq!(eval_str("frameCounter % 8"), [5.0]);
        assert_eq!(eval_str("1 < 2 && 3 >= 3 || 0"), [1.0]);
        assert_eq!(eval_str("!(1 == 1) || 2 != 2"), [0.0]);
        assert_eq!(eval_str("1.5e2 + .5"), [150.5]);
        assert_eq!(eval_str("cameraPosition.y"), [120.5]);
        assert_eq!(eval_str("cameraPosition.zx"), [-3.0, 1.0]);
        assert_eq!(eval_str("vec3(1, 2, 3) * 2"), [2.0, 4.0, 6.0]);
        assert_eq!(eval_str("vec2(cameraPosition.x, 4) + vec2(1)"), [2.0, 5.0]);
    }

    /// M24 task 1: `m.c.r` is column c, row r (Photon's sun direction).
    #[test]
    fn numeric_indexes_reach_matrix_elements() {
        assert_eq!(eval_str("gbufferModelViewInverse.0.0"), [1.0]);
        assert_eq!(eval_str("gbufferModelViewInverse.1.0"), [5.0]);
        assert_eq!(eval_str("gbufferModelViewInverse.2.1 * 2"), [20.0]);
        assert_eq!(
            eval_str("gbufferModelViewInverse.3"),
            [13.0, 14.0, 15.0, 16.0]
        );
        assert_eq!(eval_str("cameraPosition.1 + vec2(1, 2).1"), [122.5]);
        assert_eq!(eval_str("(cameraPosition).2"), [-3.0]);
        assert_eq!(eval_str("2.5 + .5"), [3.0]);
        assert_eq!(eval_str("CAT_DESERT + PPT_SNOW"), [14.0]);
    }

    #[test]
    fn functions() {
        assert_eq!(eval_str("frac(1.25)"), [0.25]);
        assert_eq!(eval_str("frac(-0.25)"), [0.75]);
        assert_eq!(eval_str("clamp(5, 0, 1) + clamp(-5, 0, 1)"), [1.0]);
        assert_eq!(eval_str("max(1, 7, 3) + min(4, 2)"), [9.0]);
        assert_eq!(eval_str("abs(-2) * signum(-3) * signum(0)"), [-0.0]);
        assert_eq!(eval_str("if(0, 1, 0, 2, 3)"), [3.0]);
        assert_eq!(eval_str("if(0, 1, 1, 2, 3)"), [2.0]);
        assert_eq!(eval_str("if(0, 1)"), [0.0]);
        assert_eq!(eval_str("in(biome, BIOME_DESERT, BIOME_PLAINS)"), [1.0]);
        assert_eq!(eval_str("in(biome, BIOME_DESERT)"), [0.0]);
        assert_eq!(eval_str("BIOME_SOME_MODDED_CAVES"), [-1.0]);
        assert_eq!(
            eval_str("between(0.5, 0, 1) + equals(1.0, 1.05, 0.1)"),
            [2.0]
        );
        assert_eq!(eval_str("smooth(3, 0.75, 10, 10) + smooth(0.25)"), [1.0]);
        assert_eq!(eval_str("fmod(-1, 4) + pow(2, 3) + sqrt(16)"), [15.0]);
        assert!((eval_str("sin(pi / 2)")[0] - 1.0).abs() < 1e-12);
        assert!((eval_str("todeg(atan2(1, 1))")[0] - 45.0).abs() < 1e-9);
    }

    #[test]
    fn variables_types_and_errors() {
        let mut base = Uniforms::default();
        base.set("sunAngle", Value::Float(0.3));
        let (u, errors) = run(
            &[
                ("float", false, "half", "sunAngle * 0.5"),
                ("float", true, "doubled", "half * 4"),
                ("int", true, "truncated", "-2.7"),
                ("bool", true, "flag", "doubled > 0.5"),
                ("vec3", true, "v", "vec3(1, 2, 3).zyx"),
                ("float", true, "broken", "nonsense + 1"),
                ("float", true, "unparsable", "1 +"),
            ],
            &base,
        );
        assert!((u.float("doubled").unwrap() - 0.6).abs() < 1e-6);
        assert!(u.get("half").is_none(), "variables aren't uniforms");
        assert_eq!(u.get("truncated"), Some(&Value::Int(-2)));
        assert_eq!(u.get("flag"), Some(&Value::Bool(true)));
        assert_eq!(u.get("v"), Some(&Value::Vec3(Vec3::new(3.0, 2.0, 1.0))));
        assert_eq!(u.get("broken"), Some(&Value::Float(0.0)));
        assert!(u.get("unparsable").is_none());
        let names: Vec<&str> = errors.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["broken", "unparsable"]);
    }

    #[test]
    fn bsl_time_uniforms_match_hand_maths() {
        // BSL's timeAngle chain at noon (sunAngle 0.25) and the shadowFade formula.
        let list = [
            ("float", false, "tAmin", "frac(sunAngle - 0.033333333)"),
            (
                "float",
                false,
                "tAlin",
                "if(tAmin < 0.433333333, tAmin * 1.15384615385, tAmin * 0.882352941176 + 0.117647058824)",
            ),
            ("float", false, "hA", "if(tAlin > 0.5, 1.0, 0.0)"),
            ("float", false, "tAfrc", "frac(tAlin * 2.0)"),
            (
                "float",
                false,
                "tAfrs",
                "tAfrc * tAfrc * (3.0 - 2.0 * tAfrc)",
            ),
            ("float", false, "tAmix", "if(hA < 0.5, 0.3, -0.1)"),
            (
                "float",
                true,
                "timeAngle",
                "(tAfrc * (1.0 - tAmix) + tAfrs * tAmix + hA) * 0.5",
            ),
            (
                "float",
                true,
                "shadowFade",
                "clamp(1.0 - (abs(abs(sunAngle - 0.5) - 0.25) - 0.23) * 100.0, 0.0, 1.0)",
            ),
            (
                "float",
                true,
                "timeBrightness",
                "max(sin(timeAngle * 6.28318530718), 0.0)",
            ),
        ];
        let mut base = Uniforms::default();
        base.set("sunAngle", Value::Float(0.25));
        let (u, errors) = run(&list, &base);
        assert!(errors.is_empty(), "{errors:?}");
        // By hand: tAmin = 0.216667, tAlin = 0.25, hA = 0, tAfrc = 0.5, tAfrs = 0.5,
        // tAmix = 0.3 → timeAngle = (0.5·0.7 + 0.5·0.3) / 2 = 0.25; shadowFade = 1;
        // timeBrightness = sin(π/2) = 1.
        let tolerance = 1e-5;
        assert!((u.float("timeAngle").unwrap() - 0.25).abs() < tolerance);
        assert_eq!(u.float("shadowFade"), Some(1.0));
        assert!((u.float("timeBrightness").unwrap() - 1.0).abs() < tolerance);
        // At sunset (0.5): shadows have faded out; by hand tAlin = 0.529412, hA = 1,
        // tAfrc = 0.058824, tAfrs = 0.009966, tAmix = −0.1 → timeAngle = 0.531853.
        base.set("sunAngle", Value::Float(0.5));
        let (u, _) = run(&list, &base);
        assert_eq!(u.float("shadowFade"), Some(0.0));
        assert!((u.float("timeAngle").unwrap() - 0.531853).abs() < tolerance);
    }
}
