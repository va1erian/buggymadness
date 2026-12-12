//! The model language's lexical layer: statements, their arguments, and the
//! numbers, points and colours written in them.

use std::collections::HashMap;

use macroquad::math::{Vec2, Vec3};

/// One statement: its first line's number and its words, continuation lines
/// included.
#[derive(Clone, Debug)]
pub(super) struct Statement {
    pub line: usize,
    pub words: Vec<String>,
}

/// Every word that starts a statement. None of them can be a name.
pub(super) const KEYWORDS: [&str; 29] = [
    "title",
    "palette",
    "let",
    "point",
    "anchor",
    "suspension",
    "part",
    "colour",
    "gloss",
    "light",
    "group",
    "end",
    "define",
    "use",
    "tube",
    "rod",
    "sweep",
    "hoop",
    "lathe",
    "box",
    "bar",
    "poly",
    "loft",
    "pane",
    "material",
    "row",
    "stack",
    "if",
    "else",
];

/// Splits a model into statements. A `#` starts a comment; an indented line
/// that does not start with a keyword continues the statement above it, so
/// long point lists can be wrapped, and the insides of a `group` or a
/// `define` can still be indented.
pub(super) fn statements(text: &str) -> Result<Vec<Statement>, String> {
    let mut out: Vec<Statement> = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("");
        let words: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
        if words.is_empty() {
            continue;
        }
        if line.starts_with([' ', '\t']) && !KEYWORDS.contains(&words[0].as_str()) {
            match out.last_mut() {
                Some(statement) => statement.words.extend(words),
                None => return Err(format!("line {}: nothing to continue", i + 1)),
            }
        } else {
            out.push(Statement { line: i + 1, words });
        }
    }
    Ok(out)
}

/// A statement's arguments after its keyword: `key=value` pairs, and bare
/// words - flags, which each statement names, and positional values, which
/// are whatever bare words are left, in order. Taken one by one so anything
/// left over - a misspelt key - can be reported.
pub(super) struct Args<'a> {
    keys: HashMap<&'a str, &'a str>,
    bare: Vec<&'a str>,
}

impl<'a> Args<'a> {
    pub fn parse(words: &'a [String]) -> Result<Self, String> {
        let mut keys = HashMap::new();
        let mut bare = Vec::new();
        for word in words {
            match word.split_once('=') {
                Some((key, value)) => {
                    if keys.insert(key, value).is_some() {
                        return Err(format!("`{key}` given twice"));
                    }
                }
                None => bare.push(word.as_str()),
            }
        }
        Ok(Self { keys, bare })
    }

    /// Takes the value of `key`, if given.
    pub fn take(&mut self, key: &str) -> Option<&'a str> {
        self.keys.remove(key)
    }

    /// Takes the value of `key`, which must be given.
    pub fn need(&mut self, key: &str) -> Result<&'a str, String> {
        self.take(key).ok_or_else(|| format!("`{key}` is required"))
    }

    /// Whether the bare word `name` was given, taking it.
    pub fn flag(&mut self, name: &str) -> bool {
        let before = self.bare.len();
        self.bare.retain(|&w| w != name);
        self.bare.len() != before
    }

    /// The bare words left once the flags are taken: positional values.
    pub fn positional(&mut self) -> Vec<&'a str> {
        std::mem::take(&mut self.bare)
    }

    /// Fails on anything not taken.
    pub fn finish(self) -> Result<(), String> {
        if let Some(key) = self.keys.keys().next() {
            return Err(format!("unknown argument `{key}`"));
        }
        if let Some(word) = self.bare.first() {
            return Err(format!("unexpected `{word}`"));
        }
        Ok(())
    }
}

/// Names a model has given to numbers, points and colours.
#[derive(Default)]
pub(super) struct Env {
    pub scalars: HashMap<String, f32>,
    pub points: HashMap<String, Vec3>,
    pub colours: HashMap<String, Vec3>,
    /// Surface materials by name, as the vertex alpha the town shader reads.
    pub materials: HashMap<String, f32>,
}

/// Whether `name` is usable as a name: a letter or `_`, then letters,
/// digits and `_`, and not a keyword.
pub(super) fn is_name(name: &str) -> bool {
    if KEYWORDS.contains(&name) {
        return false;
    }
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

impl Env {
    /// A number: terms joined by `+` and `-`, each factors joined by `*`,
    /// `/` and `%` (remainder), each factor a literal or a `let` name,
    /// optionally negated - `0.4`, `-hoop_z`, `brace*1.2`, `hx+0.45`,
    /// `eaves-overhang*rise/hz`, `index%3`. No brackets: products bind
    /// tighter than sums, and each runs left to right.
    pub fn number(&self, text: &str) -> Result<f32, String> {
        let mut total = 0.0;
        for (sign, term) in terms(text) {
            total += sign * self.term(term, text)?;
        }
        if !total.is_finite() {
            return Err(format!("`{text}` is too large"));
        }
        Ok(total)
    }

    /// One term of [`Self::number`]: factors joined by `*`, `/` and `%`.
    fn term(&self, term: &str, text: &str) -> Result<f32, String> {
        let mut value = 1.0;
        let mut op = '*';
        let mut rest = term;
        loop {
            let cut = rest.find(['*', '/', '%']).unwrap_or(rest.len());
            let factor = self.factor(&rest[..cut], text)?;
            value = match op {
                '*' => value * factor,
                '/' if factor == 0.0 => return Err(format!("`{text}` divides by zero")),
                '/' => value / factor,
                _ if factor == 0.0 => return Err(format!("`{text}` divides by zero")),
                _ => value.rem_euclid(factor),
            };
            if cut == rest.len() {
                return Ok(value);
            }
            op = rest[cut..].chars().next().unwrap_or('*');
            rest = &rest[cut + 1..];
        }
    }

    /// A literal or a `let` name, optionally negated.
    fn factor(&self, factor: &str, text: &str) -> Result<f32, String> {
        let (sign, body) = match factor.strip_prefix('-') {
            Some(rest) => (-1.0, rest),
            None => (1.0, factor),
        };
        let value = if is_name(body) {
            *self
                .scalars
                .get(body)
                .ok_or_else(|| format!("no number called `{body}`"))?
        } else {
            body.parse::<f32>()
                .ok()
                .filter(|v| v.is_finite())
                .ok_or_else(|| format!("`{text}` is not a number"))?
        };
        Ok(sign * value)
    }

    fn components<const N: usize>(&self, text: &str) -> Result<[f32; N], String> {
        let parts: Vec<&str> = text.split(',').collect();
        if parts.len() != N {
            return Err(format!("`{text}` should have {N} comma-separated numbers"));
        }
        let mut out = [0.0; N];
        for (slot, part) in out.iter_mut().zip(parts) {
            *slot = self.number(part)?;
        }
        Ok(out)
    }

    /// A point or vector: `x,y,z`, a `point` name, or a name plus an offset
    /// (`roof+0,0.02,0`). A leading `~` mirrors it across the centreline.
    pub fn vec3(&self, text: &str) -> Result<Vec3, String> {
        let (mirror, body) = match text.strip_prefix('~') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        // `name+offset` only for a point's name: `hx+0.45,...` is a sum.
        let (head, offset) = match body.split_once('+') {
            Some((head, offset)) if self.points.contains_key(head) => (head, Some(offset)),
            _ => (body, None),
        };
        let mut p = if is_name(head) {
            *self
                .points
                .get(head)
                .ok_or_else(|| format!("no point called `{head}`"))?
        } else {
            Vec3::from(self.components::<3>(head)?)
        };
        if let Some(offset) = offset {
            p += Vec3::from(self.components::<3>(offset)?);
        }
        if mirror {
            p.x = -p.x;
        }
        Ok(p)
    }

    /// A pair, `a,b`: a lathe profile point or a loft section point.
    pub fn vec2(&self, text: &str) -> Result<Vec2, String> {
        Ok(Vec2::from(self.components::<2>(text)?))
    }

    /// A colour: `r,g,b`, a `palette` name, or a name scaled (`alloy*0.75`).
    pub fn colour(&self, text: &str) -> Result<Vec3, String> {
        if text.contains(',') {
            return Ok(Vec3::from(self.components::<3>(text)?));
        }
        let (name, scale) = match text.split_once('*') {
            Some((name, scale)) => (name, self.number(scale)?),
            None => (text, 1.0),
        };
        let colour = self
            .colours
            .get(name)
            .ok_or_else(|| format!("no colour called `{name}`"))?;
        Ok(*colour * scale)
    }
}

/// Splits a number into its signed terms at each `+` or `-` that is not a
/// sign: not at the start, nor straight after `*`, `/`, `%` or an exponent's
/// `e`.
fn terms(text: &str) -> Vec<(f32, &str)> {
    let mut out = Vec::new();
    let mut sign = 1.0;
    let mut start = 0;
    let bytes = text.as_bytes();
    for (i, &c) in bytes.iter().enumerate() {
        if (c == b'+' || c == b'-') && i > start {
            let before = bytes[i - 1];
            // An exponent's sign: `e` straight after a literal's digits -
            // the factor since the last operator is all digits and dots.
            let factor = text[start..i - 1]
                .rsplit(['*', '/', '%'])
                .next()
                .unwrap_or("");
            let exponent = matches!(before, b'e' | b'E')
                && !factor.is_empty()
                && factor
                    .trim_start_matches('-')
                    .bytes()
                    .all(|c| c.is_ascii_digit() || c == b'.');
            if !matches!(before, b'*' | b'/' | b'%') && !exponent {
                out.push((sign, &text[start..i]));
                sign = if c == b'-' { -1.0 } else { 1.0 };
                start = i + 1;
            }
        }
    }
    out.push((sign, &text[start..]));
    out
}
