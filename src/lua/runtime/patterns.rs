//! Lua 5.3 string patterns that honour the watchdog.
//!
//! The stock matcher backtracks inside one C call, where Lua hooks never run:
//! a pattern such as `a-a-a-b` could outlive every timeout. This port follows
//! `lstrlib.c` and checks the deadline as it goes.
use mlua::{Lua, MultiValue, Value};

const MAX_CAPTURES: usize = 32;
const MAX_DEPTH: usize = 200;
const STEPS_PER_CHECK: u32 = 4096;
const SPECIALS: &[u8] = b"^$*+?.([%-";

pub(super) enum Fault {
    /// A script error, reported by the Lua wrapper with the caller's position.
    Script(String),
    /// The watchdog stopped the command.
    Stopped(mlua::Error),
}

type Outcome<T> = Result<T, Fault>;

fn script<T>(message: impl Into<String>) -> Outcome<T> {
    Err(Fault::Script(message.into()))
}

#[derive(Clone, Copy)]
enum Capture {
    Open(usize),
    Position(usize),
    Closed(usize, usize),
}

struct Matcher<'a> {
    src: &'a [u8],
    pat: &'a [u8],
    captures: Vec<Capture>,
    depth: usize,
    steps: u32,
    check: &'a dyn Fn() -> mlua::Result<()>,
}

fn class(c: u8, class: u8) -> bool {
    let hit = match class.to_ascii_lowercase() {
        b'a' => c.is_ascii_alphabetic(),
        b'c' => c.is_ascii_control(),
        b'd' => c.is_ascii_digit(),
        b'g' => c.is_ascii_graphic(),
        b'l' => c.is_ascii_lowercase(),
        b'p' => c.is_ascii_punctuation(),
        b's' => matches!(c, b' ' | b'\t'..=b'\r'),
        b'u' => c.is_ascii_uppercase(),
        b'w' => c.is_ascii_alphanumeric(),
        b'x' => c.is_ascii_hexdigit(),
        // Deprecated in 5.2 but still accepted.
        b'z' => c == 0,
        _ => return class == c,
    };
    hit != class.is_ascii_uppercase()
}

impl Matcher<'_> {
    fn step(&mut self) -> Outcome<()> {
        self.steps += 1;
        if self.steps >= STEPS_PER_CHECK {
            self.steps = 0;
            (self.check)().map_err(Fault::Stopped)?;
        }
        Ok(())
    }

    fn at(&self, p: usize) -> Option<u8> {
        self.pat.get(p).copied()
    }

    /// End of the single-character item starting at `p`.
    fn class_end(&self, p: usize) -> Outcome<usize> {
        let mut next = p + 1;
        match self.pat[p] {
            b'%' => {
                if next >= self.pat.len() {
                    return script("malformed pattern (ends with '%')");
                }
                Ok(next + 1)
            }
            b'[' => {
                if self.at(next) == Some(b'^') {
                    next += 1;
                }
                loop {
                    let Some(c) = self.at(next) else {
                        return script("malformed pattern (missing ']')");
                    };
                    next += 1;
                    if c == b'%' && next < self.pat.len() {
                        next += 1;
                    }
                    if self.at(next) == Some(b']') {
                        return Ok(next + 1);
                    }
                }
            }
            _ => Ok(next),
        }
    }

    /// `p` is at `[` and `last` at the closing `]`.
    fn set(&self, c: u8, mut p: usize, last: usize) -> bool {
        let mut wanted = true;
        if self.pat[p + 1] == b'^' {
            wanted = false;
            p += 1;
        }
        p += 1;
        while p < last {
            if self.pat[p] == b'%' {
                p += 1;
                if class(c, self.pat[p]) {
                    return wanted;
                }
            } else if self.pat[p + 1] == b'-' && p + 2 < last {
                if (self.pat[p]..=self.pat[p + 2]).contains(&c) {
                    return wanted;
                }
                p += 2;
            } else if self.pat[p] == c {
                return wanted;
            }
            p += 1;
        }
        !wanted
    }

    fn single(&self, s: usize, p: usize, end: usize) -> bool {
        let Some(&c) = self.src.get(s) else {
            return false;
        };
        match self.pat[p] {
            b'.' => true,
            b'%' => class(c, self.pat[p + 1]),
            b'[' => self.set(c, p, end - 1),
            literal => literal == c,
        }
    }

    fn balance(&mut self, s: usize, p: usize) -> Outcome<Option<usize>> {
        if p + 1 >= self.pat.len() {
            return script("malformed pattern (missing arguments to '%b')");
        }
        let (open, close) = (self.pat[p], self.pat[p + 1]);
        if self.src.get(s) != Some(&open) {
            return Ok(None);
        }
        let mut level = 1;
        for i in s + 1..self.src.len() {
            self.step()?;
            let c = self.src[i];
            if c == close {
                level -= 1;
                if level == 0 {
                    return Ok(Some(i + 1));
                }
            } else if c == open {
                level += 1;
            }
        }
        Ok(None)
    }

    fn matches(&mut self, s: usize, p: usize) -> Outcome<Option<usize>> {
        if self.depth == MAX_DEPTH {
            return script("pattern too complex");
        }
        self.depth += 1;
        let found = self.run(s, p);
        self.depth -= 1;
        found
    }

    fn run(&mut self, mut s: usize, mut p: usize) -> Outcome<Option<usize>> {
        loop {
            self.step()?;
            let Some(c) = self.at(p) else {
                return Ok(Some(s));
            };
            match (c, self.at(p + 1)) {
                (b'(', Some(b')')) => return self.capture(Capture::Position(s), s, p + 2),
                (b'(', _) => return self.capture(Capture::Open(s), s, p + 1),
                (b')', _) => return self.close(s, p + 1),
                (b'$', None) => return Ok((s == self.src.len()).then_some(s)),
                (b'%', Some(b'b')) => match self.balance(s, p + 2)? {
                    Some(next) => {
                        s = next;
                        p += 4;
                        continue;
                    }
                    None => return Ok(None),
                },
                (b'%', Some(b'f')) => {
                    p += 2;
                    if self.at(p) != Some(b'[') {
                        return script("missing '[' after '%f' in pattern");
                    }
                    let end = self.class_end(p)?;
                    let previous = if s == 0 { 0 } else { self.src[s - 1] };
                    let current = self.src.get(s).copied().unwrap_or(0);
                    if self.set(previous, p, end - 1) || !self.set(current, p, end - 1) {
                        return Ok(None);
                    }
                    p = end;
                    continue;
                }
                (b'%', Some(digit)) if digit.is_ascii_digit() => {
                    let index = usize::from(digit).wrapping_sub(usize::from(b'1'));
                    let Some(&Capture::Closed(from, to)) = self.captures.get(index) else {
                        // C stores positions as negative lengths, which never fit.
                        if matches!(self.captures.get(index), Some(Capture::Position(_))) {
                            return Ok(None);
                        }
                        return script(format!("invalid capture index %{}", index.wrapping_add(1)));
                    };
                    if !self.src[s..].starts_with(&self.src[from..to]) {
                        return Ok(None);
                    }
                    s += to - from;
                    p += 2;
                    continue;
                }
                _ => {}
            }
            let end = self.class_end(p)?;
            match self.at(end) {
                Some(b'?') => {
                    if self.single(s, p, end)
                        && let Some(found) = self.matches(s + 1, end + 1)?
                    {
                        return Ok(Some(found));
                    }
                    p = end + 1;
                }
                Some(b'+') if !self.single(s, p, end) => return Ok(None),
                Some(b'+') => return self.longest(s + 1, p, end),
                Some(b'*') => return self.longest(s, p, end),
                Some(b'-') => return self.shortest(s, p, end),
                _ if !self.single(s, p, end) => return Ok(None),
                _ => {
                    s += 1;
                    p = end;
                }
            }
        }
    }

    fn longest(&mut self, s: usize, p: usize, end: usize) -> Outcome<Option<usize>> {
        let mut count = 0;
        while self.single(s + count, p, end) {
            self.step()?;
            count += 1;
        }
        loop {
            if let Some(found) = self.matches(s + count, end + 1)? {
                return Ok(Some(found));
            }
            if count == 0 {
                return Ok(None);
            }
            count -= 1;
        }
    }

    fn shortest(&mut self, mut s: usize, p: usize, end: usize) -> Outcome<Option<usize>> {
        loop {
            if let Some(found) = self.matches(s, end + 1)? {
                return Ok(Some(found));
            }
            if !self.single(s, p, end) {
                return Ok(None);
            }
            s += 1;
        }
    }

    fn capture(&mut self, capture: Capture, s: usize, p: usize) -> Outcome<Option<usize>> {
        if self.captures.len() >= MAX_CAPTURES {
            return script("too many captures");
        }
        let level = self.captures.len();
        self.captures.push(capture);
        let found = self.matches(s, p)?;
        if found.is_none() {
            self.captures.truncate(level);
        }
        Ok(found)
    }

    fn close(&mut self, s: usize, p: usize) -> Outcome<Option<usize>> {
        let open = self
            .captures
            .iter()
            .rposition(|c| matches!(c, Capture::Open(_)));
        let Some(index) = open else {
            return script("invalid pattern capture");
        };
        let Capture::Open(from) = self.captures[index] else {
            unreachable!()
        };
        self.captures[index] = Capture::Closed(from, s);
        let found = self.matches(s, p)?;
        if found.is_none() {
            self.captures[index] = Capture::Open(from);
        }
        Ok(found)
    }
}

pub(super) struct Match {
    pub(super) start: usize,
    pub(super) end: usize,
    captures: Vec<Capture>,
}

impl Match {
    fn value(&self, lua: &Lua, src: &[u8], capture: Capture) -> Outcome<Value> {
        match capture {
            Capture::Open(_) => script("unfinished capture"),
            Capture::Position(at) => Ok(Value::Integer(at as i64 + 1)),
            Capture::Closed(from, to) => lua
                .create_string(&src[from..to])
                .map(Value::String)
                .map_err(Fault::Stopped),
        }
    }

    /// Append the captures to `out`.
    pub(super) fn push(&self, lua: &Lua, src: &[u8], out: &mut MultiValue) -> Outcome<()> {
        for &capture in &self.captures {
            out.push_back(self.value(lua, src, capture)?);
        }
        Ok(())
    }

    /// Append the captures, or the whole match when there are none.
    pub(super) fn push_or_whole(&self, lua: &Lua, src: &[u8], out: &mut MultiValue) -> Outcome<()> {
        if self.captures.is_empty() {
            out.push_back(self.value(lua, src, Capture::Closed(self.start, self.end))?);
            return Ok(());
        }
        self.push(lua, src, out)
    }

    /// Append `%0`..`%9` expansions of `template` to `out`.
    fn expand(&self, src: &[u8], template: &[u8], out: &mut Vec<u8>) -> Outcome<()> {
        let mut bytes = template.iter();
        while let Some(&b) = bytes.next() {
            if b != b'%' {
                out.push(b);
                continue;
            }
            match bytes.next() {
                Some(b'%') => out.push(b'%'),
                Some(b'0') => out.extend_from_slice(&src[self.start..self.end]),
                Some(&digit @ b'1'..=b'9') => {
                    let index = usize::from(digit - b'1');
                    match self.captures.get(index) {
                        Some(&Capture::Closed(from, to)) => out.extend_from_slice(&src[from..to]),
                        Some(Capture::Position(at)) => {
                            out.extend_from_slice((at + 1).to_string().as_bytes());
                        }
                        Some(Capture::Open(_)) => return script("unfinished capture"),
                        None if index == 0 => out.extend_from_slice(&src[self.start..self.end]),
                        None => {
                            return script(format!(
                                "invalid capture index %{} in replacement string",
                                index + 1
                            ));
                        }
                    }
                }
                _ => return script("invalid use of '%' in replacement string"),
            }
        }
        Ok(())
    }
}

fn bad_argument<T>(value: &Value, expected: &str, position: usize, name: &str) -> Outcome<T> {
    let kind = match value {
        Value::Nil => "no value",
        other => other.type_name(),
    };
    script(format!(
        "bad argument #{position} to '{name}' ({expected} expected, got {kind})"
    ))
}

/// A string argument. Numbers convert, as in the C library.
pub(super) fn text(lua: &Lua, value: Value, position: usize, name: &str) -> Outcome<mlua::String> {
    match lua.coerce_string(value.clone()).map_err(Fault::Stopped)? {
        Some(text) => Ok(text),
        None => bad_argument(&value, "string", position, name),
    }
}

/// Zero-based form of an optional `init`, or `None` past the end.
pub(super) fn start(lua: &Lua, init: Value, length: usize, name: &str) -> Outcome<Option<usize>> {
    if init.is_nil() {
        return Ok(Some(0));
    }
    let Some(init) = lua.coerce_integer(init.clone()).map_err(Fault::Stopped)? else {
        return bad_argument(&init, "number", 3, name);
    };
    let from = if init < 0 {
        (length as i64).saturating_add(init)
    } else {
        init - 1
    };
    let from = from.max(0) as u64;
    Ok((from <= length as u64).then_some(from as usize))
}

/// First match at or after `from`. `last` is the end of the previous match,
/// where another empty match is not allowed.
pub(super) fn search(
    src: &[u8],
    pattern: &[u8],
    from: usize,
    anchored: bool,
    last: Option<usize>,
    check: &dyn Fn() -> mlua::Result<()>,
) -> Outcome<Option<Match>> {
    let mut matcher = Matcher {
        src,
        pat: pattern,
        captures: Vec::new(),
        depth: 0,
        steps: 0,
        check,
    };
    for start in from..=src.len() {
        matcher.captures.clear();
        if let Some(end) = matcher.matches(start, 0)?
            && last != Some(end)
        {
            return Ok(Some(Match {
                start,
                end,
                captures: matcher.captures,
            }));
        }
        if anchored {
            break;
        }
    }
    Ok(None)
}

pub(super) fn find_plain(src: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    memchr::memmem::find(&src[from..], needle).map(|at| from + at)
}

pub(super) fn is_plain(pattern: &[u8]) -> bool {
    !pattern.iter().any(|b| SPECIALS.contains(b))
}

/// `string.gsub` with a string replacement.
pub(super) fn replace(
    src: &[u8],
    pattern: &[u8],
    template: &[u8],
    limit: usize,
    max_bytes: usize,
    check: &dyn Fn() -> mlua::Result<()>,
) -> Outcome<(Vec<u8>, usize)> {
    let (anchored, pattern) = match pattern.strip_prefix(b"^") {
        Some(rest) => (true, rest),
        None => (false, pattern),
    };
    let (mut out, mut at, mut last, mut count) = (Vec::new(), 0, None, 0);
    while count < limit {
        let Some(found) = search(src, pattern, at, anchored, last, check)? else {
            break;
        };
        out.extend_from_slice(&src[at..found.start]);
        found.expand(src, template, &mut out)?;
        if out.len() > max_bytes {
            return script("resulting string too large");
        }
        check().map_err(Fault::Stopped)?;
        count += 1;
        at = found.end;
        last = Some(at);
        if anchored {
            break;
        }
    }
    out.extend_from_slice(&src[at..]);
    Ok((out, count))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// Same verdict as the C library on every pattern and subject pair.
    #[test]
    fn agrees_with_the_stock_library() {
        let lua = Lua::new();
        let stock: mlua::Function = lua
            .load(
                "return function(s, p) \
                 local t = table.pack(pcall(string.find, s, p)) \
                 local ok, text, count = pcall(string.gsub, s, p, '<%0>') \
                 if not ok then text, count = '', -1 end \
                 if not t[1] then return 'error', text, count end \
                 local parts = {} \
                 for i = 2, t.n do parts[#parts+1] = tostring(t[i]) end \
                 return table.concat(parts, '|'), text, count end",
            )
            .eval()
            .unwrap();
        let subjects = [
            "",
            "a",
            "aaa",
            "hello world",
            "key = value",
            "f(a(b)c)d",
            "THE (quick) fox",
            "x=1, y=22,z=333",
            "  trim  ",
            "a.b-c%d",
            "\0nul\0",
            "[tag]",
            "abab",
            "12:34",
        ];
        let patterns = [
            "",
            "a",
            "a*",
            "a-",
            "a+",
            "a?",
            ".-",
            ".*",
            "^a",
            "a$",
            "^$",
            "%a+",
            "%A+",
            "(%w+)",
            "(%w+)%s*=%s*(%w+)",
            "%b()",
            "%f[%w]%w+",
            "()a()",
            "[^%s]+",
            "[a-c]",
            "[%a_][%w_]*",
            "[]]",
            "[^]]",
            "[a-]",
            "(a)(b)%1%2",
            "(a*(.)%w(%s*))",
            "%d+:%d+",
            "^%s*(.-)%s*$",
            "%",
            "[a",
            "(a",
            "a)",
            "%f",
            "%b",
            "%1",
            "%z",
            "%.",
            "a.-b",
            "((a)(b))",
            "$",
            "a$b",
            "^^a",
            "[%]",
            "%bxy",
            "%g+",
            "(.)%1",
            "[%d-z]",
            "()%1",
        ];
        for s in subjects {
            for p in patterns {
                let expected: (String, mlua::String, i64) = stock.call((s, p)).unwrap();
                let check = || Ok(());
                let (anchored, body) = match p.strip_prefix('^') {
                    Some(rest) => (true, rest),
                    None => (false, p),
                };
                // `find` takes the literal path without special characters.
                let text = if is_plain(p.as_bytes()) {
                    Ok(find_plain(s.as_bytes(), p.as_bytes(), 0)
                        .map_or("nil".into(), |at| format!("{}|{}", at + 1, at + p.len())))
                } else {
                    search(s.as_bytes(), body.as_bytes(), 0, anchored, None, &check).and_then(
                        |found| {
                            let Some(found) = found else {
                                return Ok("nil".into());
                            };
                            let mut values = MultiValue::new();
                            found.push(&lua, s.as_bytes(), &mut values)?;
                            let mut parts =
                                vec![(found.start + 1).to_string(), found.end.to_string()];
                            parts.extend(values.iter().map(|v| v.to_string().unwrap()));
                            Ok(parts.join("|"))
                        },
                    )
                };
                let text = text.unwrap_or_else(|_| "error".into());
                assert_eq!(text, expected.0, "{s:?} {p:?}");
                let limit = s.len() + 1;
                match replace(s.as_bytes(), p.as_bytes(), b"<%0>", limit, 4096, &check) {
                    Ok((bytes, count)) => {
                        assert_eq!(bytes, &*expected.1.as_bytes(), "{s:?} {p:?}");
                        assert_eq!(count as i64, expected.2, "{s:?} {p:?}");
                    }
                    Err(_) => assert_eq!(expected.2, -1, "{s:?} {p:?}"),
                }
            }
        }
    }

    #[test]
    fn backtracking_stops_when_the_check_fails() {
        let checks = Cell::new(0);
        let check = || {
            checks.set(checks.get() + 1);
            if checks.get() > 3 {
                return Err(mlua::Error::runtime("stopped"));
            }
            Ok(())
        };
        let pattern = format!("{}b", "a-".repeat(12));
        let found = search(&[b'a'; 3000], pattern.as_bytes(), 0, false, None, &check);
        assert!(matches!(found, Err(Fault::Stopped(_))));
        assert_eq!(checks.get(), 4);
    }
}
