use anyhow::{Result, bail};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    pub line: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TokenKind {
    Newline,
    Indent,
    Dedent,
    Name(String),
    String {
        value: String,
        is_bytes: bool,
        is_fstring: bool,
        exprs: Vec<(usize, String)>,
    },
    Number,
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Dot,
    Ellipsis,
    Comma,
    Colon,
    Semi,
    Assign,
    ColonEqual,
    Arrow,
    At,
    Star,
    DoubleStar,
    Op(String),
    Eof,
}

struct Scanner<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    line: usize,
    at_bol: bool,
    paren_depth: usize,
    indents: Vec<usize>,
}

pub fn tokenize(source: &str) -> Result<Vec<Token>> {
    let mut src = source;
    if let Some(rest) = src.strip_prefix('\u{feff}') {
        src = rest;
    }
    let mut scanner = Scanner {
        src,
        bytes: src.as_bytes(),
        pos: 0,
        line: 1,
        at_bol: true,
        paren_depth: 0,
        indents: vec![0],
    };
    let mut tokens = Vec::new();
    scanner.scan_all(&mut tokens)?;
    Ok(tokens)
}

impl<'a> Scanner<'a> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<u8> {
        self.bytes.get(self.pos + offset).copied()
    }

    fn bump_newline(&mut self) -> bool {
        match self.peek() {
            Some(b'\n') => {
                self.pos += 1;
                self.line += 1;
                true
            }
            Some(b'\r') => {
                self.pos += 1;
                if self.peek() == Some(b'\n') {
                    self.pos += 1;
                }
                self.line += 1;
                true
            }
            _ => false,
        }
    }

    fn skip_comment(&mut self) {
        while let Some(b) = self.peek() {
            if b == b'\n' || b == b'\r' {
                break;
            }
            self.pos += 1;
        }
    }

    fn scan_all(&mut self, out: &mut Vec<Token>) -> Result<()> {
        while self.pos < self.bytes.len() {
            if self.at_bol && self.paren_depth == 0 {
                let mut col = 0usize;
                let line_start = self.line;
                while let Some(b) = self.peek() {
                    match b {
                        b' ' => {
                            col += 1;
                            self.pos += 1;
                        }
                        b'\t' => {
                            col = (col / 8 + 1) * 8;
                            self.pos += 1;
                        }
                        b'\x0c' => {
                            col = 0;
                            self.pos += 1;
                        }
                        _ => break,
                    }
                }
                if self.pos >= self.bytes.len() {
                    break;
                }
                match self.peek() {
                    Some(b'#') => {
                        self.skip_comment();
                        let _ = self.bump_newline();
                        continue;
                    }
                    Some(b'\n' | b'\r') => {
                        let _ = self.bump_newline();
                        continue;
                    }
                    Some(b'\\') => {
                        self.pos += 1;
                        if !self.bump_newline() {
                            bail!(
                                "line {}: unexpected character after line continuation",
                                self.line
                            );
                        }
                        continue;
                    }
                    _ => {}
                }
                self.at_bol = false;
                let current = *self.indents.last().expect("non-empty indent stack");
                if col > current {
                    self.indents.push(col);
                    out.push(Token {
                        kind: TokenKind::Indent,
                        line: line_start,
                    });
                } else if col < current {
                    while let Some(&top) = self.indents.last() {
                        if col < top {
                            self.indents.pop();
                            out.push(Token {
                                kind: TokenKind::Dedent,
                                line: line_start,
                            });
                        } else {
                            break;
                        }
                    }
                    if self.indents.last().copied() != Some(col) {
                        bail!(
                            "line {line_start}: unindent does not match any outer indentation level"
                        );
                    }
                }
            }

            while let Some(b) = self.peek() {
                if matches!(b, b' ' | b'\t' | b'\x0c') {
                    self.pos += 1;
                } else if b == b'\\' {
                    self.pos += 1;
                    if !self.bump_newline() {
                        bail!("line {}: unexpected character after backslash", self.line);
                    }
                } else {
                    break;
                }
            }

            if self.pos >= self.bytes.len() {
                break;
            }

            let line = self.line;
            match self.peek().unwrap() {
                b'#' => {
                    self.skip_comment();
                }
                b'\n' | b'\r' => {
                    let _ = self.bump_newline();
                    if self.paren_depth == 0 {
                        if !matches!(
                            out.last().map(|t| &t.kind),
                            Some(TokenKind::Newline | TokenKind::Indent | TokenKind::Dedent) | None
                        ) {
                            out.push(Token {
                                kind: TokenKind::Newline,
                                line,
                            });
                        }
                        self.at_bol = true;
                    }
                }
                b'(' => {
                    self.pos += 1;
                    self.paren_depth += 1;
                    out.push(Token {
                        kind: TokenKind::LParen,
                        line,
                    });
                }
                b')' => {
                    if self.paren_depth == 0 {
                        bail!("line {line}: unmatched ')'");
                    }
                    self.pos += 1;
                    self.paren_depth -= 1;
                    out.push(Token {
                        kind: TokenKind::RParen,
                        line,
                    });
                }
                b'[' => {
                    self.pos += 1;
                    self.paren_depth += 1;
                    out.push(Token {
                        kind: TokenKind::LBracket,
                        line,
                    });
                }
                b']' => {
                    if self.paren_depth == 0 {
                        bail!("line {line}: unmatched ']'");
                    }
                    self.pos += 1;
                    self.paren_depth -= 1;
                    out.push(Token {
                        kind: TokenKind::RBracket,
                        line,
                    });
                }
                b'{' => {
                    self.pos += 1;
                    self.paren_depth += 1;
                    out.push(Token {
                        kind: TokenKind::LBrace,
                        line,
                    });
                }
                b'}' => {
                    if self.paren_depth == 0 {
                        bail!("line {line}: unmatched '}}'");
                    }
                    self.pos += 1;
                    self.paren_depth -= 1;
                    out.push(Token {
                        kind: TokenKind::RBrace,
                        line,
                    });
                }
                b',' => {
                    self.pos += 1;
                    out.push(Token {
                        kind: TokenKind::Comma,
                        line,
                    });
                }
                b';' => {
                    self.pos += 1;
                    out.push(Token {
                        kind: TokenKind::Semi,
                        line,
                    });
                }
                b'.' => {
                    if self.peek_at(1) == Some(b'.') && self.peek_at(2) == Some(b'.') {
                        self.pos += 3;
                        out.push(Token {
                            kind: TokenKind::Ellipsis,
                            line,
                        });
                    } else if self.peek_at(1).is_some_and(|d| d.is_ascii_digit()) {
                        self.scan_number()?;
                        out.push(Token {
                            kind: TokenKind::Number,
                            line,
                        });
                    } else {
                        self.pos += 1;
                        out.push(Token {
                            kind: TokenKind::Dot,
                            line,
                        });
                    }
                }
                b'0'..=b'9' => {
                    self.scan_number()?;
                    out.push(Token {
                        kind: TokenKind::Number,
                        line,
                    });
                }
                b'\'' | b'"' => {
                    let tok = self.scan_string("", line)?;
                    out.push(tok);
                }
                _ => {
                    if let Some((prefix_len, quote_offset)) = self.string_prefix() {
                        let prefix = &self.src[self.pos..self.pos + prefix_len];
                        self.pos += quote_offset;
                        let tok = self.scan_string(prefix, line)?;
                        out.push(tok);
                    } else if self.is_ident_start() {
                        let name = self.scan_ident();
                        out.push(Token {
                            kind: TokenKind::Name(name),
                            line,
                        });
                    } else {
                        let tok = self.scan_operator(line)?;
                        out.push(tok);
                    }
                }
            }
        }

        if self.paren_depth != 0 {
            bail!("line {}: unclosed parenthesis/bracket/brace", self.line);
        }
        if !matches!(
            out.last().map(|t| &t.kind),
            Some(TokenKind::Newline | TokenKind::Dedent) | None
        ) {
            out.push(Token {
                kind: TokenKind::Newline,
                line: self.line,
            });
        }
        while self.indents.len() > 1 {
            self.indents.pop();
            out.push(Token {
                kind: TokenKind::Dedent,
                line: self.line,
            });
        }
        out.push(Token {
            kind: TokenKind::Eof,
            line: self.line,
        });
        Ok(())
    }

    fn string_prefix(&self) -> Option<(usize, usize)> {
        let mut len = 0usize;
        while len < 2 {
            match self.peek_at(len) {
                Some(c) if matches!(c.to_ascii_lowercase(), b'r' | b'u' | b'b' | b'f') => len += 1,
                _ => break,
            }
        }
        if len == 0 {
            return None;
        }
        if !matches!(self.peek_at(len), Some(b'\'' | b'"')) {
            return None;
        }
        let p = self.src[self.pos..self.pos + len].to_ascii_lowercase();
        let valid = matches!(
            p.as_str(),
            "r" | "u" | "b" | "f" | "rb" | "br" | "rf" | "fr"
        );
        valid.then_some((len, len))
    }

    fn is_ident_start(&self) -> bool {
        let Some(ch) = self.src[self.pos..].chars().next() else {
            return false;
        };
        ch == '_' || ch.is_alphabetic()
    }

    fn scan_ident(&mut self) -> String {
        let start = self.pos;
        for ch in self.src[start..].chars() {
            if ch == '_' || ch.is_alphanumeric() {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
        self.src[start..self.pos].to_owned()
    }

    fn scan_number(&mut self) -> Result<()> {
        if self.peek() == Some(b'0')
            && matches!(
                self.peek_at(1),
                Some(b'x' | b'X' | b'o' | b'O' | b'b' | b'B')
            )
        {
            let base = self.peek_at(1).unwrap().to_ascii_lowercase();
            self.pos += 2;
            let mut digits = 0usize;
            while let Some(b) = self.peek() {
                if b == b'_' {
                    self.pos += 1;
                    continue;
                }
                let ok = match base {
                    b'x' => b.is_ascii_hexdigit(),
                    b'o' => matches!(b, b'0'..=b'7'),
                    b'b' => matches!(b, b'0' | b'1'),
                    _ => false,
                };
                if ok {
                    digits += 1;
                    self.pos += 1;
                } else {
                    break;
                }
            }
            if digits == 0 {
                bail!("line {}: invalid numeric literal", self.line);
            }
            return Ok(());
        }
        while let Some(b) = self.peek() {
            if b.is_ascii_digit() || b == b'_' {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            while let Some(b) = self.peek() {
                if b.is_ascii_digit() || b == b'_' {
                    self.pos += 1;
                } else {
                    break;
                }
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            let mut digits = 0usize;
            while let Some(b) = self.peek() {
                if b.is_ascii_digit() || b == b'_' {
                    if b.is_ascii_digit() {
                        digits += 1;
                    }
                    self.pos += 1;
                } else {
                    break;
                }
            }
            if digits == 0 {
                bail!("line {}: invalid exponent in numeric literal", self.line);
            }
        }
        if matches!(self.peek(), Some(b'j' | b'J')) {
            self.pos += 1;
        }
        Ok(())
    }

    fn scan_operator(&mut self, line: usize) -> Result<Token> {
        let rem = &self.src[self.pos..];
        for three in ["//=", "**=", "<<=", ">>="] {
            if rem.starts_with(three) {
                self.pos += 3;
                return Ok(Token {
                    kind: TokenKind::Op(three.to_owned()),
                    line,
                });
            }
        }
        if rem.starts_with(":=") {
            self.pos += 2;
            return Ok(Token {
                kind: TokenKind::ColonEqual,
                line,
            });
        }
        if rem.starts_with("->") {
            self.pos += 2;
            return Ok(Token {
                kind: TokenKind::Arrow,
                line,
            });
        }
        if rem.starts_with("**") {
            self.pos += 2;
            return Ok(Token {
                kind: TokenKind::DoubleStar,
                line,
            });
        }
        for two in [
            "==", "!=", "<=", ">=", "//", "<<", ">>", "+=", "-=", "*=", "/=", "%=", "&=", "|=",
            "^=", "@=",
        ] {
            if rem.starts_with(two) {
                self.pos += 2;
                return Ok(Token {
                    kind: TokenKind::Op(two.to_owned()),
                    line,
                });
            }
        }
        let b = self.peek().unwrap();
        let kind = match b {
            b':' => TokenKind::Colon,
            b'=' => TokenKind::Assign,
            b'@' => TokenKind::At,
            b'*' => TokenKind::Star,
            b'+' | b'-' | b'/' | b'%' | b'&' | b'|' | b'^' | b'~' | b'<' | b'>' => {
                TokenKind::Op((b as char).to_string())
            }
            _ => bail!(
                "line {line}: unexpected character {:?}",
                rem.chars().next().unwrap()
            ),
        };
        self.pos += 1;
        Ok(Token { kind, line })
    }

    fn scan_string(&mut self, prefix: &str, start_line: usize) -> Result<Token> {
        let lower = prefix.to_ascii_lowercase();
        let is_raw = lower.contains('r');
        let is_bytes = lower.contains('b');
        let is_fstring = lower.contains('f');
        let quote = self
            .peek()
            .context_line(start_line, "expected string quote")?;
        let triple = self.peek_at(1) == Some(quote) && self.peek_at(2) == Some(quote);
        self.pos += if triple { 3 } else { 1 };

        let mut value = String::new();
        let mut exprs = Vec::new();
        loop {
            if self.pos >= self.bytes.len() {
                bail!("line {start_line}: unterminated string literal");
            }
            let b = self.peek().unwrap();
            if triple {
                if b == quote && self.peek_at(1) == Some(quote) && self.peek_at(2) == Some(quote) {
                    self.pos += 3;
                    break;
                }
            } else if b == quote {
                self.pos += 1;
                break;
            } else if b == b'\n' || b == b'\r' {
                bail!("line {}: EOL while scanning string literal", self.line);
            }

            if is_fstring && b == b'{' {
                if self.peek_at(1) == Some(b'{') {
                    self.pos += 2;
                    value.push('{');
                    continue;
                }
                self.pos += 1;
                self.scan_fstring_expr(&mut exprs)?;
                continue;
            }
            if is_fstring && b == b'}' {
                if self.peek_at(1) == Some(b'}') {
                    self.pos += 2;
                    value.push('}');
                    continue;
                }
                bail!("line {}: f-string: single '}}' is not allowed", self.line);
            }

            if b == b'\\' {
                self.pos += 1;
                if self.pos >= self.bytes.len() {
                    bail!("line {}: unterminated escape in string literal", self.line);
                }
                if self.bump_newline() {
                    if is_raw {
                        value.push('\\');
                        value.push('\n');
                    }
                    continue;
                }
                if is_raw {
                    value.push('\\');
                    let ch = self.src[self.pos..].chars().next().unwrap();
                    self.pos += ch.len_utf8();
                    value.push(ch);
                } else {
                    let ch = self.scan_escape()?;
                    if let Some(c) = ch {
                        value.push(c);
                    }
                }
                continue;
            }

            if self.bump_newline() {
                value.push('\n');
                continue;
            }
            let ch = self.src[self.pos..].chars().next().unwrap();
            self.pos += ch.len_utf8();
            value.push(ch);
        }

        Ok(Token {
            kind: TokenKind::String {
                value,
                is_bytes,
                is_fstring,
                exprs,
            },
            line: start_line,
        })
    }

    fn scan_escape(&mut self) -> Result<Option<char>> {
        let ch = self.src[self.pos..].chars().next().unwrap();
        self.pos += ch.len_utf8();
        let out = match ch {
            '\\' => '\\',
            '\'' => '\'',
            '"' => '"',
            'a' => '\x07',
            'b' => '\x08',
            'f' => '\x0c',
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            'v' => '\x0b',
            '0'..='7' => {
                let mut val = ch as u32 - '0' as u32;
                for _ in 0..2 {
                    if let Some(b @ b'0'..=b'7') = self.peek() {
                        self.pos += 1;
                        val = val * 8 + (b - b'0') as u32;
                    } else {
                        break;
                    }
                }
                char::from_u32(val).unwrap_or('\u{fffd}')
            }
            'x' => self.scan_hex_escape(2)?,
            'u' => self.scan_hex_escape(4)?,
            'U' => self.scan_hex_escape(8)?,
            'N' => {
                if self.peek() != Some(b'{') {
                    bail!("line {}: malformed \\N escape", self.line);
                }
                self.pos += 1;
                while let Some(b) = self.peek() {
                    self.pos += 1;
                    if b == b'}' {
                        return Ok(Some('\u{fffd}'));
                    }
                }
                bail!("line {}: unterminated \\N escape", self.line);
            }
            other => {
                return Ok(Some(other));
            }
        };
        Ok(Some(out))
    }

    fn scan_hex_escape(&mut self, digits: usize) -> Result<char> {
        if self.pos + digits > self.bytes.len() {
            bail!("line {}: truncated unicode/hex escape", self.line);
        }
        let slice = &self.src[self.pos..self.pos + digits];
        if !slice.bytes().all(|b| b.is_ascii_hexdigit()) {
            bail!("line {}: invalid hex escape", self.line);
        }
        self.pos += digits;
        let code = u32::from_str_radix(slice, 16)?;
        Ok(char::from_u32(code).unwrap_or('\u{fffd}'))
    }

    fn scan_fstring_expr(&mut self, exprs: &mut Vec<(usize, String)>) -> Result<()> {
        let expr_line = self.line;
        let expr_start = self.pos;
        let mut depth = 0usize;
        let mut expr_end = None;

        while self.pos < self.bytes.len() {
            let b = self.peek().unwrap();
            match b {
                b'(' | b'[' | b'{' => {
                    depth += 1;
                    self.pos += 1;
                }
                b')' | b']' => {
                    if depth == 0 {
                        bail!("line {}: f-string: unmatched '{}'", self.line, b as char);
                    }
                    depth -= 1;
                    self.pos += 1;
                }
                b'}' => {
                    if depth == 0 {
                        let end = expr_end.unwrap_or(self.pos);
                        let raw = &self.src[expr_start..end];
                        if raw.trim().is_empty() {
                            bail!("line {expr_line}: f-string: empty expression not allowed");
                        }
                        exprs.push((expr_line, raw.to_owned()));
                        self.pos += 1;
                        return Ok(());
                    }
                    depth -= 1;
                    self.pos += 1;
                }
                b':' if depth == 0 => {
                    if self.peek_at(1) == Some(b'=') {
                        self.pos += 2;
                    } else {
                        let end = expr_end.unwrap_or(self.pos);
                        let raw = &self.src[expr_start..end];
                        if raw.trim().is_empty() {
                            bail!("line {expr_line}: f-string: empty expression not allowed");
                        }
                        exprs.push((expr_line, raw.to_owned()));
                        self.pos += 1;
                        self.skip_fstring_format_spec(exprs)?;
                        return Ok(());
                    }
                }
                b'!' if depth == 0 && expr_end.is_none() => {
                    if self.peek_at(1) == Some(b'=') {
                        self.pos += 2;
                    } else {
                        expr_end = Some(self.pos);
                        self.pos += 1;
                    }
                }
                b'=' if depth == 0 && expr_end.is_none() => {
                    if matches!(self.peek_at(1), Some(b'=')) {
                        self.pos += 2;
                    } else {
                        // Debug f'{expr=}' syntax
                        let next_non_ws =
                            self.src[self.pos + 1..].trim_start_matches([' ', '\t', '\r', '\n']);
                        if next_non_ws.starts_with('}')
                            || next_non_ws.starts_with('!')
                            || next_non_ws.starts_with(':')
                        {
                            expr_end = Some(self.pos);
                            self.pos += 1;
                        } else {
                            self.pos += 1;
                        }
                    }
                }
                b'\'' | b'"' => {
                    let tok = self.scan_string("", self.line)?;
                    if let TokenKind::String { exprs: nested, .. } = tok.kind {
                        exprs.extend(nested);
                    }
                }
                b'#' => {
                    self.skip_comment();
                }
                b'\n' | b'\r' => {
                    let _ = self.bump_newline();
                }
                _ => {
                    if let Some((prefix_len, quote_offset)) = self.string_prefix() {
                        let prefix = &self.src[self.pos..self.pos + prefix_len];
                        self.pos += quote_offset;
                        let tok = self.scan_string(prefix, self.line)?;
                        if let TokenKind::String { exprs: nested, .. } = tok.kind {
                            exprs.extend(nested);
                        }
                    } else if self.is_ident_start() {
                        let _ = self.scan_ident();
                    } else {
                        let ch = self.src[self.pos..].chars().next().unwrap();
                        self.pos += ch.len_utf8();
                    }
                }
            }
        }
        bail!("line {expr_line}: f-string: expecting '}}'");
    }

    fn skip_fstring_format_spec(&mut self, exprs: &mut Vec<(usize, String)>) -> Result<()> {
        while self.pos < self.bytes.len() {
            match self.peek().unwrap() {
                b'}' => {
                    self.pos += 1;
                    return Ok(());
                }
                b'{' => {
                    if self.peek_at(1) == Some(b'{') {
                        self.pos += 2;
                    } else {
                        self.pos += 1;
                        self.scan_fstring_expr(exprs)?;
                    }
                }
                b'\n' | b'\r' => {
                    let _ = self.bump_newline();
                }
                _ => {
                    let ch = self.src[self.pos..].chars().next().unwrap();
                    self.pos += ch.len_utf8();
                }
            }
        }
        bail!("line {}: unterminated f-string format specifier", self.line);
    }
}

trait OptionExt<T> {
    fn context_line(self, line: usize, msg: &str) -> Result<T>;
}

impl<T> OptionExt<T> for Option<T> {
    fn context_line(self, line: usize, msg: &str) -> Result<T> {
        match self {
            Some(v) => Ok(v),
            None => bail!("line {line}: {msg}"),
        }
    }
}
