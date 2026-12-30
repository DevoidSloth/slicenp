//! Custom G-code templates: `[var]`, `{expr}`, `{if}/{elsif}/{else}/{endif}`,
//! `{local x = ...}`. The syntax is the one users already have in their
//! printer profiles.

use crate::{Error, Result};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Num(f64),
    Int(i64),
    Bool(bool),
    Str(String),
    List(Vec<Val>),
}
impl From<f64> for Val {
    fn from(x: f64) -> Val {
        Val::Num(x)
    }
}
impl From<i64> for Val {
    fn from(x: i64) -> Val {
        Val::Int(x)
    }
}
impl From<bool> for Val {
    fn from(x: bool) -> Val {
        Val::Bool(x)
    }
}
impl From<&str> for Val {
    fn from(x: &str) -> Val {
        Val::Str(x.into())
    }
}
impl From<String> for Val {
    fn from(x: String) -> Val {
        Val::Str(x)
    }
}
impl<T: Into<Val>> From<Vec<T>> for Val {
    fn from(x: Vec<T>) -> Val {
        Val::List(x.into_iter().map(Into::into).collect())
    }
}
impl Val {
    /// Profile JSON stores everything as strings; recover numbers where possible.
    pub fn from_json(v: &serde_json::Value) -> Val {
        use serde_json::Value as J;
        match v {
            J::Array(a) => Val::List(a.iter().map(Val::from_json).collect()),
            J::Bool(b) => Val::Bool(*b),
            J::Number(n) => n.as_i64().map(Val::Int).unwrap_or(Val::Num(n.as_f64().unwrap_or(0.0))),
            J::String(s) => {
                let t = s.trim().trim_end_matches('%');
                if let Ok(i) = t.parse::<i64>() {
                    Val::Int(i)
                } else if let Ok(f) = t.parse::<f64>() {
                    if f.is_finite() { Val::Num(f) } else { Val::Str(s.clone()) }
                } else {
                    Val::Str(s.clone())
                }
            }
            _ => Val::Str(String::new()),
        }
    }
    fn scalar(&self) -> Val {
        match self {
            Val::List(l) => l.first().cloned().unwrap_or(Val::Str(String::new())),
            v => v.clone(),
        }
    }
    fn num(&self) -> Result<f64> {
        match self.scalar() {
            Val::Num(x) => Ok(x),
            Val::Int(i) => Ok(i as f64),
            Val::Bool(b) => Ok(b as i32 as f64),
            Val::Str(s) if s.is_empty() || s == "false" => Ok(0.0),
            Val::Str(s) if s == "true" => Ok(1.0),
            Val::Str(s) => s.trim().trim_end_matches('%').parse().map_err(|_| err(format!("'{s}' is not a number"))),
            Val::List(_) => Ok(0.0),
        }
    }
    fn truth(&self) -> bool {
        match self.scalar() {
            Val::Bool(b) => b,
            Val::Num(x) => x != 0.0,
            Val::Int(i) => i != 0,
            Val::Str(s) => !s.is_empty() && s != "0",
            Val::List(_) => false,
        }
    }
    fn text(&self) -> String {
        match self {
            Val::Num(x) => {
                let s = format!("{x:.6}");
                s.trim_end_matches('0').trim_end_matches('.').to_string()
            }
            Val::Int(i) => i.to_string(),
            Val::Bool(b) => b.to_string(),
            Val::Str(s) => s.clone(),
            Val::List(_) => self.scalar().text(),
        }
    }
    fn is_int(&self) -> bool {
        matches!(self.scalar(), Val::Int(_) | Val::Bool(_))
    }
}

fn err(m: impl Into<String>) -> Error {
    Error::Template(m.into())
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Int(i64),
    Str(String),
    Re(String),
    Id(String),
    Op(&'static str),
}

const OPS: [&str; 27] = [
    "==", "!=", "<=", ">=", "&&", "||", "=~", "!~", "<>", "+", "-", "*", "/", "%", "<", ">", "=", "!", "(", ")", "[", "]", ",", "?", ":", ";", "~",
];

fn lex(s: &str) -> Result<Vec<Tok>> {
    let b = s.as_bytes();
    let mut i = 0;
    let mut out: Vec<Tok> = vec![];
    'next: while i < b.len() {
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let regex_ok = matches!(out.last(), Some(Tok::Op("=~" | "!~" | "," | "(")));
        if c == b'"' || (c == b'/' && regex_ok) {
            let mut v = vec![];
            i += 1;
            while i < b.len() && b[i] != c {
                if b[i] == b'\\' && i + 1 < b.len() {
                    i += 1;
                    if c == b'"' {
                        v.push(if b[i] == b'n' { b'\n' } else { b[i] });
                    } else {
                        if b[i] != b'/' {
                            v.push(b'\\');
                        }
                        v.push(b[i]);
                    }
                } else {
                    v.push(b[i]);
                }
                i += 1;
            }
            i += 1;
            let v = String::from_utf8_lossy(&v).into_owned();
            out.push(if c == b'"' { Tok::Str(v) } else { Tok::Re(v) });
            continue;
        }
        if c.is_ascii_digit() || (c == b'.' && b.get(i + 1).is_some_and(u8::is_ascii_digit)) {
            let st = i;
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
                i += 1;
            }
            let t = &s[st..i];
            out.push(match t.parse::<i64>() {
                Ok(n) => Tok::Int(n),
                _ => Tok::Num(t.parse().map_err(|_| err(format!("bad number '{t}'")))?),
            });
            continue;
        }
        if c.is_ascii_alphabetic() || c == b'_' {
            let st = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            out.push(Tok::Id(s[st..i].to_string()));
            continue;
        }
        for o in OPS {
            if b[i..].starts_with(o.as_bytes()) {
                out.push(Tok::Op(if o == "<>" { "!=" } else { o }));
                i += o.len();
                continue 'next;
            }
        }
        return Err(err(format!("unexpected character '{}' in {{{s}}}", s[i..].chars().next().unwrap_or('?'))));
    }
    Ok(out)
}

pub type Vars = HashMap<String, Val>;

struct Eval<'a> {
    t: Vec<Tok>,
    i: usize,
    vars: &'a Vars,
    locals: Vars,
    /// Names in `locals` that outlive the template.
    globals: HashSet<String>,
    /// False while skipping the untaken side of a ternary or short-circuit.
    live: bool,
    depth: usize,
}

impl Eval<'_> {
    fn op(&mut self, o: &str) -> bool {
        if matches!(self.t.get(self.i), Some(Tok::Op(x)) if *x == o) {
            self.i += 1;
            return true;
        }
        false
    }
    fn word(&mut self, w: &str) -> bool {
        if matches!(self.t.get(self.i), Some(Tok::Id(x)) if x == w) {
            self.i += 1;
            return true;
        }
        false
    }
    fn need(&mut self, o: &str) -> Result<()> {
        if self.op(o) { Ok(()) } else { Err(err(format!("expected '{o}'"))) }
    }
    fn expr(&mut self) -> Result<Val> {
        self.depth += 1;
        if self.depth > 100 {
            return Err(err("expression nested too deeply"));
        }
        let c = self.or()?;
        let r = if self.op("?") {
            let was = self.live;
            let t = c.truth();
            self.live = was && t;
            let a = self.expr()?;
            self.need(":")?;
            self.live = was && !t;
            let b = self.expr()?;
            self.live = was;
            if t { a } else { b }
        } else {
            c
        };
        self.depth -= 1;
        Ok(r)
    }
    fn or(&mut self) -> Result<Val> {
        let mut a = self.and()?;
        while self.op("||") || self.word("or") {
            let was = self.live;
            self.live = was && !a.truth();
            let b = self.and()?;
            self.live = was;
            a = Val::Bool(a.truth() || b.truth());
        }
        Ok(a)
    }
    fn and(&mut self) -> Result<Val> {
        let mut a = self.cmp()?;
        while self.op("&&") || self.word("and") {
            let was = self.live;
            self.live = was && a.truth();
            let b = self.cmp()?;
            self.live = was;
            a = Val::Bool(a.truth() && b.truth());
        }
        Ok(a)
    }
    fn cmp(&mut self) -> Result<Val> {
        let mut a = self.sum()?;
        loop {
            let o = match self.t.get(self.i) {
                Some(Tok::Op(o @ ("==" | "!=" | "<" | ">" | "<=" | ">=" | "=~" | "!~"))) => *o,
                _ => return Ok(a),
            };
            self.i += 1;
            if o == "=~" || o == "!~" {
                let Some(Tok::Re(r)) = self.t.get(self.i).cloned() else { return Err(err("expected a /regex/")) };
                self.i += 1;
                a = Val::Bool(matches(&a.text(), &r)? == (o == "=~"));
                continue;
            }
            let b = self.sum()?;
            let ord = match (a.scalar(), b.scalar()) {
                (Val::Str(x), Val::Str(y)) => x.cmp(&y),
                (x, y) if matches!(x, Val::Str(_)) || matches!(y, Val::Str(_)) => match (x.num(), y.num()) {
                    (Ok(p), Ok(q)) => p.total_cmp(&q),
                    _ => x.text().cmp(&y.text()),
                },
                (x, y) => {
                    let (p, q) = (x.num()?, y.num()?);
                    if (p - q).abs() < 1e-9 { std::cmp::Ordering::Equal } else { p.total_cmp(&q) }
                }
            };
            a = Val::Bool(match o {
                "==" => ord.is_eq(),
                "!=" => ord.is_ne(),
                "<" => ord.is_lt(),
                ">" => ord.is_gt(),
                "<=" => ord.is_le(),
                _ => ord.is_ge(),
            });
        }
    }
    fn sum(&mut self) -> Result<Val> {
        let mut a = self.prod()?;
        loop {
            let plus = self.op("+");
            if !plus && !self.op("-") {
                return Ok(a);
            }
            let b = self.prod()?;
            a = if plus && (matches!(a.scalar(), Val::Str(_)) || matches!(b.scalar(), Val::Str(_))) {
                Val::Str(a.text() + &b.text())
            } else {
                arith(&a, &b, if plus { '+' } else { '-' })?
            };
        }
    }
    fn prod(&mut self) -> Result<Val> {
        let mut a = self.unary()?;
        loop {
            let c = if self.op("*") {
                '*'
            } else if self.op("/") {
                '/'
            } else if self.op("%") {
                '%'
            } else {
                return Ok(a);
            };
            let b = self.unary()?;
            a = if self.live { arith(&a, &b, c)? } else { Val::Int(0) };
        }
    }
    fn unary(&mut self) -> Result<Val> {
        if self.op("-") {
            let v = self.unary()?;
            return arith(&Val::Int(0), &v, '-');
        }
        if self.op("+") {
            return self.unary();
        }
        if self.op("!") || self.word("not") {
            return Ok(Val::Bool(!self.unary()?.truth()));
        }
        // `~name` uses a string as a regular expression; one_of() accepts both.
        self.op("~");
        self.atom()
    }
    fn get(&self, n: &str) -> Option<&Val> {
        self.locals.get(n).or_else(|| self.vars.get(n))
    }
    /// `[local|global] name = expr` or `name[index] = expr`. False if the next tokens are neither.
    fn assignment(&mut self) -> Result<bool> {
        let is = |k: usize, o: &str| matches!(self.t.get(k), Some(Tok::Op(x)) if *x == o);
        let id = |k: usize| match self.t.get(k) {
            Some(Tok::Id(n)) => Some(n.clone()),
            _ => None,
        };
        let i = self.i;
        let Some(head) = id(i) else { return Ok(false) };
        let scope = (head == "local" || head == "global") && id(i + 1).is_some();
        let at = i + scope as usize;
        let name = id(at).unwrap_or_default();
        let mut index = None;
        if is(at + 1, "=") {
            self.i = at + 2;
        } else if !scope && is(at + 1, "[") {
            let mut depth = 0;
            let close = (at + 1..self.t.len()).find(|k| {
                depth += is(*k, "[") as i32 - is(*k, "]") as i32;
                depth == 0
            });
            if !close.is_some_and(|c| is(c + 1, "=")) {
                return Ok(false);
            }
            self.i = at + 2;
            index = Some(self.expr()?);
            self.i += 2;
        } else {
            return Ok(false);
        }
        let mut v = self.expr()?;
        if !self.live {
            return Ok(true);
        }
        if let Some(k) = index {
            let k = k.num()?;
            match self.get(&name) {
                Some(Val::List(l)) if k >= 0.0 && (k as usize) < l.len() => {
                    let mut l = l.clone();
                    l[k as usize] = v;
                    v = Val::List(l);
                }
                _ => return Err(err(format!("cannot assign to {name}[{k}]"))),
            }
        }
        if head == "local" && scope {
            self.globals.remove(&name);
        } else if scope || !self.locals.contains_key(&name) {
            self.globals.insert(name.clone());
        }
        self.locals.insert(name, v);
        Ok(true)
    }
    fn atom(&mut self) -> Result<Val> {
        let t = self.t.get(self.i).cloned().ok_or_else(|| err("unexpected end of expression"))?;
        self.i += 1;
        match t {
            Tok::Num(x) => Ok(Val::Num(x)),
            Tok::Int(x) => Ok(Val::Int(x)),
            Tok::Str(s) | Tok::Re(s) => Ok(Val::Str(s)),
            Tok::Op("(") => {
                let v = self.expr()?;
                if !self.op(",") {
                    self.need(")")?;
                    return Ok(v);
                }
                let mut l = vec![v];
                while !self.op(")") {
                    l.push(self.expr()?);
                    if !self.op(",") {
                        self.need(")")?;
                        break;
                    }
                }
                Ok(Val::List(l))
            }
            Tok::Id(n) if n == "true" || n == "false" => Ok(Val::Bool(n == "true")),
            Tok::Id(n) if n != "and" && n != "or" && self.op("(") => {
                let mut a = vec![];
                if !self.op(")") {
                    loop {
                        a.push(self.expr()?);
                        if self.op(")") {
                            break;
                        }
                        self.need(",")?;
                    }
                }
                if self.live { call(&n, &a) } else { Ok(Val::Int(0)) }
            }
            Tok::Id(n) => {
                let v = self.get(&n).cloned();
                let idx = if self.op("[") {
                    let x = self.expr()?;
                    self.need("]")?;
                    Some(x)
                } else {
                    None
                };
                let v = match v {
                    Some(v) => v,
                    None if !self.live => return Ok(Val::Int(0)),
                    None => return Err(err(format!("unknown variable '{n}'"))),
                };
                match (idx, v) {
                    (None, v) => Ok(v),
                    // Out-of-range indices fall back to the first value: profiles
                    // often hold one entry for all extruders.
                    (Some(i), Val::List(l)) => {
                        let i = i.num()?.max(0.0) as usize;
                        Ok(l.get(i).or(l.first()).cloned().unwrap_or(Val::Str(String::new())))
                    }
                    (Some(_), v) => Ok(v),
                }
            }
            t => Err(err(format!("unexpected token {t:?}"))),
        }
    }
}

fn arith(a: &Val, b: &Val, o: char) -> Result<Val> {
    let (x, y) = (a.num()?, b.num()?);
    let ints = a.is_int() && b.is_int();
    if matches!(o, '/' | '%') && y == 0.0 {
        return Err(err("division by zero"));
    }
    let r = match o {
        '+' => x + y,
        '-' => x - y,
        '*' => x * y,
        '/' if ints => (x / y).trunc(),
        '/' => x / y,
        _ => x % y,
    };
    Ok(if ints { Val::Int(r as i64) } else { Val::Num(r) })
}

fn matches(s: &str, re: &str) -> Result<bool> {
    // Profile regexes must cover the whole string.
    let r = regex_lite::Regex::new(&format!("(?s)^(?:{re})$")).map_err(|e| err(e.to_string()))?;
    Ok(r.is_match(s))
}

fn call(n: &str, a: &[Val]) -> Result<Val> {
    let x = |i: usize| a.get(i).ok_or_else(|| err(format!("{n}() needs more arguments")));
    let f = |i: usize| x(i)?.num();
    let ints = a.iter().all(Val::is_int);
    let mk = |v: f64| if ints { Val::Int(v as i64) } else { Val::Num(v) };
    Ok(match n {
        "min" => mk(a.iter().map(Val::num).collect::<Result<Vec<_>>>()?.into_iter().fold(f64::INFINITY, f64::min)),
        "max" => mk(a.iter().map(Val::num).collect::<Result<Vec<_>>>()?.into_iter().fold(f64::NEG_INFINITY, f64::max)),
        "int" => Val::Int(f(0)?.trunc() as i64),
        "round" => Val::Int(f(0)?.round() as i64),
        "floor" => Val::Int(f(0)?.floor() as i64),
        "ceil" => Val::Int(f(0)?.ceil() as i64),
        "abs" => mk(f(0)?.abs()),
        "sqrt" => Val::Num(f(0)?.max(0.0).sqrt()),
        // Deterministic on purpose: identical input must give identical G-code.
        "random" => mk((f(0)? + f(1)?) / 2.0),
        "digits" | "zdigits" => {
            let (w, d) = (f(1)? as usize, a.get(2).map_or(Ok(0.0), Val::num)? as usize);
            let s = format!("{:.*}", d.min(12), f(0)?);
            let pad = if n == "digits" { ' ' } else { '0' };
            Val::Str(std::iter::repeat_n(pad, w.min(64).saturating_sub(s.len())).collect::<String>() + &s)
        }
        "size" => Val::Int(match x(0)? {
            Val::List(l) => l.len() as i64,
            _ => 1,
        }),
        "empty" => Val::Bool(matches!(x(0)?, Val::List(l) if l.is_empty())),
        "is_nil" => Val::Bool(matches!(x(0)?.scalar(), Val::Str(s) if s == "nil" || s.is_empty())),
        "one_of" => {
            let s = x(0)?.text();
            let mut hit = false;
            for p in &a[1..] {
                let p = p.text();
                hit |= p == s || matches(&s, &p).unwrap_or(false);
            }
            Val::Bool(hit)
        }
        "interpolate_table" => {
            let q = f(0)?;
            let mut t = vec![];
            for r in &a[1..] {
                match r {
                    Val::List(l) if l.len() == 2 => t.push((l[0].num()?, l[1].num()?)),
                    _ => return Err(err("interpolate_table() rows are (x, y)")),
                }
            }
            let (Some(first), Some(last)) = (t.first(), t.last()) else { return Err(err("interpolate_table() needs rows")) };
            if q <= first.0 {
                return Ok(Val::Num(first.1));
            }
            Val::Num(t.windows(2).find(|w| q <= w[1].0).map_or(last.1, |w| w[0].1 + (w[1].1 - w[0].1) * (q - w[0].0) / (w[1].0 - w[0].0).max(1e-12)))
        }
        _ => return Err(err(format!("unknown function {n}()"))),
    })
}

/// Renders a template. Unknown variables in live branches are errors: silently
/// dropping a temperature or coordinate from start G-code is dangerous.
pub fn render(src: &str, vars: &Vars) -> Result<String> {
    Ok(run(src, vars)?.0)
}
/// Like `render`, and keeps variables the template declares `global` for later templates.
pub fn render_keep(src: &str, vars: &mut Vars) -> Result<String> {
    let (out, globals) = run(src, vars)?;
    vars.extend(globals);
    Ok(out)
}

fn run(src: &str, vars: &Vars) -> Result<(String, Vars)> {
    let b = src.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut locals = Vars::new();
    let mut globals = HashSet::new();
    // (this branch live, some branch already taken, parent live)
    let mut st: Vec<(bool, bool, bool)> = vec![];
    let mut i = 0;
    let line = |i: usize| src[..i].matches('\n').count() + 1;
    while i < b.len() {
        let live = st.last().is_none_or(|s| s.0);
        let at = |e: Error| err(format!("line {}: {}", line(i), e.to_string().trim_start_matches("Template error: ")));
        match b[i] {
            b'{' => {
                let mut j = i + 1;
                let mut q = 0u8;
                while j < b.len() && (q != 0 || b[j] != b'}') {
                    if b[j] == b'"' {
                        q ^= 1;
                    }
                    j += 1;
                }
                if j >= b.len() {
                    return Err(at(err("unclosed '{'")));
                }
                let toks = lex(&src[i + 1..j]).map_err(at)?;
                let mut e = Eval { t: toks, i: 0, vars, locals: std::mem::take(&mut locals), globals: std::mem::take(&mut globals), live, depth: 0 };
                let mut emit = String::new();
                while e.i < e.t.len() {
                    let live = st.last().is_none_or(|s| s.0);
                    e.live = live;
                    if e.op(";") {
                        continue;
                    }
                    if e.word("if") {
                        let c = e.expr().map_err(at)?.truth();
                        e.word("then");
                        st.push((live && c, c, live));
                    } else if e.word("elsif") {
                        let s = *st.last().ok_or_else(|| at(err("elsif without if")))?;
                        e.live = s.2 && !s.1;
                        let c = e.expr().map_err(at)?.truth();
                        e.word("then");
                        *st.last_mut().unwrap() = (s.2 && !s.1 && c, s.1 || c, s.2);
                    } else if e.word("else") {
                        let s = st.last_mut().ok_or_else(|| at(err("else without if")))?;
                        *s = (s.2 && !s.1, true, s.2);
                    } else if e.word("endif") {
                        st.pop().ok_or_else(|| at(err("endif without if")))?;
                    } else if !e.assignment().map_err(at)? {
                        let v = e.expr().map_err(at)?;
                        if live {
                            emit += &v.text();
                        }
                    }
                }
                (locals, globals) = (e.locals, e.globals);
                out.extend(emit.as_bytes());
                i = j + 1;
            }
            // [list[index]]
            b'[' if nested(&src[i..]).is_some() => {
                let n = nested(&src[i..]).unwrap_or(0);
                if live {
                    let t = lex(&src[i + 1..i + n]).map_err(at)?;
                    let mut e = Eval { t, i: 0, vars, locals: std::mem::take(&mut locals), globals: HashSet::new(), live, depth: 0 };
                    let v = e.expr().map_err(at)?;
                    if e.i < e.t.len() {
                        return Err(at(err(format!("cannot read {}", &src[i..=i + n]))));
                    }
                    out.extend(v.text().as_bytes());
                    locals = e.locals;
                }
                i += n + 1;
            }
            b'[' => {
                let j = src[i..].find(']').map(|k| i + k);
                let name = j.map(|j| &src[i + 1..j]).filter(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') && !n.as_bytes()[0].is_ascii_digit());
                match name {
                    Some(n) => {
                        if live {
                            let get = |k: &str| locals.get(k).or_else(|| vars.get(k));
                            let v = match get(n) {
                                Some(v) => v.text(),
                                None => match n.rsplit_once('_').and_then(|(h, t)| Some((get(h)?, t.parse::<usize>().ok()?))) {
                                    Some((Val::List(l), k)) => l.get(k).or(l.first()).map_or(String::new(), Val::text),
                                    Some((v, _)) => v.text(),
                                    None => return Err(at(err(format!("unknown variable '{n}'")))),
                                },
                            };
                            out.extend(v.as_bytes());
                        }
                        i = j.unwrap() + 1;
                    }
                    None => {
                        if live {
                            out.push(b'[');
                        }
                        i += 1;
                    }
                }
            }
            c => {
                if live {
                    out.push(c);
                }
                i += 1;
            }
        }
    }
    if !st.is_empty() {
        return Err(err("missing {endif}"));
    }
    locals.retain(|k, _| globals.contains(k));
    Ok((String::from_utf8_lossy(&out).into_owned(), locals))
}
/// Offset of the last bracket if `s` starts with `[name[...]]`.
fn nested(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let k = 1 + b[1..].iter().take_while(|c| c.is_ascii_alphanumeric() || **c == b'_').count();
    if k == 1 || b[1].is_ascii_digit() || b.get(k) != Some(&b'[') {
        return None;
    }
    let mut depth = 0;
    for (i, c) in b.iter().enumerate() {
        match c {
            b'[' => depth += 1,
            b']' => depth -= 1,
            b'\n' => return None,
            _ => {}
        }
        if depth == 0 {
            return (b[i - 1] == b']').then_some(i);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    fn v() -> Vars {
        let mut m = Vars::new();
        m.insert("t".into(), vec![Val::Int(220), Val::Int(250)].into());
        m.insert("h".into(), 0.2.into());
        m.insert("n".into(), "Bambu Lab P1S".into());
        m.insert("k".into(), 1i64.into());
        m
    }
    #[test]
    fn expressions_and_conditionals() {
        let r = |s: &str| render(s, &v()).unwrap();
        assert_eq!(r("M104 S[t_1] S{t[k]} S{t[0]+5}"), "M104 S250 S250 S225");
        assert_eq!(r("{if h > 0.3}A{elsif k==1 && t[0]==220}B{else}C{endif}"), "B");
        assert_eq!(r("{if n=~/.*P1S.*/}yes{endif}"), "yes");
        assert_eq!(r("{local a = 3; a*2}{7/2}{7/2.0}{h*3}"), "633.50.6");
        assert_eq!(r("{if false}{undefined_thing}{endif}ok"), "ok");
        assert_eq!(r("{k > 0 ? \"x\" : nope}"), "x");
        assert_eq!(r("{interpolate_table(5, (0, 0), (10, 100))}"), "50");
        assert_eq!(r("{if k==1}{if k==2}a{else}b{endif}c{endif}"), "bc");
    }
    #[test]
    fn lists_and_assignment() {
        let r = |s: &str| render(s, &v()).unwrap();
        assert_eq!(r("M104 S[t[k]] ;[t[0]]"), "M104 S250 ;220");
        assert_eq!(r("{local a = (1, 20, 300)}{a[k]}{a[1] = 5}{a[1]}"), "205");
        assert_eq!(r("{t[0] = 1.5 * 2}{t[0]}"), "3");
        assert_eq!(r("{max((k == 1 ? 4 : 2) + 1, 3)}"), "5");
        assert_eq!(r("{if (0 <= k && k < 3) then local q=k else local q=3 endif}{q}"), "1");
        assert!(render("{t[9] = 1}", &v()).is_err());
        assert!(render("S[nope[0]]", &v()).is_err());
    }
    #[test]
    fn globals_outlive_a_template() {
        let mut m = v();
        render_keep("{global soft = \"PLA|TPU\"; local x = 1}", &mut m).unwrap();
        assert!(!m.contains_key("x"));
        assert_eq!(render_keep("{if one_of(\"TPU\", ~soft)}y{endif}{soft = 2}", &mut m).unwrap(), "y");
        assert_eq!(render("[soft]", &m).unwrap(), "2");
    }
    #[test]
    fn errors_are_reported() {
        assert!(render("G1 X[nope]", &v()).unwrap_err().to_string().contains("nope"));
        assert!(render("{if 1}x", &v()).is_err());
        assert!(render("{1/0}", &v()).is_err());
    }
}
