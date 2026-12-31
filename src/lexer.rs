#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    // Mode HTML
    RawHtml(String),

    // Literal & Identifier
    Variable(String),   // $nama (disimpan tanpa tanda $)
    Identifier(String), // nama fungsi, konstanta, dll.
    StringLit(String),           // "teks" atau 'teks'
    InterpolatedString(String), // "..." dengan interpolasi $var / ${expr}
    IntLit(i64),        // 42
    FloatLit(f64),      // 3.14

    // Keyword inti PHP-flavored
    Echo,
    If,
    Else,
    ElseIf,
    While,
    For,
    ForEach,
    Do,
    Switch,
    Default,
    Break,
    Continue,
    Unset,
    Const,
    Global,
    As,
    Function,
    Fn,
    Return,
    Match,
    True,
    False,
    Null,
    Include,
    IncludeOnce,
    Require,
    RequireOnce,
    Die,
    Class,
    Extends,
    New,
    Public,
    Private,
    Protected,
    Static,
    Abstract,
    Final,
    Readonly,
    Declare,
    Clone,
    IntType,
    FloatType,
    StringType,
    BoolType,
    ArrayType,
    ObjectType,
    CallableType,
    MixedType,
    VoidType,
    NeverType,
    SelfType,
    #[allow(dead_code)]
    QuestionMark,
    ThinArrow,    // ->
    NullsafeArrow, // ?->
    DoubleColon,  // ::
    Backslash,    // \
    AttributeStart, // #[
    Interface,
    Implements,
    Trait,
    Use,
    Namespace,
    Enum,
    Case,
    Try,
    Catch,
    Finally,
    Throw,
    Pipe, // | (untuk union catch)
    Isset,
    Empty,
    // Phase 1 operators
    At,           // @
    NullCoalesce, // ??
    NullCoalesceAssign, // ??=
    Ternary,      // ?
    Elvis,        // ?:
    Spaceship,    // <=>
    Power,        // **
    PlusEqual,    // +=
    MinusEqual,   // -=
    MulEqual,     // *=
    DivEqual,     // /=
    ModEqual,     // %=
    DotEqual,     // .=
    Increment,    // ++
    Decrement,    // --
    Instanceof,   // instanceof
    Ellipsis,     // ...

    // Operator & Simbol
    Assign,       // =
    Arrow,        // =>
    Plus,         // +
    Minus,        // -
    Star,         // *
    Slash,        // /
    Percent,      // %
    Dot,          // . (concatenation ala PHP)
    Eq,           // ==
    StrictEq,     // ===
    NotEq,        // !=
    StrictNotEq,  // !==
    Lt,           // <
    Gt,           // >
    LtEq,         // <=
    GtEq,         // >=
    Bang,         // !
    And,          // &&
    Or,           // ||
    LParen,       // (
    RParen,       // )
    LBrace,       // {
    RBrace,       // }
    LBracket,     // [
    RBracket,     // ]
    Comma,        // ,
    Semicolon,    // ;
    Colon,        // :

    Eof,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    pub line: usize,
}

pub struct Lexer {
    chars: Vec<char>,
    pos: usize,
    line: usize,
    pub in_code: bool,
    pending_tokens: Vec<Token>,
}

impl Lexer {
    pub fn new(source: &str) -> Self {
        Self {
            chars: source.chars().collect(),
            pos: 0,
            line: 1,
            in_code: false, // Dimulai dari mode HTML seperti PHP
            pending_tokens: Vec::new(),
        }
    }

    pub fn tokenize(&mut self) -> Result<Vec<Token>, String> {
        let mut tokens = Vec::new();

        while !self.is_at_end() {
            // Flush pending tokens (misal: `Dollar` dari interpolasi).
            while let Some(pending) = self.pending_tokens.pop() {
                tokens.push(pending);
            }

            if !self.in_code {
                if let Some(html_token) = self.read_raw_html() {
                    tokens.push(html_token);
                }
            } else {
                self.skip_whitespace_and_comments();
                if self.is_at_end() {
                    break;
                }

                // Cek tag penutup ?>
                if self.match_str("?>") {
                    self.in_code = false;
                    // Seperti PHP, satu newline tepat setelah ?> diabaikan agar HTML tidak berantakan
                    if self.peek() == Some('\r') {
                        self.advance();
                    }
                    if self.peek() == Some('\n') {
                        self.advance();
                    }
                    continue;
                }

                let token = self.read_code_token()?;
                tokens.push(token);
            }
        }

        // Flush pending tokens terakhir.
        while let Some(pending) = self.pending_tokens.pop() {
            tokens.push(pending);
        }

        tokens.push(Token {
            kind: TokenKind::Eof,
            line: self.line,
        });

        Ok(tokens)
    }

    fn read_raw_html(&mut self) -> Option<Token> {
        let start_line = self.line;
        let mut buffer = String::new();

        while !self.is_at_end() {
            if self.starts_with_open_tag() {
                self.advance_by(6); // lewati "<?rshp"
                self.in_code = true;
                break;
            }

            if let Some(ch) = self.advance() {
                buffer.push(ch);
            }
        }

        if buffer.is_empty() {
            None
        } else {
            Some(Token {
                kind: TokenKind::RawHtml(buffer),
                line: start_line,
            })
        }
    }

    fn starts_with_open_tag(&self) -> bool {
        let tag = ['<', '?', 'r', 's', 'h', 'p'];
        if self.pos + tag.len() > self.chars.len() {
            return false;
        }
        for (i, &expected) in tag.iter().enumerate() {
            if self.chars[self.pos + i] != expected {
                return false;
            }
        }
        // Pastikan setelah "<?rshp" adalah whitespace atau EOF
        match self.chars.get(self.pos + tag.len()) {
            None => true,
            Some(c) => c.is_whitespace(),
        }
    }

    fn read_code_token(&mut self) -> Result<Token, String> {
        let line = self.line;
        let ch = self.advance().unwrap();

        let kind = match ch {
            '(' => TokenKind::LParen,
            ')' => TokenKind::RParen,
            '{' => TokenKind::LBrace,
            '}' => TokenKind::RBrace,
            '[' => TokenKind::LBracket,
            ']' => TokenKind::RBracket,
            ',' => TokenKind::Comma,
            ';' => TokenKind::Semicolon,
            ':' => {
                if self.match_char(':') {
                    TokenKind::DoubleColon
                } else {
                    TokenKind::Colon
                }
            }
            '+' => {
                if self.match_char('+') {
                    TokenKind::Increment
                } else if self.match_char('=') {
                    TokenKind::PlusEqual
                } else {
                    TokenKind::Plus
                }
            }
            '-' => {
                if self.match_char('-') {
                    TokenKind::Decrement
                } else if self.match_char('=') {
                    TokenKind::MinusEqual
                } else if self.match_char('>') {
                    TokenKind::ThinArrow
                } else {
                    TokenKind::Minus
                }
            }
            '*' => {
                if self.match_char('*') {
                    TokenKind::Power
                } else if self.match_char('=') {
                    TokenKind::MulEqual
                } else {
                    TokenKind::Star
                }
            }
            '/' => {
                if self.match_char('=') {
                    TokenKind::DivEqual
                } else {
                    TokenKind::Slash
                }
            }
            '%' => {
                if self.match_char('=') {
                    TokenKind::ModEqual
                } else {
                    TokenKind::Percent
                }
            }
            '.' => {
                if self.match_str("..") {
                    TokenKind::Ellipsis
                } else if self.match_char('=') {
                    TokenKind::DotEqual
                } else {
                    TokenKind::Dot
                }
            }
            '=' => {
                if self.match_char('=') {
                    if self.match_char('=') {
                        TokenKind::StrictEq
                    } else {
                        TokenKind::Eq
                    }
                } else if self.match_char('>') {
                    TokenKind::Arrow
                } else {
                    TokenKind::Assign
                }
            }
            '!' => {
                if self.match_char('=') {
                    if self.match_char('=') {
                        TokenKind::StrictNotEq
                    } else {
                        TokenKind::NotEq
                    }
                } else {
                    TokenKind::Bang
                }
            }
            '@' => TokenKind::At,
            '#' => {
                if self.match_char('[') { TokenKind::AttributeStart } else {
                    return Err(format!("[Lexer Error] Baris {}: '#' tidak dikenal (gunakan #[... untuk atribut)", self.line));
                }
            },
            '?' => {
                if self.match_char('?') {
                    if self.match_char('=') {
                        TokenKind::NullCoalesceAssign
                    } else {
                        TokenKind::NullCoalesce
                    }
                } else if self.match_char(':') {
                    TokenKind::Elvis
                } else if self.peek() == Some('-') && self.peek_next() == Some('>') {
                    self.advance(); // '-'
                    self.advance(); // '>'
                    TokenKind::NullsafeArrow
                } else {
                    TokenKind::Ternary
                }
            }
            '<' => {
                if self.match_char('=') {
                    if self.match_char('>') {
                        TokenKind::Spaceship
                    } else {
                        TokenKind::LtEq
                    }
                } else if self.peek() == Some('<') && self.peek_next() == Some('<') {
                    // Heredoc / Nowdoc: <<<LABEL or <<<'LABEL'
                    self.advance(); // '<'
                    self.advance(); // '<'
                    let kind = self.read_heredoc(line)?;
                    return Ok(Token { kind, line });
                } else {
                    TokenKind::Lt
                }
            }
            '>' => {
                if self.match_char('=') {
                    TokenKind::GtEq
                } else {
                    TokenKind::Gt
                }
            }
            '&' if self.match_char('&') => TokenKind::And,
            '|' => {
                if self.match_char('|') {
                    TokenKind::Or
                } else {
                    TokenKind::Pipe
                }
            }
            '\\' => TokenKind::Backslash,
            '"' | '\'' => self.read_string(ch)?,
            '$' => self.read_variable()?,
            c if c.is_ascii_digit() => self.read_number(c)?,
            c if Self::is_ident_start(c) => self.read_identifier_or_keyword(c),
            other => {
                return Err(format!(
                    "[Lexer Error] Baris {}: Karakter tidak dikenal '{}'",
                    line, other
                ));
            }
        };

        Ok(Token { kind, line })
    }

    fn read_variable(&mut self) -> Result<TokenKind, String> {
        let mut name = String::new();
        while let Some(c) = self.peek() {
            if Self::is_ident_continue(c) {
                name.push(self.advance().unwrap());
            } else {
                break;
            }
        }
        if name.is_empty() {
            return Err(format!(
                "[Lexer Error] Baris {}: Nama variabel tidak valid setelah '$'",
                self.line
            ));
        }
        Ok(TokenKind::Variable(name))
    }

    fn read_identifier_or_keyword(&mut self, first: char) -> TokenKind {
        let mut word = String::from(first);
        while let Some(c) = self.peek() {
            if Self::is_ident_continue(c) {
                word.push(self.advance().unwrap());
            } else {
                break;
            }
        }

        match word.as_str() {
            "echo" => TokenKind::Echo,
            "if" => TokenKind::If,
            "else" => TokenKind::Else,
            "elseif" => TokenKind::ElseIf,
            "while" => TokenKind::While,
            "for" => TokenKind::For,
            "foreach" => TokenKind::ForEach,
            "do" => TokenKind::Do,
            "switch" => TokenKind::Switch,
            "case" => TokenKind::Case,
            "default" => TokenKind::Default,
            "break" => TokenKind::Break,
            "continue" => TokenKind::Continue,
            "unset" => TokenKind::Unset,
            "const" => TokenKind::Const,
            "global" => TokenKind::Global,
            "as" => TokenKind::As,
            "function" => TokenKind::Function,
            "fn" => TokenKind::Fn,
            "return" => TokenKind::Return,
            "match" => TokenKind::Match,
            "true" => TokenKind::True,
            "false" => TokenKind::False,
            "null" => TokenKind::Null,
            "include" => TokenKind::Include,
            "include_once" => TokenKind::IncludeOnce,
            "require" => TokenKind::Require,
            "require_once" => TokenKind::RequireOnce,
            "die" | "exit" => TokenKind::Die,
            "class" => TokenKind::Class,
            "extends" => TokenKind::Extends,
            "new" => TokenKind::New,
            "public" => TokenKind::Public,
            "private" => TokenKind::Private,
            "protected" => TokenKind::Protected,
            "static" => TokenKind::Static,
            "abstract" => TokenKind::Abstract,
            "final" => TokenKind::Final,
            "readonly" => TokenKind::Readonly,
            "declare" => TokenKind::Declare,
            "clone" => TokenKind::Clone,
            "int" => TokenKind::IntType,
            "float" => TokenKind::FloatType,
            "string" => TokenKind::StringType,
            "bool" => TokenKind::BoolType,
            "array" => TokenKind::ArrayType,
            "object" => TokenKind::ObjectType,
            "callable" => TokenKind::CallableType,
            "mixed" => TokenKind::MixedType,
            "void" => TokenKind::VoidType,
            "never" => TokenKind::NeverType,
            "self" => TokenKind::SelfType,
            "interface" => TokenKind::Interface,
            "implements" => TokenKind::Implements,
            "trait" => TokenKind::Trait,
            "use" => TokenKind::Use,
            "namespace" => TokenKind::Namespace,
            "enum" => TokenKind::Enum,
            "try" => TokenKind::Try,
            "catch" => TokenKind::Catch,
            "finally" => TokenKind::Finally,
            "throw" => TokenKind::Throw,
            "isset" => TokenKind::Isset,
            "empty" => TokenKind::Empty,
            "instanceof" => TokenKind::Instanceof,
            _ => TokenKind::Identifier(word),
        }
    }

    fn read_heredoc(&mut self, start_line: usize) -> Result<TokenKind, String> {
        // Skip optional spaces/tabs after <<<
        while let Some(c) = self.peek() {
            if c == ' ' || c == '\t' { self.advance(); } else { break; }
        }
        // Label: bare, "LABEL", or 'LABEL' (nowdoc)
        let (label, interpolated) = if self.peek() == Some('\'') {
            self.advance();
            let mut label = String::new();
            while let Some(c) = self.advance() {
                if c == '\'' { break; }
                label.push(c);
            }
            (label, false)
        } else if self.peek() == Some('"') {
            self.advance();
            let mut label = String::new();
            while let Some(c) = self.advance() {
                if c == '"' { break; }
                label.push(c);
            }
            (label, true)
        } else {
            let mut label = String::new();
            while let Some(c) = self.peek() {
                if Self::is_ident_continue(c) { label.push(self.advance().unwrap()); }
                else { break; }
            }
            (label, true)
        };
        if label.is_empty() {
            return Err(format!("[Lexer Error] Baris {}: Label heredoc/nowdoc kosong", start_line));
        }
        // consume rest of line after label
        while let Some(c) = self.peek() {
            if c == '\n' { self.advance(); break; }
            if c == '\r' { self.advance(); if self.peek() == Some('\n') { self.advance(); } break; }
            if c == ' ' || c == '\t' { self.advance(); continue; }
            break;
        }
        let mut lines: Vec<String> = Vec::new();
        let mut cur = String::new();
        while !self.is_at_end() {
            // check for closing line (possibly indented)
            let mut i = self.pos;
            // skip leading spaces/tabs for flexible closing
            let mut indent = String::new();
            while i < self.chars.len() && (self.chars[i] == ' ' || self.chars[i] == '\t') {
                indent.push(self.chars[i]); i += 1;
            }
            let mut j = i;
            let mut maybe = String::new();
            while j < self.chars.len() && Self::is_ident_continue(self.chars[j]) {
                maybe.push(self.chars[j]); j += 1;
            }
            if maybe == label {
                // must be followed by newline/semicolon/EOF
                let next = self.chars.get(j).copied();
                if next.is_none() || next == Some('\n') || next == Some('\r') || next == Some(';') || next == Some(',') || next == Some(')') {
                    // close: push current accumulated line
                    // but don't consume the terminator char after label except newline consumed by normal flow; keep ;/,/) for parser
                    // advance pos to j (end of label), do not consume trailing newline/semicolon
                    // But first, if cur is not empty, it's the last content line
                    if !cur.is_empty() || !lines.is_empty() {
                        // cur may be empty if closing is right after newline
                    }
                    // remove common indent from content? PHP flexible heredoc strips indent of closing marker
                    let strip = indent.clone();
                    self.pos = j;
                    self.line += 0;
                    // do not consume semicolon — parser will see it
                    // but consume optional newline after label? PHP allows ; after
                    if self.peek() == Some('\n') { /* leave for normal scanning? actually better consume */ }
                    // build result: join content lines; cur is content on the closing-marker line (usually empty)
                    let mut all: Vec<String> = lines.clone();
                    let stripped_cur = cur.strip_prefix(&strip).unwrap_or(&cur).to_string();
                    // Only include cur if it's not the empty line before the closing marker
                    // (cur is empty when closing marker is on its own line)
                    if !stripped_cur.is_empty() || lines.is_empty() {
                        // empty heredoc case or content on same visual line (rare) - keep
                        if !(stripped_cur.is_empty() && !lines.is_empty()) {
                            all.push(stripped_cur);
                        }
                    }
                    let mut out = String::new();
                    for (i, l) in all.iter().enumerate() {
                        let stripped = l.strip_prefix(&strip).unwrap_or(l);
                        if i > 0 { out.push('\n'); }
                        out.push_str(stripped);
                    }
                    if interpolated {
                        // parse_interpolated_string() scans for $name / ${...}
                        return Ok(TokenKind::InterpolatedString(out));
                    } else {
                        return Ok(TokenKind::StringLit(out));
                    }
                }
            }
            // read one char into cur
            let ch = self.advance().unwrap();
            if ch == '\n' {
                lines.push(cur);
                cur = String::new();
            } else if ch == '\r' {
                lines.push(cur);
                cur = String::new();
                if self.peek() == Some('\n') { self.advance(); }
            } else {
                cur.push(ch);
            }
        }
        Err(format!("[Lexer Error] Baris {}: Heredoc/nowdoc '{}' tidak ditutup", start_line, label))
    }

    fn read_number(&mut self, first: char) -> Result<TokenKind, String> {
        let mut num_str = String::from(first);
        let mut is_float = false;

        while let Some(c) = self.peek() {
            if c.is_ascii_digit() {
                num_str.push(self.advance().unwrap());
            } else if c == '.' && !is_float {
                // Pastikan setelah titik ada angka (bukan concatenation seperti 5 . "px")
                if let Some(next_c) = self.peek_next() {
                    if next_c.is_ascii_digit() {
                        is_float = true;
                        num_str.push(self.advance().unwrap());
                    } else {
                        break;
                    }
                } else {
                    break;
                }
            } else {
                break;
            }
        }

        if is_float {
            num_str
                .parse::<f64>()
                .map(TokenKind::FloatLit)
                .map_err(|_| format!("[Lexer Error] Baris {}: Float tidak valid '{}'", self.line, num_str))
        } else {
            num_str
                .parse::<i64>()
                .map(TokenKind::IntLit)
                .map_err(|_| format!("[Lexer Error] Baris {}: Integer tidak valid '{}'", self.line, num_str))
        }
    }

    /// Tokenisasi string: single-quote literal murni; double-quote mendukung
    /// interpolasi `$var` — string menjadi `InterpolatedString`.
    fn read_string(&mut self, quote: char) -> Result<TokenKind, String> {
        let start_line = self.line;
        let value = String::new();
        let mut parts: Vec<String> = Vec::new();
        let mut current_literal = String::new();

        loop {
            let c = match self.advance() {
                Some(c) => c,
                None => {
                    return Err(format!(
                        "[Lexer Error] Baris {}: String belum ditutup",
                        start_line
                    ))
                }
            };

            if c == quote {
                if !current_literal.is_empty() {
                    parts.push(current_literal);
                }
                if parts.is_empty() {
                    return Ok(TokenKind::StringLit(value));
                }
                // String dengan interpolasi: gabungkan semua bagian
                let full = parts.join("");
                return Ok(TokenKind::InterpolatedString(full));
            }

            if c == '\\' {
                if let Some(escaped) = self.advance() {
                    match escaped {
                        'n' => current_literal.push('\n'),
                        'r' => current_literal.push('\r'),
                        't' => current_literal.push('\t'),
                        '\\' => current_literal.push('\\'),
                        '\'' => current_literal.push('\''),
                        '"' => current_literal.push('"'),
                        '$' => current_literal.push('$'),
                        other => {
                            current_literal.push('\\');
                            current_literal.push(other);
                        }
                    }
                }
                continue;
            }

            // Interpolasi hanya berlaku untuk string double-quote: `$` diikuti
            // identifier (variabel) atau `{` (ekspresi).
            if quote == '"' && c == '$' {
                let next = self.peek();
                if next.is_some_and(Self::is_ident_start) {
                    // Simpan literal saat ini
                    if !current_literal.is_empty() {
                        parts.push(current_literal);
                        current_literal = String::new();
                    }
                    // Baca nama variabel
                    let mut name = String::new();
                    name.push('$');
                    while let Some(c) = self.peek() {
                        if Self::is_ident_continue(c) {
                            name.push(self.advance().unwrap());
                        } else {
                            break;
                        }
                    }
                    parts.push(name);
                    continue;
                } else if next == Some('{') {
                    // Simpan literal saat ini
                    if !current_literal.is_empty() {
                        parts.push(current_literal);
                        current_literal = String::new();
                    }
                    // Baca ekspresi di dalam `${...}`
                    self.advance(); // consume '{'
                    let mut expr = String::new();
                    let mut depth = 1;
                    while let Some(c) = self.advance() {
                        if c == '{' {
                            depth += 1;
                        } else if c == '}' {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        expr.push(c);
                    }
                    if depth != 0 {
                        return Err(format!(
                            "[Lexer Error] Baris {}: Interpolasi '{{ }}' belum ditutup",
                            self.line
                        ));
                    }
                    parts.push(format!("${{EXPR:{}}}", expr));
                    continue;
                }
                current_literal.push('$');
                continue;
            }

            current_literal.push(c);
        }
    }

    fn skip_whitespace_and_comments(&mut self) {
        loop {
            while let Some(c) = self.peek() {
                if c.is_whitespace() {
                    self.advance();
                } else {
                    break;
                }
            }

            // Komentar satu baris: // atau # (tapi bukan #[ attribute)
            if self.match_str("//") || (self.peek() == Some('#') && self.peek_next() != Some('[')) {
                if self.peek() == Some('#') { self.advance(); }
                while let Some(c) = self.peek() {
                    if c == '\n' {
                        break;
                    }
                    self.advance();
                }
                continue;
            }

            // Komentar multi-baris: /* ... */
            if self.match_str("/*") {
                while !self.is_at_end() && !self.match_str("*/") {
                    self.advance();
                }
                continue;
            }

            break;
        }
    }

    // --- Helper Navigasi Karakter ---

    fn is_at_end(&self) -> bool {
        self.pos >= self.chars.len()
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_next(&self) -> Option<char> {
        self.chars.get(self.pos + 1).copied()
    }

    fn advance(&mut self) -> Option<char> {
        let ch = self.chars.get(self.pos).copied()?;
        self.pos += 1;
        if ch == '\n' {
            self.line += 1;
        }
        Some(ch)
    }

    fn advance_by(&mut self, count: usize) {
        for _ in 0..count {
            self.advance();
        }
    }

    fn match_char(&mut self, expected: char) -> bool {
        if self.peek() == Some(expected) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn match_str(&mut self, expected: &str) -> bool {
        let exp_chars: Vec<char> = expected.chars().collect();
        if self.pos + exp_chars.len() > self.chars.len() {
            return false;
        }
        for (i, &c) in exp_chars.iter().enumerate() {
            if self.chars[self.pos + i] != c {  
                return false;
            }
        }
        self.advance_by(exp_chars.len());
        true
    }

    pub fn is_ident_start(c: char) -> bool {
        c.is_ascii_alphabetic() || c == '_'
    }

    pub fn is_ident_continue(c: char) -> bool {
        c.is_ascii_alphanumeric() || c == '_'
    }
}