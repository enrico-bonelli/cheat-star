//! Static references only. No interpreter, file loading or expression evaluation.
use super::assembler::identifier;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LuaAction {
    Register,
    Unregister,
    Address,
    AddressSafe,
    Record,
}

impl LuaAction {
    pub fn name(self) -> &'static str {
        match self {
            Self::Register => "registerSymbol",
            Self::Unregister => "unregisterSymbol",
            Self::Address => "getAddress",
            Self::AddressSafe => "getAddressSafe",
            Self::Record => "getMemoryRecordByID",
        }
    }

    fn from_word(word: &str) -> Option<Self> {
        [
            Self::Register,
            Self::Unregister,
            Self::Address,
            Self::AddressSafe,
            Self::Record,
        ]
        .into_iter()
        .find(|action| word.eq_ignore_ascii_case(action.name()))
    }

    fn target(self, token: Token<'_>) -> Option<Target> {
        match (self, token) {
            (Self::Record, Token::Word(n)) if n.bytes().all(|b| b.is_ascii_digit()) => {
                Some(Target::Record(n.parse().ok()?))
            }
            (Self::Register | Self::Unregister, Token::String(s)) if identifier(s) => {
                Some(Target::Symbol(s.to_ascii_lowercase()))
            }
            (Self::Address | Self::AddressSafe, Token::String(s)) => address(s),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Target {
    Symbol(String),
    Module(String),
    Record(u32),
}

impl Target {
    pub fn label(&self) -> String {
        match self {
            Self::Symbol(s) => s.clone(),
            Self::Module(s) => format!("\"{s}\""),
            Self::Record(id) => format!("#{id}"),
        }
    }
}

// Recognize only a literal base, optionally in brackets, and a hex offset.
// Quoted module names never collide with bare names.
fn address(s: &str) -> Option<Target> {
    let s = s.trim();
    let (base, tail) = if let Some(inner) = s.strip_prefix('[') {
        inner.split_once(']')?
    } else if let Some(inner) = s.strip_prefix('"') {
        s.split_at(inner.find('"')? + 2)
    } else {
        s.split_at(s.find(['+', '-']).unwrap_or(s.len()))
    };
    let tail = tail.trim();
    if !tail.is_empty() {
        let offset = tail.strip_prefix(['+', '-'])?.trim();
        if offset.is_empty() || !offset.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
    }
    let base = base.trim();
    if let Some(name) = base.strip_prefix('"').and_then(|b| b.strip_suffix('"')) {
        return (!name.is_empty() && !name.contains(['"', '/']))
            .then(|| Target::Module(name.to_ascii_lowercase()));
    }
    (identifier(base) && !base.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| Target::Symbol(base.to_ascii_lowercase()))
}

#[derive(Debug, PartialEq, Eq)]
pub struct LuaCall {
    /// None denotes the table-level LuaScript.
    pub entry: Option<usize>,
    pub line: usize,
    pub action: LuaAction,
    pub target: Target,
    pub disabling: bool,
}

#[derive(Default, Debug, PartialEq, Eq)]
pub struct LuaIndex {
    pub calls: Vec<LuaCall>,
    pub skipped: usize,
    pub partial: bool,
}

impl LuaIndex {
    /// Append one compiled chunk without letting an unfinished expression
    /// in one section borrow tokens from another.
    pub(crate) fn chunk(&mut self, entry: Option<usize>, block: super::Block<'_>) -> &[LuaCall] {
        let start = self.calls.len();
        let mut reader = Reader {
            entry,
            disabling: block.phase == super::Phase::Disable,
            ..Reader::default()
        };
        for (i, line) in block.source.lines().enumerate() {
            reader.line(line, block.first_line + i, self);
        }
        reader.finish(self);
        &self.calls[start..]
    }

    #[cfg(test)]
    pub(super) fn table(source: &str) -> Self {
        let mut result = Self::default();
        let mut reader = Reader::default();
        for (i, line) in source.lines().enumerate() {
            reader.line(line, i + 1, &mut result);
        }
        reader.finish(&mut result);
        result
    }
}

#[derive(Clone, Copy)]
enum Token<'a> {
    Word(&'a str),
    String(&'a str),
    Punct(u8),
    Opaque,
}

#[derive(Default)]
enum Pending {
    #[default]
    None,
    Open(LuaAction, usize),
    Argument(LuaAction, usize),
    End(LuaAction, usize, Target),
}

#[derive(Default)]
pub(super) struct Reader {
    pub entry: Option<usize>,
    pub disabling: bool,
    long_end: Option<String>,
    continued: Option<u8>,
    pending: Pending,
    member: bool,
    definition: bool,
}

impl Reader {
    pub fn embedded(entry: usize, disabling: bool) -> Self {
        Self {
            entry: Some(entry),
            disabling,
            ..Default::default()
        }
    }

    pub fn outside_string(&self) -> bool {
        self.long_end.is_none() && self.continued.is_none()
    }

    pub fn finish(&mut self, index: &mut LuaIndex) {
        if matches!(self.pending, Pending::Argument(..) | Pending::End(..))
            || !self.outside_string()
        {
            index.partial = true;
        }
        self.pending = Pending::None;
        self.member = false;
        self.definition = false;
    }

    fn token(&mut self, token: Token<'_>, line: usize, index: &mut LuaIndex) {
        use Pending::*;
        let member = self.member;
        self.member = matches!(token, Token::Punct(b'.' | b':'));
        let definition = self.definition;
        self.definition = matches!(token, Token::Word("function"));
        match std::mem::take(&mut self.pending) {
            Open(action, n) if matches!(token, Token::Punct(b'(')) => {
                self.pending = Argument(action, n);
                return;
            }
            Argument(action, n) => {
                if let Some(target) = action.target(token) {
                    self.pending = End(action, n, target);
                    return;
                }
                index.skipped += 1;
            }
            End(action, n, target) => {
                if matches!(token, Token::Punct(b','))
                    || (action != LuaAction::Register && matches!(token, Token::Punct(b')')))
                {
                    if index.calls.len() < super::assembler::MAX_NAMES {
                        index.calls.push(LuaCall {
                            entry: self.entry,
                            line: n,
                            action,
                            target,
                            disabling: self.disabling,
                        });
                    } else {
                        index.partial = true;
                    }
                } else {
                    index.skipped += 1;
                }
            }
            _ => {}
        }
        if let Token::Word(word) = token
            && !definition
            && let Some(action) = LuaAction::from_word(word)
            && (!member || action == LuaAction::Record)
        {
            self.pending = Open(action, line);
        }
    }

    pub fn line(&mut self, text: &str, line: usize, index: &mut LuaIndex) {
        let bytes = text.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if let Some(end) = &self.long_end {
                let Some(pos) = text[i..].find(end) else {
                    return;
                };
                i += pos + end.len();
                self.long_end = None;
                continue;
            }
            if self.continued.is_some() || matches!(bytes[i], b'\'' | b'"') {
                let continuing = self.continued.take();
                let quote = continuing.unwrap_or(bytes[i]);
                i += usize::from(continuing.is_none());
                let start = i;
                let mut escaped = continuing.is_some();
                while i < bytes.len() && bytes[i] != quote {
                    if bytes[i] == b'\\' {
                        escaped = true;
                        i += 1;
                    }
                    i += 1;
                }
                let token = if escaped || i == bytes.len() || i - start > 256 {
                    Token::Opaque
                } else {
                    Token::String(&text[start..i])
                };
                if continuing.is_none() {
                    self.token(token, line, index);
                }
                if i > bytes.len() {
                    self.continued = Some(quote);
                }
                if i == bytes.len() {
                    index.partial = true;
                }
                i += 1;
                continue;
            }
            if bytes[i].is_ascii_whitespace() {
                i += 1;
                continue;
            }
            let comment = bytes[i..].starts_with(b"--");
            if comment {
                i += 2;
            }
            if bytes.get(i) == Some(&b'[') {
                let mut j = i + 1;
                while bytes.get(j) == Some(&b'=') {
                    j += 1;
                }
                if bytes.get(j) == Some(&b'[') {
                    if !comment {
                        self.token(Token::Opaque, line, index);
                    }
                    self.long_end = Some(format!("]{}]", &text[i + 1..j]));
                    i = j + 1;
                    continue;
                }
            }
            if comment {
                return;
            }
            let first = bytes[i];
            let start = i;
            i += 1;
            let token = if first.is_ascii_alphanumeric() || first == b'_' {
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                Token::Word(&text[start..i])
            } else {
                Token::Punct(first)
            };
            self.token(token, line, index);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_calls_keep_the_first_lines_and_mark_truncation() {
        let cap = super::super::assembler::MAX_NAMES;
        let lua = LuaIndex::table(&"getAddress('name')\n".repeat(cap + 1));
        assert_eq!(lua.calls.len(), cap);
        assert!(lua.partial);
        assert_eq!(lua.calls.last().unwrap().line, cap);
    }
}
