use super::types::{
    Arithmetic, Attribute, ClassPattern, ComparisonOp, Expr, FromClause, Function, InList, Kind,
    Method, Pattern, Query, QueryParseError, QueryStatement, SelectClause, SelectItem, SelectKind,
    Source, MAX_MULTI_CLASS_FROM_LIST_SIZE,
};
use regex::Regex;

/// Sub-selects, brackets and operators inside one another, so that a hostile
/// query cannot overflow the stack.
const MAX_DEPTH: usize = 64;

/// Words that cannot name a field or an alias.
const RESERVED: [&str; 11] = [
    "SELECT", "FROM", "WHERE", "UNION", "AND", "OR", "NOT", "LIKE", "IN", "IS", "AS",
];

/// One `SELECT`, which `UNION` and anything after it may not follow.
pub fn parse_query(input: &str) -> Result<Query, QueryParseError> {
    let mut parser = Parser::new(input);
    let query = parser.query()?;
    parser.end()?;
    Ok(query)
}

/// A whole statement: one `SELECT`, or several joined by `UNION`.
pub fn parse_query_statement(input: &str) -> Result<QueryStatement, QueryParseError> {
    let mut parser = Parser::new(input);
    let mut queries = vec![parser.query()?];
    while parser.consume_keyword("UNION") {
        // MAT writes the queries after the first in brackets.
        let bracketed = parser.consume_char('(');
        queries.push(parser.query()?);
        if bracketed {
            parser.expect_char(')')?;
        }
    }
    parser.end()?;
    Ok(if queries.len() == 1 {
        QueryStatement::Single(queries.remove(0))
    } else {
        QueryStatement::Union(queries)
    })
}

struct Parser<'a> {
    input: &'a str,
    pos: usize,
    depth: usize,
}

impl<'a> Parser<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            input,
            pos: 0,
            depth: 0,
        }
    }

    fn end(&mut self) -> Result<(), QueryParseError> {
        self.skip_ws();
        if self.pos < self.input.len() {
            return Err(self.error("expected end of query"));
        }
        Ok(())
    }

    fn deeper(&mut self) -> Result<(), QueryParseError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(self.error("the query is nested too deeply"));
        }
        Ok(())
    }

    fn query(&mut self) -> Result<Query, QueryParseError> {
        self.deeper()?;
        self.expect_keyword("SELECT")?;
        let select = self.select_clause()?;
        self.expect_keyword("FROM")?;
        let from = self.source_clause()?;
        let filter = if self.consume_keyword("WHERE") {
            Some(self.expr()?)
        } else {
            None
        };
        let limit = if self.consume_keyword("LIMIT") {
            let at = self.pos;
            match self.primary()? {
                Expr::Int(limit) => usize::try_from(limit).ok(),
                _ => {
                    self.pos = at;
                    return Err(self.error("expected integer"));
                }
            }
        } else {
            None
        };
        self.depth -= 1;
        Ok(Query {
            select,
            from,
            filter,
            limit,
        })
    }

    fn select_clause(&mut self) -> Result<SelectClause, QueryParseError> {
        let retained_set = self.consume_keyword("AS");
        if retained_set {
            self.expect_keyword("RETAINED")?;
            self.expect_keyword("SET")?;
        }
        let distinct = self.consume_keyword("DISTINCT");
        let kind = if self.consume_char('*') {
            SelectKind::All
        } else if self.consume_keyword("OBJECTS") {
            SelectKind::Objects(self.expr()?)
        } else {
            let mut items = vec![self.select_item()?];
            while self.consume_char(',') {
                items.push(self.select_item()?);
            }
            SelectKind::Items(items)
        };
        if retained_set && matches!(kind, SelectKind::Items(_)) {
            return Err(self.error("AS RETAINED SET takes * or OBJECTS"));
        }
        Ok(SelectClause {
            retained_set,
            distinct,
            kind,
        })
    }

    fn select_item(&mut self) -> Result<SelectItem, QueryParseError> {
        self.skip_ws();
        let start = self.pos;
        let expr = self.expr()?;
        let mut name = self.input[start..self.pos].trim_end().to_string();
        if self.consume_keyword("AS") {
            self.skip_ws();
            name = match self.peek_char() {
                Some('"' | '\'') => self.quoted()?,
                _ => self.identifier()?,
            };
        }
        Ok(SelectItem { expr, name })
    }

    fn source_clause(&mut self) -> Result<FromClause, QueryParseError> {
        let instanceof = self.consume_keyword("INSTANCEOF");
        let source = if instanceof {
            self.classes()?
        } else if self.consume_keyword("OBJECTS") {
            self.skip_ws();
            match self.subquery()? {
                Some(query) => Source::Query(query),
                None => self.objects()?,
            }
        } else if let Some(query) = self.subquery()? {
            Source::Query(query)
        } else {
            self.skip_ws();
            if matches!(self.peek_char(), Some(c) if c.is_ascii_digit()) || self.at_call() {
                self.objects()?
            } else {
                self.classes()?
            }
        };
        let alias = self.alias();
        Ok(FromClause {
            source,
            instanceof,
            alias,
        })
    }

    /// `(SELECT ...)`, or nothing consumed.
    fn subquery(&mut self) -> Result<Option<Box<Query>>, QueryParseError> {
        let start = self.pos;
        if self.consume_char('(') {
            let inside = self.pos;
            if self.consume_keyword("SELECT") {
                self.pos = inside;
                let query = self.query()?;
                self.expect_char(')')?;
                return Ok(Some(Box::new(query)));
            }
        }
        self.pos = start;
        Ok(None)
    }

    fn objects(&mut self) -> Result<Source, QueryParseError> {
        let mut objects = vec![self.expr()?];
        while self.consume_char(',') {
            objects.push(self.expr()?);
        }
        Ok(Source::Objects(objects))
    }

    fn classes(&mut self) -> Result<Source, QueryParseError> {
        let mut patterns = vec![self.class_pattern()?];
        while self.consume_char(',') {
            patterns.push(self.class_pattern()?);
            if patterns.len() > MAX_MULTI_CLASS_FROM_LIST_SIZE {
                return Err(self.error(format!(
                    "multi-class FROM list exceeds limit of {MAX_MULTI_CLASS_FROM_LIST_SIZE} class patterns"
                )));
            }
        }
        Ok(Source::Classes(patterns))
    }

    /// A quoted pattern, or a class name as it is, with any `[]`.
    fn class_pattern(&mut self) -> Result<ClassPattern, QueryParseError> {
        self.skip_ws();
        if matches!(self.peek_char(), Some('"' | '\'')) {
            let name = self.quoted()?;
            if name.is_empty() {
                return Err(self.error("expected a class name"));
            }
            return match self.pattern(&name, &class_regex(&name)) {
                Ok(pattern) => Ok(ClassPattern::Regex(pattern)),
                // `*List`, which MAT refuses.
                Err(_) if name.contains('*') => Ok(ClassPattern::Glob(name)),
                Err(error) => Err(error),
            };
        }
        let mut name = self.identifier()?;
        while self.consume_char('.') {
            name.push('.');
            name.push_str(&self.identifier()?);
        }
        while self.consume_char('[') {
            self.expect_char(']')?;
            name.push_str("[]");
        }
        Ok(ClassPattern::Exact(name))
    }

    fn alias(&mut self) -> Option<String> {
        let start = self.pos;
        match self.identifier() {
            Ok(word) if !reserved(&word) && !word.eq_ignore_ascii_case("LIMIT") => Some(word),
            _ => {
                self.pos = start;
                None
            }
        }
    }

    /// Whether a function call comes next, which no class name does.
    fn at_call(&mut self) -> bool {
        let start = self.pos;
        let call = self.identifier().is_ok() && self.consume_char('(');
        self.pos = start;
        call
    }

    fn expr(&mut self) -> Result<Expr, QueryParseError> {
        self.deeper()?;
        let mut left = self.conjunction()?;
        while self.consume_keyword("OR") {
            left = Expr::Or(Box::new(left), Box::new(self.conjunction()?));
        }
        self.depth -= 1;
        Ok(left)
    }

    fn conjunction(&mut self) -> Result<Expr, QueryParseError> {
        let mut left = self.equality()?;
        while self.consume_keyword("AND") {
            left = Expr::And(Box::new(left), Box::new(self.equality()?));
        }
        Ok(left)
    }

    fn equality(&mut self) -> Result<Expr, QueryParseError> {
        let mut left = self.relation()?;
        loop {
            let op = if self.consume_token("!=") {
                ComparisonOp::Ne
            } else if self.consume_token("=") {
                ComparisonOp::Eq
            } else {
                return Ok(left);
            };
            left = Expr::Compare(Box::new(left), op, Box::new(self.relation()?));
        }
    }

    fn relation(&mut self) -> Result<Expr, QueryParseError> {
        let left = Box::new(self.sum()?);
        for (token, op) in [
            (">=", ComparisonOp::Ge),
            ("<=", ComparisonOp::Le),
            (">", ComparisonOp::Gt),
            ("<", ComparisonOp::Lt),
        ] {
            if self.consume_token(token) {
                return Ok(Expr::Compare(left, op, Box::new(self.sum()?)));
            }
        }
        if self.consume_token("=~") {
            let text = self.string("=~ requires a quoted regex pattern")?;
            let pattern = self.pattern(&text, &text)?;
            return Ok(Expr::Matches(left, pattern, false));
        }
        if self.consume_keyword("IS") {
            let not = self.consume_keyword("NOT");
            self.expect_keyword("NULL")?;
            return Ok(Expr::IsNull(left, not));
        }
        let not = self.consume_keyword("NOT");
        if self.consume_keyword("LIKE") {
            let text = self.string("LIKE requires a quoted regex pattern")?;
            let pattern = self.pattern(&text, &format!("^(?:{text})$"))?;
            return Ok(Expr::Matches(left, pattern, not));
        }
        if self.consume_keyword("IN") {
            let list = match self.subquery()? {
                Some(query) => InList::Query(query),
                None => {
                    self.expect_char('(')?;
                    let mut values = vec![self.expr()?];
                    while self.consume_char(',') {
                        values.push(self.expr()?);
                    }
                    self.expect_char(')')?;
                    InList::Values(values)
                }
            };
            return Ok(Expr::In(left, list, not));
        }
        if not {
            return Err(self.error("expected LIKE or IN after NOT"));
        }
        if self.consume_keyword("IMPLEMENTS") {
            return Ok(Expr::Implements(left, self.kind()?));
        }
        if self.consume_keyword("INSTANCEOF") {
            return Ok(Expr::InstanceOf(left, self.class_pattern()?));
        }
        if self.consume_keyword("CONTAINS") {
            let text = self.string("CONTAINS requires a quoted string")?;
            return Ok(Expr::Contains(left, text));
        }
        Ok(*left)
    }

    /// One of MAT's names for a sort of object, with or without its package.
    fn kind(&mut self) -> Result<Kind, QueryParseError> {
        let at = self.pos;
        let mut name = self.identifier()?;
        while self.consume_char('.') {
            name = format!("{name}.{}", self.identifier()?);
        }
        let short = name
            .strip_prefix("org.eclipse.mat.snapshot.model.")
            .unwrap_or(&name);
        Ok(match short {
            "IObject" => Kind::Object,
            "IClass" => Kind::Class,
            "IInstance" => Kind::Instance,
            "IClassLoader" => Kind::ClassLoader,
            "IArray" => Kind::Array,
            "IObjectArray" => Kind::ObjectArray,
            "IPrimitiveArray" => Kind::PrimitiveArray,
            _ => {
                self.pos = at;
                return Err(self.error(format!(
                    "implements takes IObject, IClass, IInstance, IClassLoader, IArray, \
                     IObjectArray or IPrimitiveArray, not '{name}' (use instanceof for a class)"
                )));
            }
        })
    }

    fn sum(&mut self) -> Result<Expr, QueryParseError> {
        let mut left = self.product()?;
        loop {
            let op = if self.consume_char('+') {
                Arithmetic::Add
            } else if self.consume_char('-') {
                Arithmetic::Subtract
            } else {
                return Ok(left);
            };
            left = Expr::Arithmetic(Box::new(left), op, Box::new(self.product()?));
        }
    }

    fn product(&mut self) -> Result<Expr, QueryParseError> {
        let mut left = self.unary()?;
        loop {
            let op = if self.consume_char('*') {
                Arithmetic::Multiply
            } else if self.consume_char('/') {
                Arithmetic::Divide
            } else {
                return Ok(left);
            };
            left = Expr::Arithmetic(Box::new(left), op, Box::new(self.unary()?));
        }
    }

    fn unary(&mut self) -> Result<Expr, QueryParseError> {
        if self.consume_char('-') {
            self.deeper()?;
            let value = self.unary()?;
            self.depth -= 1;
            return Ok(Expr::Negate(Box::new(value)));
        }
        self.postfix()
    }

    /// A value with any `.field`, `.@attribute`, `[i]` and `[a:b]` after it.
    fn postfix(&mut self) -> Result<Expr, QueryParseError> {
        let mut value = self.primary()?;
        let mut steps = 0;
        loop {
            if self.consume_char('.') {
                if self.consume_char('@') {
                    value = self.attribute(value)?;
                } else {
                    let name = self.identifier()?;
                    value = if self.consume_char('(') {
                        self.method(value, &name)?
                    } else {
                        Expr::Field(Box::new(value), name)
                    };
                }
            } else if self.consume_char('[') {
                let from = Box::new(self.expr()?);
                value = if self.consume_char(':') {
                    let to = Box::new(self.expr()?);
                    Expr::Slice(Box::new(value), from, to)
                } else {
                    Expr::Index(Box::new(value), from)
                };
                self.expect_char(']')?;
            } else {
                return Ok(value);
            }
            steps += 1;
            if steps > MAX_DEPTH {
                return Err(self.error("the query is nested too deeply"));
            }
        }
    }

    /// The rest of `of.name(...)`, after the `(`.
    fn method(&mut self, of: Expr, name: &str) -> Result<Expr, QueryParseError> {
        let method = match name {
            "get" => Method::Get(self.expr()?),
            "getValueAt" => Method::ValueAt(self.expr()?),
            "hasSuperClass" => Method::HasSuperClass,
            "isArrayType" => Method::IsArrayType,
            _ => return Err(self.error(format!("method '{name}()' is not supported"))),
        };
        self.expect_char(')')?;
        Ok(Expr::Method(Box::new(of), Box::new(method)))
    }

    fn attribute(&mut self, of: Expr) -> Result<Expr, QueryParseError> {
        let name = self.identifier()?;
        let attribute = match name.as_str() {
            "objectId" => Attribute::ObjectId,
            "className" => Attribute::ClassName,
            "shallowSize" | "usedHeapSize" => Attribute::ShallowSize,
            "retainedSize" | "retainedHeapSize" => Attribute::RetainedSize,
            "objectAddress" => Attribute::ObjectAddress,
            "toString" => Attribute::ToString,
            "gcRootPath" => Attribute::GcRootPath,
            "length" => Attribute::Length,
            "name" => Attribute::Name,
            "clazz" => Attribute::Clazz,
            "technicalName" => Attribute::TechnicalName,
            "classSpecificName" => Attribute::ClassSpecificName,
            "displayName" => Attribute::DisplayName,
            "outboundReferences" => Attribute::OutboundReferences,
            "object" => Attribute::Object,
            "valueArray" => Attribute::ValueArray,
            "referenceArray" => Attribute::ReferenceArray,
            "classLoaderId" => Attribute::ClassLoaderId,
            "definedClasses" => Attribute::DefinedClasses,
            _ => return Err(self.error(format!("invalid built-in field '@{name}'"))),
        };
        Ok(Expr::Attribute(Box::new(of), attribute))
    }

    fn primary(&mut self) -> Result<Expr, QueryParseError> {
        self.skip_ws();
        match self.peek_char() {
            Some('"') => return Ok(Expr::Str(self.quoted()?)),
            Some('\'') => {
                let text = self.quoted()?;
                let mut chars = text.chars();
                return Ok(match (chars.next(), chars.next()) {
                    (Some(only), None) => Expr::Char(only),
                    _ => Expr::Str(text),
                });
            }
            Some(c) if c.is_ascii_digit() => return self.number(),
            _ => {}
        }
        if self.consume_char('@') {
            return self.attribute(Expr::This);
        }
        if self.consume_char('(') {
            let inner = self.expr()?;
            self.expect_char(')')?;
            return Ok(inner);
        }
        let start = self.pos;
        let word = self.identifier()?;
        for (literal, value) in [
            ("null", Expr::Null),
            ("true", Expr::Bool(true)),
            ("false", Expr::Bool(false)),
        ] {
            if word.eq_ignore_ascii_case(literal) {
                return Ok(value);
            }
        }
        if reserved(&word) {
            self.pos = start;
            return Err(self.error("expected a value"));
        }
        if !self.consume_char('(') {
            return Ok(Expr::Name(word));
        }
        let function = match word.as_str() {
            "toString" => Function::ToString,
            "toHex" => Function::ToHex,
            "classof" => Function::ClassOf,
            "outbounds" => Function::Outbounds,
            "inbounds" => Function::Inbounds,
            "dominators" => Function::Dominators,
            "dominatorof" => Function::DominatorOf,
            "eval" => Function::Eval,
            _ => return Err(self.error(format!("function '{word}()' is not supported"))),
        };
        let argument = self.expr()?;
        self.expect_char(')')?;
        Ok(Expr::Call(function, Box::new(argument)))
    }

    /// An int, a long (`5L`), a float (`1.5`, `2e3`, `1f`) or `0x...`.
    fn number(&mut self) -> Result<Expr, QueryParseError> {
        let rest = &self.input[self.pos..];
        if rest.starts_with("0x") || rest.starts_with("0X") {
            self.pos += 2;
            let digits = self.take_while(|c| c.is_ascii_hexdigit());
            return u64::from_str_radix(digits, 16)
                .map(Expr::Address)
                .map_err(|_| self.error("invalid hexadecimal literal"));
        }
        let start = self.pos;
        self.take_while(|c| c.is_ascii_digit());
        let mut float = false;
        let mut after = self.input[self.pos..].chars();
        if after.next() == Some('.') && after.next().is_some_and(|c| c.is_ascii_digit()) {
            self.pos += 1;
            self.take_while(|c| c.is_ascii_digit());
            float = true;
        }
        if matches!(self.peek_char(), Some('e' | 'E')) {
            self.pos += 1;
            if matches!(self.peek_char(), Some('+' | '-')) {
                self.pos += 1;
            }
            self.take_while(|c| c.is_ascii_digit());
            float = true;
        }
        let raw = &self.input[start..self.pos];
        match self.peek_char() {
            Some('f' | 'F' | 'd' | 'D') => {
                self.pos += 1;
                float = true;
            }
            Some('l' | 'L') if !float => self.pos += 1,
            _ => {}
        }
        let value = if float {
            raw.parse().ok().map(Expr::Float)
        } else {
            raw.parse().ok().map(Expr::Int)
        };
        value.ok_or_else(|| self.error(format!("invalid number '{raw}'")))
    }

    fn string(&mut self, expected: &str) -> Result<String, QueryParseError> {
        self.skip_ws();
        if !matches!(self.peek_char(), Some('"' | '\'')) {
            return Err(self.error(expected));
        }
        self.quoted()
    }

    fn pattern(&self, text: &str, regex: &str) -> Result<Pattern, QueryParseError> {
        Regex::new(regex)
            .map(Pattern)
            .map_err(|err| self.error(format!("invalid regex pattern '{text}': {err}")))
    }

    /// A string. `\\` stands for `\` and `\"` for a quote; any other backslash
    /// stays, as a pattern needs it.
    fn quoted(&mut self) -> Result<String, QueryParseError> {
        self.skip_ws();
        let Some(delimiter @ ('"' | '\'')) = self.peek_char() else {
            return Err(self.error("expected quoted string"));
        };
        self.pos += 1;
        let mut value = String::new();
        let mut chars = self.input[self.pos..].char_indices().peekable();
        while let Some((at, c)) = chars.next() {
            if c == delimiter {
                self.pos += at + 1;
                return Ok(value);
            }
            if c != '\\' {
                value.push(c);
                continue;
            }
            match chars.peek() {
                Some(&(_, next @ ('\\' | '"' | '\''))) => {
                    value.push(next);
                    chars.next();
                }
                _ => value.push(c),
            }
        }
        Err(self.error("unterminated quoted string"))
    }

    fn identifier(&mut self) -> Result<String, QueryParseError> {
        self.skip_ws();
        if matches!(self.peek_char(), Some(c) if c.is_ascii_digit()) {
            return Err(self.error("expected identifier"));
        }
        let word = self.take_while(in_word);
        if word.is_empty() {
            return Err(self.error("expected identifier"));
        }
        Ok(word.to_string())
    }

    fn take_while(&mut self, wanted: impl Fn(char) -> bool) -> &'a str {
        let rest = &self.input[self.pos..];
        let length = rest.find(|c| !wanted(c)).unwrap_or(rest.len());
        self.pos += length;
        &rest[..length]
    }

    fn expect_keyword(&mut self, keyword: &str) -> Result<(), QueryParseError> {
        if self.consume_keyword(keyword) {
            Ok(())
        } else {
            Err(self.error(format!("expected keyword '{keyword}'")))
        }
    }

    fn consume_keyword(&mut self, keyword: &str) -> bool {
        self.skip_ws();
        let rest = &self.input[self.pos..];
        // None when the input is shorter, or the length ends inside a character.
        let Some(candidate) = rest.get(..keyword.len()) else {
            return false;
        };
        if !candidate.eq_ignore_ascii_case(keyword) {
            return false;
        }
        if rest[keyword.len()..].chars().next().is_some_and(in_word) {
            return false;
        }
        self.pos += keyword.len();
        true
    }

    fn consume_token(&mut self, token: &str) -> bool {
        self.skip_ws();
        if self.input[self.pos..].starts_with(token) {
            self.pos += token.len();
            true
        } else {
            false
        }
    }

    fn consume_char(&mut self, expected: char) -> bool {
        self.skip_ws();
        if self.peek_char() == Some(expected) {
            self.pos += expected.len_utf8();
            true
        } else {
            false
        }
    }

    fn expect_char(&mut self, expected: char) -> Result<(), QueryParseError> {
        if self.consume_char(expected) {
            Ok(())
        } else {
            Err(self.error(format!("expected '{expected}'")))
        }
    }

    fn skip_ws(&mut self) {
        self.take_while(char::is_whitespace);
    }

    fn peek_char(&self) -> Option<char> {
        self.input[self.pos..].chars().next()
    }

    fn error(&self, message: impl Into<String>) -> QueryParseError {
        QueryParseError::new(format!("{} at byte {}", message.into(), self.pos))
    }
}

/// A quoted class name as a regular expression for a whole name. As MAT reads
/// it, `[]` stands for itself, and so does a `$` that is not at the end: both
/// are parts of class names.
fn class_regex(name: &str) -> String {
    let mut regex = String::from("^(?:");
    let mut chars = name.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                regex.push(c);
                regex.extend(chars.next());
            }
            '$' if chars.peek().is_some() => regex.push_str("\\$"),
            '[' if chars.next_if_eq(&']').is_some() => regex.push_str("\\[\\]"),
            _ => regex.push(c),
        }
    }
    regex.push_str(")$");
    regex
}

fn in_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

fn reserved(word: &str) -> bool {
    RESERVED.iter().any(|kept| word.eq_ignore_ascii_case(kept))
}
