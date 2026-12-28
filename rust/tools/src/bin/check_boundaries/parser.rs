use super::lexer::{Token, TokenKind, tokenize};
use super::rules::{Dependency, resolve_relative};
use anyhow::{Result, bail};
use std::collections::HashSet;

const KEYWORDS: &[&str] = &[
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class", "continue",
    "def", "del", "elif", "else", "except", "finally", "for", "from", "global", "if", "import",
    "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while",
    "with", "yield",
];

#[derive(Clone, Debug)]
pub struct Alias {
    pub name: String,
    pub asname: Option<String>,
}

#[derive(Clone, Debug)]
pub enum Stmt {
    Import {
        line: usize,
        names: Vec<Alias>,
    },
    ImportFrom {
        line: usize,
        level: usize,
        module: Option<String>,
        names: Vec<Alias>,
    },
    Compound {
        exprs: Vec<Expr>,
        suites: Vec<Vec<Stmt>>,
    },
    Exprs(Vec<Expr>),
    Noop,
}

#[derive(Clone, Debug)]
pub enum Expr {
    Name(String),
    StrLiteral(String),
    OtherConstant,
    Attribute {
        line: usize,
        value: Box<Expr>,
        attr: String,
    },
    Call {
        line: usize,
        func: Box<Expr>,
        args: Vec<CallArg>,
        keywords: Vec<Expr>,
    },
    Group(Vec<Expr>),
}

#[derive(Clone, Debug)]
pub struct CallArg {
    pub starred: bool,
    pub expr: Expr,
}

impl Expr {
    fn line(&self, fallback: usize) -> usize {
        match self {
            Expr::Attribute { line, .. } | Expr::Call { line, .. } => *line,
            _ => fallback,
        }
    }
}

pub fn dependencies(source: &str, package: &str) -> Result<Vec<Dependency>> {
    let stmts = parse_module(source)?;
    let mut importlib_names: HashSet<String> = HashSet::from(["importlib".to_owned()]);
    let mut import_functions: HashSet<String> = HashSet::from(["__import__".to_owned()]);
    let mut out = Vec::new();

    walk_imports(
        &stmts,
        package,
        &mut importlib_names,
        &mut import_functions,
        &mut out,
    )?;
    walk_calls(
        &stmts,
        package,
        &importlib_names,
        &import_functions,
        &mut out,
    )?;
    Ok(out)
}

fn walk_imports(
    stmts: &[Stmt],
    package: &str,
    importlib_names: &mut HashSet<String>,
    import_functions: &mut HashSet<String>,
    out: &mut Vec<Dependency>,
) -> Result<()> {
    for stmt in stmts {
        match stmt {
            Stmt::Import { line, names } => {
                for entry in names {
                    if entry.name == "importlib" {
                        importlib_names
                            .insert(entry.asname.clone().unwrap_or_else(|| entry.name.clone()));
                    }
                    out.push((*line, entry.name.clone()));
                }
            }
            Stmt::ImportFrom {
                line,
                level,
                module,
                names,
            } => {
                let mut name = module.clone().unwrap_or_default();
                if *level > 0 {
                    let prefixed = format!("{}{name}", ".".repeat(*level));
                    name = resolve_relative(&prefixed, package)?;
                }
                for entry in names {
                    if name == "importlib" && entry.name == "import_module" {
                        import_functions
                            .insert(entry.asname.clone().unwrap_or_else(|| entry.name.clone()));
                    }
                    out.push((*line, format!("{name}.{}", entry.name)));
                }
            }
            Stmt::Compound { suites, .. } => {
                for suite in suites {
                    walk_imports(suite, package, importlib_names, import_functions, out)?;
                }
            }
            Stmt::Exprs(_) | Stmt::Noop => {}
        }
    }
    Ok(())
}

fn walk_calls(
    stmts: &[Stmt],
    package: &str,
    importlib_names: &HashSet<String>,
    import_functions: &HashSet<String>,
    out: &mut Vec<Dependency>,
) -> Result<()> {
    for stmt in stmts {
        match stmt {
            Stmt::Compound { exprs, suites } => {
                for expr in exprs {
                    walk_expr_calls(expr, package, importlib_names, import_functions, out)?;
                }
                for suite in suites {
                    walk_calls(suite, package, importlib_names, import_functions, out)?;
                }
            }
            Stmt::Exprs(exprs) => {
                for expr in exprs {
                    walk_expr_calls(expr, package, importlib_names, import_functions, out)?;
                }
            }
            Stmt::Import { .. } | Stmt::ImportFrom { .. } | Stmt::Noop => {}
        }
    }
    Ok(())
}

fn walk_expr_calls(
    expr: &Expr,
    package: &str,
    importlib_names: &HashSet<String>,
    import_functions: &HashSet<String>,
    out: &mut Vec<Dependency>,
) -> Result<()> {
    match expr {
        Expr::Call {
            line,
            func,
            args,
            keywords,
        } => {
            if let Some(first) = args.first()
                && !first.starred
                && let Expr::StrLiteral(raw) = &first.expr
            {
                let dynamic = match func.as_ref() {
                    Expr::Name(id) => import_functions.contains(id),
                    Expr::Attribute { value, attr, .. } => {
                        attr == "import_module"
                            && matches!(value.as_ref(), Expr::Name(id) if importlib_names.contains(id))
                    }
                    _ => false,
                };
                if dynamic {
                    let resolved = if raw.starts_with('.') {
                        resolve_relative(raw, package)?
                    } else {
                        raw.clone()
                    };
                    out.push((*line, resolved));
                }
            }
            walk_expr_calls(func, package, importlib_names, import_functions, out)?;
            for arg in args {
                walk_expr_calls(&arg.expr, package, importlib_names, import_functions, out)?;
            }
            for kw in keywords {
                walk_expr_calls(kw, package, importlib_names, import_functions, out)?;
            }
        }
        Expr::Attribute { value, .. } => {
            walk_expr_calls(value, package, importlib_names, import_functions, out)?;
        }
        Expr::Group(items) => {
            for item in items {
                walk_expr_calls(item, package, importlib_names, import_functions, out)?;
            }
        }
        Expr::Name(_) | Expr::StrLiteral(_) | Expr::OtherConstant => {}
    }
    Ok(())
}

pub fn parse_module(source: &str) -> Result<Vec<Stmt>> {
    let tokens = tokenize(source)?;
    let mut parser = Parser {
        tokens,
        pos: 0,
        line_offset: 0,
    };
    parser.parse_file()
}

fn parse_embedded_expr(raw: &str, base_line: usize) -> Result<Expr> {
    let trimmed = raw.trim_start_matches([' ', '\t']);
    let wrapped = format!("(\n{trimmed}\n)");
    let tokens = tokenize(&wrapped)?;
    let mut parser = Parser {
        tokens,
        pos: 0,
        line_offset: base_line.saturating_sub(2),
    };
    let expr = parser.parse_testlist_star_expr()?;
    parser.skip_newlines();
    if !matches!(parser.peek_kind(), TokenKind::Eof) {
        bail!(
            "line {}: unexpected token in f-string expression",
            parser.line()
        );
    }
    Ok(expr)
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    line_offset: usize,
}

impl Parser {
    fn peek(&self) -> &Token {
        self.tokens
            .get(self.pos)
            .unwrap_or_else(|| self.tokens.last().unwrap())
    }

    fn peek_kind(&self) -> &TokenKind {
        &self.peek().kind
    }

    fn peek_kind_at(&self, offset: usize) -> &TokenKind {
        &self
            .tokens
            .get(self.pos + offset)
            .unwrap_or_else(|| self.tokens.last().unwrap())
            .kind
    }

    fn line(&self) -> usize {
        self.peek().line + self.line_offset
    }

    fn bump(&mut self) -> Token {
        let mut tok = self.peek().clone();
        tok.line += self.line_offset;
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        tok
    }

    fn is_kw(&self, kw: &str) -> bool {
        matches!(self.peek_kind(), TokenKind::Name(s) if s == kw)
    }

    fn is_kw_at(&self, offset: usize, kw: &str) -> bool {
        matches!(self.peek_kind_at(offset), TokenKind::Name(s) if s == kw)
    }

    fn eat_kw(&mut self, kw: &str) -> bool {
        if self.is_kw(kw) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn expect_kw(&mut self, kw: &str) -> Result<usize> {
        let line = self.line();
        if self.eat_kw(kw) {
            Ok(line)
        } else {
            bail!(
                "line {line}: expected keyword '{kw}', found {:?}",
                self.peek_kind()
            );
        }
    }

    fn expect_ident(&mut self) -> Result<String> {
        let line = self.line();
        match self.peek_kind() {
            TokenKind::Name(s) if !KEYWORDS.contains(&s.as_str()) => {
                let s = s.clone();
                self.bump();
                Ok(s)
            }
            other => bail!("line {line}: expected identifier, found {other:?}"),
        }
    }

    fn eat(&mut self, kind: &TokenKind) -> bool {
        if self.peek_kind() == kind {
            self.bump();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, kind: &TokenKind) -> Result<usize> {
        let line = self.line();
        if self.eat(kind) {
            Ok(line)
        } else {
            bail!(
                "line {line}: expected {kind:?}, found {:?}",
                self.peek_kind()
            );
        }
    }

    fn skip_newlines(&mut self) {
        while matches!(self.peek_kind(), TokenKind::Newline) {
            self.bump();
        }
    }

    fn parse_file(&mut self) -> Result<Vec<Stmt>> {
        let mut stmts = Vec::new();
        loop {
            self.skip_newlines();
            if matches!(self.peek_kind(), TokenKind::Eof) {
                break;
            }
            self.parse_stmt(&mut stmts)?;
        }
        Ok(stmts)
    }

    fn parse_stmt(&mut self, out: &mut Vec<Stmt>) -> Result<()> {
        if self.is_compound_start() {
            let stmt = self.parse_compound_stmt()?;
            out.push(stmt);
        } else {
            self.parse_simple_stmts(out)?;
        }
        Ok(())
    }

    fn is_compound_start(&self) -> bool {
        if matches!(self.peek_kind(), TokenKind::At) {
            return true;
        }
        match self.peek_kind() {
            TokenKind::Name(s) => {
                matches!(
                    s.as_str(),
                    "if" | "while" | "for" | "try" | "with" | "def" | "class" | "async"
                ) || (s == "match" && self.looks_like_match_stmt())
            }
            _ => false,
        }
    }

    fn looks_like_match_stmt(&self) -> bool {
        !matches!(
            self.peek_kind_at(1),
            TokenKind::Assign
                | TokenKind::Colon
                | TokenKind::Comma
                | TokenKind::Semi
                | TokenKind::Newline
                | TokenKind::Dot
                | TokenKind::Op(_)
                | TokenKind::ColonEqual
        ) && {
            let mut depth = 0isize;
            let mut idx = 1usize;
            loop {
                match self.peek_kind_at(idx) {
                    TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => depth += 1,
                    TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => depth -= 1,
                    TokenKind::Colon if depth == 0 => {
                        return matches!(self.peek_kind_at(idx + 1), TokenKind::Newline);
                    }
                    TokenKind::Newline | TokenKind::Semi | TokenKind::Eof if depth <= 0 => {
                        return false;
                    }
                    _ => {}
                }
                idx += 1;
            }
        }
    }

    fn parse_simple_stmts(&mut self, out: &mut Vec<Stmt>) -> Result<()> {
        loop {
            let stmt = self.parse_small_stmt()?;
            out.push(stmt);
            if self.eat(&TokenKind::Semi) {
                if matches!(
                    self.peek_kind(),
                    TokenKind::Newline | TokenKind::Eof | TokenKind::Dedent
                ) {
                    break;
                }
            } else {
                break;
            }
        }
        if !matches!(self.peek_kind(), TokenKind::Eof | TokenKind::Dedent) {
            self.expect(&TokenKind::Newline)?;
        }
        Ok(())
    }

    fn parse_small_stmt(&mut self) -> Result<Stmt> {
        match self.peek_kind() {
            TokenKind::Name(s) => match s.as_str() {
                "import" => self.parse_import_stmt(),
                "from" => self.parse_from_import_stmt(),
                "pass" | "break" | "continue" => {
                    self.bump();
                    Ok(Stmt::Noop)
                }
                "global" | "nonlocal" => {
                    self.bump();
                    self.expect_ident()?;
                    while self.eat(&TokenKind::Comma) {
                        self.expect_ident()?;
                    }
                    Ok(Stmt::Noop)
                }
                "return" => {
                    self.bump();
                    if self.at_stmt_end() {
                        Ok(Stmt::Noop)
                    } else {
                        Ok(Stmt::Exprs(vec![self.parse_testlist_star_expr()?]))
                    }
                }
                "del" => {
                    self.bump();
                    Ok(Stmt::Exprs(vec![self.parse_exprlist()?]))
                }
                "raise" => {
                    self.bump();
                    if self.at_stmt_end() {
                        Ok(Stmt::Noop)
                    } else {
                        let mut exprs = vec![self.parse_test()?];
                        if self.eat_kw("from") {
                            exprs.push(self.parse_test()?);
                        }
                        Ok(Stmt::Exprs(exprs))
                    }
                }
                "assert" => {
                    self.bump();
                    let mut exprs = vec![self.parse_test()?];
                    if self.eat(&TokenKind::Comma) {
                        exprs.push(self.parse_test()?);
                    }
                    Ok(Stmt::Exprs(exprs))
                }
                "yield" => {
                    let expr = self.parse_yield_expr()?;
                    Ok(Stmt::Exprs(vec![expr]))
                }
                "type" if self.looks_like_type_alias() => self.parse_type_alias_stmt(),
                _ => self.parse_expr_stmt(),
            },
            _ => self.parse_expr_stmt(),
        }
    }

    fn looks_like_type_alias(&self) -> bool {
        matches!(self.peek_kind_at(1), TokenKind::Name(s) if !KEYWORDS.contains(&s.as_str()))
            && matches!(
                self.peek_kind_at(2),
                TokenKind::Assign | TokenKind::LBracket
            )
    }

    fn parse_type_alias_stmt(&mut self) -> Result<Stmt> {
        self.bump();
        self.expect_ident()?;
        let mut exprs = Vec::new();
        if self.eat(&TokenKind::LBracket) {
            self.skip_type_params(&mut exprs)?;
        }
        self.expect(&TokenKind::Assign)?;
        exprs.push(self.parse_test()?);
        Ok(Stmt::Exprs(exprs))
    }

    fn at_stmt_end(&self) -> bool {
        matches!(
            self.peek_kind(),
            TokenKind::Newline | TokenKind::Semi | TokenKind::Eof | TokenKind::Dedent
        )
    }

    fn parse_import_stmt(&mut self) -> Result<Stmt> {
        let line = self.expect_kw("import")?;
        let mut names = Vec::new();
        loop {
            let name = self.parse_dotted_name()?;
            let asname = if self.eat_kw("as") {
                Some(self.expect_ident()?)
            } else {
                None
            };
            names.push(Alias { name, asname });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        Ok(Stmt::Import { line, names })
    }

    fn parse_from_import_stmt(&mut self) -> Result<Stmt> {
        let line = self.expect_kw("from")?;
        let mut level = 0usize;
        loop {
            if self.eat(&TokenKind::Dot) {
                level += 1;
            } else if self.eat(&TokenKind::Ellipsis) {
                level += 3;
            } else {
                break;
            }
        }
        let module = if level == 0 || !self.is_kw("import") {
            Some(self.parse_dotted_name()?)
        } else {
            None
        };
        self.expect_kw("import")?;
        let mut names = Vec::new();
        if self.eat(&TokenKind::Star) {
            names.push(Alias {
                name: "*".to_owned(),
                asname: None,
            });
        } else if self.eat(&TokenKind::LParen) {
            while !matches!(self.peek_kind(), TokenKind::RParen) {
                let ident = self.expect_ident()?;
                let asname = if self.eat_kw("as") {
                    Some(self.expect_ident()?)
                } else {
                    None
                };
                names.push(Alias {
                    name: ident,
                    asname,
                });
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            self.expect(&TokenKind::RParen)?;
        } else {
            loop {
                let ident = self.expect_ident()?;
                let asname = if self.eat_kw("as") {
                    Some(self.expect_ident()?)
                } else {
                    None
                };
                names.push(Alias {
                    name: ident,
                    asname,
                });
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
        }
        Ok(Stmt::ImportFrom {
            line,
            level,
            module,
            names,
        })
    }

    fn parse_dotted_name(&mut self) -> Result<String> {
        let mut name = self.expect_ident()?;
        while self.eat(&TokenKind::Dot) {
            name.push('.');
            name.push_str(&self.expect_ident()?);
        }
        Ok(name)
    }

    fn parse_expr_stmt(&mut self) -> Result<Stmt> {
        let first = self.parse_testlist_star_expr()?;
        let mut exprs = vec![first];
        if self.eat(&TokenKind::Colon) {
            exprs.push(self.parse_test()?);
            if self.eat(&TokenKind::Assign) {
                exprs.push(self.parse_rhs_or_yield()?);
            }
        } else if let TokenKind::Op(op) = self.peek_kind()
            && op.ends_with('=')
            && !matches!(op.as_str(), "==" | "!=" | "<=" | ">=")
        {
            self.bump();
            exprs.push(self.parse_rhs_or_yield()?);
        } else {
            while self.eat(&TokenKind::Assign) {
                exprs.push(self.parse_rhs_or_yield()?);
            }
        }
        Ok(Stmt::Exprs(exprs))
    }

    fn parse_rhs_or_yield(&mut self) -> Result<Expr> {
        if self.is_kw("yield") {
            self.parse_yield_expr()
        } else {
            self.parse_testlist_star_expr()
        }
    }

    fn parse_compound_stmt(&mut self) -> Result<Stmt> {
        let mut exprs = Vec::new();
        while self.eat(&TokenKind::At) {
            exprs.push(self.parse_named_test()?);
            self.expect(&TokenKind::Newline)?;
            self.skip_newlines();
        }
        if self.eat_kw("async") {
            if self.is_kw("def") {
                return self.parse_funcdef(exprs);
            } else if self.is_kw("with") {
                return self.parse_with_stmt(exprs);
            } else if self.is_kw("for") {
                return self.parse_for_stmt(exprs);
            } else {
                bail!("line {}: unexpected token after 'async'", self.line());
            }
        }
        if !exprs.is_empty() && !self.is_kw("def") && !self.is_kw("class") {
            bail!("line {}: decorator must precede def or class", self.line());
        }
        if self.is_kw("def") {
            self.parse_funcdef(exprs)
        } else if self.is_kw("class") {
            self.parse_classdef(exprs)
        } else if self.is_kw("if") {
            self.parse_if_stmt()
        } else if self.is_kw("while") {
            self.parse_while_stmt()
        } else if self.is_kw("for") {
            self.parse_for_stmt(exprs)
        } else if self.is_kw("with") {
            self.parse_with_stmt(exprs)
        } else if self.is_kw("try") {
            self.parse_try_stmt()
        } else if self.is_kw("match") {
            self.parse_match_stmt()
        } else {
            bail!("line {}: expected compound statement", self.line())
        }
    }

    fn parse_suite(&mut self) -> Result<Vec<Stmt>> {
        if self.eat(&TokenKind::Newline) {
            self.skip_newlines();
            self.expect(&TokenKind::Indent)?;
            let mut stmts = Vec::new();
            loop {
                self.skip_newlines();
                if self.eat(&TokenKind::Dedent) {
                    break;
                }
                if matches!(self.peek_kind(), TokenKind::Eof) {
                    bail!("line {}: expected DEDENT before EOF", self.line());
                }
                self.parse_stmt(&mut stmts)?;
            }
            Ok(stmts)
        } else {
            let mut stmts = Vec::new();
            self.parse_simple_stmts(&mut stmts)?;
            Ok(stmts)
        }
    }

    fn skip_type_params(&mut self, exprs: &mut Vec<Expr>) -> Result<()> {
        while !matches!(self.peek_kind(), TokenKind::RBracket) {
            let _ = self.eat(&TokenKind::Star) || self.eat(&TokenKind::DoubleStar);
            self.expect_ident()?;
            if self.eat(&TokenKind::Colon) {
                exprs.push(self.parse_test()?);
            }
            if self.eat(&TokenKind::Assign) {
                exprs.push(self.parse_test()?);
            }
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RBracket)?;
        Ok(())
    }

    fn parse_funcdef(&mut self, mut exprs: Vec<Expr>) -> Result<Stmt> {
        self.expect_kw("def")?;
        self.expect_ident()?;
        if self.eat(&TokenKind::LBracket) {
            self.skip_type_params(&mut exprs)?;
        }
        self.expect(&TokenKind::LParen)?;
        self.parse_parameters(&mut exprs, &TokenKind::RParen, true)?;
        self.expect(&TokenKind::RParen)?;
        if self.eat(&TokenKind::Arrow) {
            exprs.push(self.parse_test()?);
        }
        self.expect(&TokenKind::Colon)?;
        let body = self.parse_suite()?;
        Ok(Stmt::Compound {
            exprs,
            suites: vec![body],
        })
    }

    fn parse_parameters(
        &mut self,
        exprs: &mut Vec<Expr>,
        end: &TokenKind,
        allow_annotations: bool,
    ) -> Result<()> {
        while self.peek_kind() != end {
            if matches!(self.peek_kind(), TokenKind::Op(s) if s == "/") {
                self.bump();
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
                continue;
            }
            if self.eat(&TokenKind::Star) {
                if self.peek_kind() != &TokenKind::Comma && self.peek_kind() != end {
                    self.expect_ident()?;
                    if allow_annotations && self.eat(&TokenKind::Colon) {
                        exprs.push(self.parse_star_annotation()?);
                    }
                }
            } else if self.eat(&TokenKind::DoubleStar) {
                self.expect_ident()?;
                if allow_annotations && self.eat(&TokenKind::Colon) {
                    exprs.push(self.parse_test()?);
                }
            } else {
                self.expect_ident()?;
                if allow_annotations && self.eat(&TokenKind::Colon) {
                    exprs.push(self.parse_test()?);
                }
                if self.eat(&TokenKind::Assign) {
                    exprs.push(self.parse_test()?);
                }
            }
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        Ok(())
    }

    fn parse_star_annotation(&mut self) -> Result<Expr> {
        if self.eat(&TokenKind::Star) {
            self.parse_expr()
        } else {
            self.parse_test()
        }
    }

    fn parse_classdef(&mut self, mut exprs: Vec<Expr>) -> Result<Stmt> {
        self.expect_kw("class")?;
        self.expect_ident()?;
        if self.eat(&TokenKind::LBracket) {
            self.skip_type_params(&mut exprs)?;
        }
        if self.eat(&TokenKind::LParen) {
            let (args, kws) = self.parse_arglist(&TokenKind::RParen)?;
            for arg in args {
                exprs.push(arg.expr);
            }
            exprs.extend(kws);
            self.expect(&TokenKind::RParen)?;
        }
        self.expect(&TokenKind::Colon)?;
        let body = self.parse_suite()?;
        Ok(Stmt::Compound {
            exprs,
            suites: vec![body],
        })
    }

    fn parse_if_stmt(&mut self) -> Result<Stmt> {
        self.expect_kw("if")?;
        let mut exprs = vec![self.parse_named_test()?];
        self.expect(&TokenKind::Colon)?;
        let mut suites = vec![self.parse_suite()?];
        loop {
            self.skip_newlines();
            if self.eat_kw("elif") {
                exprs.push(self.parse_named_test()?);
                self.expect(&TokenKind::Colon)?;
                suites.push(self.parse_suite()?);
            } else {
                break;
            }
        }
        self.skip_newlines();
        if self.eat_kw("else") {
            self.expect(&TokenKind::Colon)?;
            suites.push(self.parse_suite()?);
        }
        Ok(Stmt::Compound { exprs, suites })
    }

    fn parse_while_stmt(&mut self) -> Result<Stmt> {
        self.expect_kw("while")?;
        let exprs = vec![self.parse_named_test()?];
        self.expect(&TokenKind::Colon)?;
        let mut suites = vec![self.parse_suite()?];
        self.skip_newlines();
        if self.eat_kw("else") {
            self.expect(&TokenKind::Colon)?;
            suites.push(self.parse_suite()?);
        }
        Ok(Stmt::Compound { exprs, suites })
    }

    fn parse_for_stmt(&mut self, mut exprs: Vec<Expr>) -> Result<Stmt> {
        self.expect_kw("for")?;
        exprs.push(self.parse_exprlist()?);
        self.expect_kw("in")?;
        exprs.push(self.parse_testlist_star_expr()?);
        self.expect(&TokenKind::Colon)?;
        let mut suites = vec![self.parse_suite()?];
        self.skip_newlines();
        if self.eat_kw("else") {
            self.expect(&TokenKind::Colon)?;
            suites.push(self.parse_suite()?);
        }
        Ok(Stmt::Compound { exprs, suites })
    }

    fn parse_with_stmt(&mut self, mut exprs: Vec<Expr>) -> Result<Stmt> {
        self.expect_kw("with")?;
        if matches!(self.peek_kind(), TokenKind::LParen)
            && self.looks_like_parenthesized_with_items()
        {
            self.bump();
            self.parse_with_items(&mut exprs, true)?;
            self.expect(&TokenKind::RParen)?;
        } else {
            self.parse_with_items(&mut exprs, false)?;
        }
        self.expect(&TokenKind::Colon)?;
        let suite = self.parse_suite()?;
        Ok(Stmt::Compound {
            exprs,
            suites: vec![suite],
        })
    }

    fn looks_like_parenthesized_with_items(&self) -> bool {
        let mut depth = 0isize;
        let mut idx = 0usize;
        loop {
            match self.peek_kind_at(idx) {
                TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => depth += 1,
                TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => {
                    depth -= 1;
                    if depth == 0 {
                        return matches!(self.peek_kind_at(idx + 1), TokenKind::Colon);
                    }
                }
                TokenKind::Eof => return false,
                _ => {}
            }
            idx += 1;
        }
    }

    fn parse_with_items(&mut self, exprs: &mut Vec<Expr>, in_parens: bool) -> Result<()> {
        loop {
            if in_parens && matches!(self.peek_kind(), TokenKind::RParen) {
                break;
            }
            exprs.push(self.parse_named_test()?);
            if self.eat_kw("as") {
                exprs.push(self.parse_expr()?);
            }
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        Ok(())
    }

    fn parse_try_stmt(&mut self) -> Result<Stmt> {
        self.expect_kw("try")?;
        self.expect(&TokenKind::Colon)?;
        let mut exprs = Vec::new();
        let mut suites = vec![self.parse_suite()?];
        let mut had_except = false;
        loop {
            self.skip_newlines();
            if self.eat_kw("except") {
                had_except = true;
                let _ = self.eat(&TokenKind::Star);
                if !matches!(self.peek_kind(), TokenKind::Colon) {
                    exprs.push(self.parse_test()?);
                    if self.eat_kw("as") {
                        self.expect_ident()?;
                    }
                }
                self.expect(&TokenKind::Colon)?;
                suites.push(self.parse_suite()?);
            } else {
                break;
            }
        }
        self.skip_newlines();
        if had_except && self.eat_kw("else") {
            self.expect(&TokenKind::Colon)?;
            suites.push(self.parse_suite()?);
        }
        self.skip_newlines();
        if self.eat_kw("finally") {
            self.expect(&TokenKind::Colon)?;
            suites.push(self.parse_suite()?);
        } else if !had_except {
            bail!(
                "line {}: expected 'except' or 'finally' after 'try'",
                self.line()
            );
        }
        Ok(Stmt::Compound { exprs, suites })
    }

    fn parse_match_stmt(&mut self) -> Result<Stmt> {
        self.expect_kw("match")?;
        let mut exprs = vec![self.parse_testlist_star_expr()?];
        self.expect(&TokenKind::Colon)?;
        self.expect(&TokenKind::Newline)?;
        self.skip_newlines();
        self.expect(&TokenKind::Indent)?;
        let mut suites = Vec::new();
        loop {
            self.skip_newlines();
            if self.eat(&TokenKind::Dedent) {
                break;
            }
            self.expect_kw("case")?;
            let mut depth = 0isize;
            while !(depth == 0
                && (self.is_kw("if") || matches!(self.peek_kind(), TokenKind::Colon)))
            {
                match self.peek_kind() {
                    TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => depth += 1,
                    TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => depth -= 1,
                    TokenKind::Eof => {
                        bail!("line {}: unexpected EOF in case pattern", self.line())
                    }
                    _ => {}
                }
                self.bump();
            }
            if self.eat_kw("if") {
                exprs.push(self.parse_named_test()?);
            }
            self.expect(&TokenKind::Colon)?;
            suites.push(self.parse_suite()?);
        }
        Ok(Stmt::Compound { exprs, suites })
    }

    fn parse_testlist_star_expr(&mut self) -> Result<Expr> {
        let first = self.parse_star_or_named()?;
        if !matches!(self.peek_kind(), TokenKind::Comma) {
            return Ok(first);
        }
        let mut items = vec![first];
        while self.eat(&TokenKind::Comma) {
            if self.at_stmt_end()
                || matches!(
                    self.peek_kind(),
                    TokenKind::Colon
                        | TokenKind::Assign
                        | TokenKind::RParen
                        | TokenKind::RBracket
                        | TokenKind::RBrace
                )
            {
                break;
            }
            items.push(self.parse_star_or_named()?);
        }
        Ok(Expr::Group(items))
    }

    fn parse_star_or_named(&mut self) -> Result<Expr> {
        if self.eat(&TokenKind::Star) {
            self.parse_expr()
        } else {
            self.parse_named_test()
        }
    }

    fn parse_exprlist(&mut self) -> Result<Expr> {
        let _ = self.eat(&TokenKind::Star);
        let first = self.parse_expr()?;
        if !matches!(self.peek_kind(), TokenKind::Comma) {
            return Ok(first);
        }
        let mut items = vec![first];
        while self.eat(&TokenKind::Comma) {
            if self.is_kw("in") || self.at_stmt_end() {
                break;
            }
            let _ = self.eat(&TokenKind::Star);
            items.push(self.parse_expr()?);
        }
        Ok(Expr::Group(items))
    }

    fn parse_yield_expr(&mut self) -> Result<Expr> {
        self.expect_kw("yield")?;
        if self.eat_kw("from") {
            self.parse_test()
        } else if self.at_stmt_end()
            || matches!(
                self.peek_kind(),
                TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace
            )
        {
            Ok(Expr::OtherConstant)
        } else {
            self.parse_testlist_star_expr()
        }
    }

    fn parse_named_test(&mut self) -> Result<Expr> {
        let left = self.parse_test()?;
        if self.eat(&TokenKind::ColonEqual) {
            let right = self.parse_test()?;
            Ok(Expr::Group(vec![left, right]))
        } else {
            Ok(left)
        }
    }

    fn parse_test(&mut self) -> Result<Expr> {
        if self.is_kw("lambda") {
            return self.parse_lambdef();
        }
        let cond = self.parse_or_test()?;
        if self.eat_kw("if") {
            let guard = self.parse_or_test()?;
            self.expect_kw("else")?;
            let alt = self.parse_test()?;
            Ok(Expr::Group(vec![cond, guard, alt]))
        } else {
            Ok(cond)
        }
    }

    fn parse_lambdef(&mut self) -> Result<Expr> {
        self.expect_kw("lambda")?;
        let mut exprs = Vec::new();
        self.parse_parameters(&mut exprs, &TokenKind::Colon, false)?;
        self.expect(&TokenKind::Colon)?;
        exprs.push(self.parse_test()?);
        Ok(Expr::Group(exprs))
    }

    fn parse_or_test(&mut self) -> Result<Expr> {
        let first = self.parse_and_test()?;
        if !self.is_kw("or") {
            return Ok(first);
        }
        let mut items = vec![first];
        while self.eat_kw("or") {
            items.push(self.parse_and_test()?);
        }
        Ok(Expr::Group(items))
    }

    fn parse_and_test(&mut self) -> Result<Expr> {
        let first = self.parse_not_test()?;
        if !self.is_kw("and") {
            return Ok(first);
        }
        let mut items = vec![first];
        while self.eat_kw("and") {
            items.push(self.parse_not_test()?);
        }
        Ok(Expr::Group(items))
    }

    fn parse_not_test(&mut self) -> Result<Expr> {
        if self.eat_kw("not") {
            self.parse_not_test()
        } else {
            self.parse_comparison()
        }
    }

    fn parse_comparison(&mut self) -> Result<Expr> {
        let first = self.parse_expr()?;
        let mut items = vec![first];
        loop {
            if matches!(
                self.peek_kind(),
                TokenKind::Op(op) if matches!(op.as_str(), "<" | ">" | "==" | ">=" | "<=" | "!=")
            ) {
                self.bump();
                items.push(self.parse_expr()?);
            } else if self.eat_kw("in") {
                items.push(self.parse_expr()?);
            } else if self.is_kw("not") && self.is_kw_at(1, "in") {
                self.bump();
                self.bump();
                items.push(self.parse_expr()?);
            } else if self.eat_kw("is") {
                let _ = self.eat_kw("not");
                items.push(self.parse_expr()?);
            } else {
                break;
            }
        }
        if items.len() == 1 {
            Ok(items.pop().unwrap())
        } else {
            Ok(Expr::Group(items))
        }
    }

    fn parse_expr(&mut self) -> Result<Expr> {
        self.parse_binop(&["|"], Self::parse_xor_expr)
    }

    fn parse_xor_expr(&mut self) -> Result<Expr> {
        self.parse_binop(&["^"], Self::parse_and_expr)
    }

    fn parse_and_expr(&mut self) -> Result<Expr> {
        self.parse_binop(&["&"], Self::parse_shift_expr)
    }

    fn parse_shift_expr(&mut self) -> Result<Expr> {
        self.parse_binop(&["<<", ">>"], Self::parse_arith_expr)
    }

    fn parse_arith_expr(&mut self) -> Result<Expr> {
        self.parse_binop(&["+", "-"], Self::parse_term)
    }

    fn parse_term(&mut self) -> Result<Expr> {
        let mut items = vec![self.parse_factor()?];
        loop {
            let matched = matches!(self.peek_kind(), TokenKind::Star | TokenKind::At)
                || matches!(self.peek_kind(), TokenKind::Op(op) if matches!(op.as_str(), "/" | "%" | "//"));
            if matched {
                self.bump();
                items.push(self.parse_factor()?);
            } else {
                break;
            }
        }
        if items.len() == 1 {
            Ok(items.pop().unwrap())
        } else {
            Ok(Expr::Group(items))
        }
    }

    fn parse_binop(&mut self, ops: &[&str], next: fn(&mut Self) -> Result<Expr>) -> Result<Expr> {
        let mut items = vec![next(self)?];
        while matches!(self.peek_kind(), TokenKind::Op(op) if ops.contains(&op.as_str())) {
            self.bump();
            items.push(next(self)?);
        }
        if items.len() == 1 {
            Ok(items.pop().unwrap())
        } else {
            Ok(Expr::Group(items))
        }
    }

    fn parse_factor(&mut self) -> Result<Expr> {
        if matches!(self.peek_kind(), TokenKind::Op(op) if matches!(op.as_str(), "+" | "-" | "~")) {
            self.bump();
            self.parse_factor()
        } else {
            self.parse_power()
        }
    }

    fn parse_power(&mut self) -> Result<Expr> {
        let left = self.parse_await_expr()?;
        if self.eat(&TokenKind::DoubleStar) {
            let right = self.parse_factor()?;
            Ok(Expr::Group(vec![left, right]))
        } else {
            Ok(left)
        }
    }

    fn parse_await_expr(&mut self) -> Result<Expr> {
        let awaited = self.eat_kw("await");
        let atom_line = self.line();
        let mut expr = self.parse_atom()?;
        loop {
            match self.peek_kind() {
                TokenKind::LParen => {
                    let call_line = expr.line(atom_line);
                    self.bump();
                    let (args, keywords) = self.parse_arglist(&TokenKind::RParen)?;
                    self.expect(&TokenKind::RParen)?;
                    expr = Expr::Call {
                        line: call_line,
                        func: Box::new(expr),
                        args,
                        keywords,
                    };
                }
                TokenKind::LBracket => {
                    self.bump();
                    let subs = self.parse_subscriptlist()?;
                    self.expect(&TokenKind::RBracket)?;
                    let mut group = vec![expr];
                    group.extend(subs);
                    expr = Expr::Group(group);
                }
                TokenKind::Dot => {
                    let attr_line = expr.line(atom_line);
                    self.bump();
                    let attr = self.expect_ident()?;
                    expr = Expr::Attribute {
                        line: attr_line,
                        value: Box::new(expr),
                        attr,
                    };
                }
                _ => break,
            }
        }
        let _ = awaited;
        Ok(expr)
    }

    fn parse_subscriptlist(&mut self) -> Result<Vec<Expr>> {
        let mut items = Vec::new();
        while !matches!(self.peek_kind(), TokenKind::RBracket) {
            items.extend(self.parse_subscript()?);
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        Ok(items)
    }

    fn parse_subscript(&mut self) -> Result<Vec<Expr>> {
        let mut exprs = Vec::new();
        if self.eat(&TokenKind::Colon) {
            if !matches!(
                self.peek_kind(),
                TokenKind::Colon | TokenKind::Comma | TokenKind::RBracket
            ) {
                exprs.push(self.parse_test()?);
            }
            if self.eat(&TokenKind::Colon)
                && !matches!(self.peek_kind(), TokenKind::Comma | TokenKind::RBracket)
            {
                exprs.push(self.parse_test()?);
            }
            return Ok(exprs);
        }
        if self.eat(&TokenKind::Star) {
            exprs.push(self.parse_expr()?);
            return Ok(exprs);
        }
        exprs.push(self.parse_named_test()?);
        if self.eat(&TokenKind::Colon) {
            if !matches!(
                self.peek_kind(),
                TokenKind::Colon | TokenKind::Comma | TokenKind::RBracket
            ) {
                exprs.push(self.parse_test()?);
            }
            if self.eat(&TokenKind::Colon)
                && !matches!(self.peek_kind(), TokenKind::Comma | TokenKind::RBracket)
            {
                exprs.push(self.parse_test()?);
            }
        }
        Ok(exprs)
    }

    fn parse_arglist(&mut self, end: &TokenKind) -> Result<(Vec<CallArg>, Vec<Expr>)> {
        let mut args = Vec::new();
        let mut keywords = Vec::new();
        while self.peek_kind() != end {
            if self.eat(&TokenKind::DoubleStar) {
                keywords.push(self.parse_test()?);
            } else if self.eat(&TokenKind::Star) {
                args.push(CallArg {
                    starred: true,
                    expr: self.parse_expr()?,
                });
            } else if matches!(self.peek_kind(), TokenKind::Name(s) if !KEYWORDS.contains(&s.as_str()))
                && matches!(self.peek_kind_at(1), TokenKind::Assign)
            {
                self.bump();
                self.bump();
                keywords.push(self.parse_test()?);
            } else {
                let mut expr = self.parse_named_test()?;
                if self.is_kw("for") || (self.is_kw("async") && self.is_kw_at(1, "for")) {
                    let mut comp = vec![expr];
                    self.parse_comp_for(&mut comp)?;
                    expr = Expr::Group(comp);
                }
                args.push(CallArg {
                    starred: false,
                    expr,
                });
            }
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        Ok((args, keywords))
    }

    fn parse_comp_for(&mut self, out: &mut Vec<Expr>) -> Result<()> {
        loop {
            let _ = self.eat_kw("async");
            if self.eat_kw("for") {
                out.push(self.parse_exprlist()?);
                self.expect_kw("in")?;
                out.push(self.parse_or_test()?);
            } else if self.eat_kw("if") {
                out.push(self.parse_not_lambda_or_nocond()?);
            } else {
                break;
            }
        }
        Ok(())
    }

    fn parse_not_lambda_or_nocond(&mut self) -> Result<Expr> {
        if self.is_kw("lambda") {
            self.parse_lambdef()
        } else {
            self.parse_or_test()
        }
    }

    fn parse_atom(&mut self) -> Result<Expr> {
        match self.peek_kind().clone() {
            TokenKind::LParen => {
                self.bump();
                if self.eat(&TokenKind::RParen) {
                    return Ok(Expr::OtherConstant);
                }
                if self.is_kw("yield") {
                    let y = self.parse_yield_expr()?;
                    self.expect(&TokenKind::RParen)?;
                    return Ok(y);
                }
                let first = self.parse_star_or_named()?;
                if self.is_kw("for") || (self.is_kw("async") && self.is_kw_at(1, "for")) {
                    let mut items = vec![first];
                    self.parse_comp_for(&mut items)?;
                    self.expect(&TokenKind::RParen)?;
                    return Ok(Expr::Group(items));
                }
                if !self.eat(&TokenKind::Comma) {
                    self.expect(&TokenKind::RParen)?;
                    return Ok(first);
                }
                let mut items = vec![first];
                while !matches!(self.peek_kind(), TokenKind::RParen) {
                    items.push(self.parse_star_or_named()?);
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                self.expect(&TokenKind::RParen)?;
                Ok(Expr::Group(items))
            }
            TokenKind::LBracket => {
                self.bump();
                if self.eat(&TokenKind::RBracket) {
                    return Ok(Expr::OtherConstant);
                }
                let first = self.parse_star_or_named()?;
                let mut items = vec![first];
                if self.is_kw("for") || (self.is_kw("async") && self.is_kw_at(1, "for")) {
                    self.parse_comp_for(&mut items)?;
                } else if self.eat(&TokenKind::Comma) {
                    while !matches!(self.peek_kind(), TokenKind::RBracket) {
                        items.push(self.parse_star_or_named()?);
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                }
                self.expect(&TokenKind::RBracket)?;
                Ok(Expr::Group(items))
            }
            TokenKind::LBrace => {
                self.bump();
                if self.eat(&TokenKind::RBrace) {
                    return Ok(Expr::OtherConstant);
                }
                let mut items = Vec::new();
                self.parse_dict_or_set_entry(&mut items)?;
                if self.is_kw("for") || (self.is_kw("async") && self.is_kw_at(1, "for")) {
                    self.parse_comp_for(&mut items)?;
                } else if self.eat(&TokenKind::Comma) {
                    while !matches!(self.peek_kind(), TokenKind::RBrace) {
                        self.parse_dict_or_set_entry(&mut items)?;
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                }
                self.expect(&TokenKind::RBrace)?;
                Ok(Expr::Group(items))
            }
            TokenKind::String { .. } => self.parse_string_concat(),
            TokenKind::Number | TokenKind::Ellipsis => {
                self.bump();
                Ok(Expr::OtherConstant)
            }
            TokenKind::Name(name) => {
                if matches!(name.as_str(), "True" | "False" | "None") {
                    self.bump();
                    Ok(Expr::OtherConstant)
                } else if !KEYWORDS.contains(&name.as_str()) {
                    self.bump();
                    Ok(Expr::Name(name))
                } else {
                    bail!(
                        "line {}: unexpected keyword '{name}' in expression",
                        self.line()
                    );
                }
            }
            other => bail!(
                "line {}: unexpected token {other:?} in expression",
                self.line()
            ),
        }
    }

    fn parse_dict_or_set_entry(&mut self, items: &mut Vec<Expr>) -> Result<()> {
        if self.eat(&TokenKind::DoubleStar) || self.eat(&TokenKind::Star) {
            items.push(self.parse_expr()?);
        } else {
            items.push(self.parse_named_test()?);
            if self.eat(&TokenKind::Colon) {
                items.push(self.parse_test()?);
            }
        }
        Ok(())
    }

    fn parse_string_concat(&mut self) -> Result<Expr> {
        let mut combined = String::new();
        let mut any_bytes = false;
        let mut any_text = false;
        let mut any_fstring = false;
        let mut embedded = Vec::new();
        let line = self.line();

        while let TokenKind::String {
            value,
            is_bytes,
            is_fstring,
            exprs,
        } = self.peek_kind().clone()
        {
            self.bump();
            if is_bytes {
                any_bytes = true;
            } else {
                any_text = true;
            }
            if is_fstring {
                any_fstring = true;
            }
            combined.push_str(&value);
            for (expr_line, raw) in exprs {
                let offset_line = expr_line + self.line_offset;
                embedded.push(parse_embedded_expr(&raw, offset_line)?);
            }
        }
        if any_bytes && any_text {
            bail!("line {line}: cannot mix bytes and nonbytes literals");
        }
        if any_fstring {
            if embedded.is_empty() {
                Ok(Expr::OtherConstant)
            } else {
                Ok(Expr::Group(embedded))
            }
        } else if any_bytes {
            Ok(Expr::OtherConstant)
        } else {
            Ok(Expr::StrLiteral(combined))
        }
    }
}
