use crate::ast::{
    Arg, ArrayEntry, ArrayPatternEntry, Attribute, BinaryOp, CatchClause, CompoundAssignOp, EnumCaseDecl, Expr,
    IncludeKind, Literal, MatchArm, MethodDecl, MethodSignature, Param, PropertyDecl, Stmt,
    SwitchCase, TypeHint, UnaryOp, UseImport, Visibility,
};
use crate::lexer::{Token, TokenKind};

pub struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    pub fn new(tokens: Vec<Token>) -> Self {
        Self { tokens, pos: 0 }
    }

    pub fn parse(&mut self) -> Result<Vec<Stmt>, String> {
        let mut statements = Vec::new();
        while !self.is_at_end() {
            statements.push(self.parse_statement()?);
        }
        Ok(statements)
    }

    // --- Parsing Statements ---

    fn parse_statement(&mut self) -> Result<Stmt, String> {
        // PHP 8 attributes: accepted and ignored at runtime
        let _attrs = self.parse_attributes()?;
        match &self.peek().kind {
            TokenKind::RawHtml(_) => {
                if let TokenKind::RawHtml(html) = self.advance().kind.clone() {
                    Ok(Stmt::RawHtml(html))
                } else {
                    unreachable!()
                }
            }
            TokenKind::Echo => self.parse_echo(),
            TokenKind::If => self.parse_if(),
            TokenKind::While => self.parse_while(),
            TokenKind::Do => self.parse_do_while(),
            TokenKind::For => self.parse_for(),
            TokenKind::ForEach => self.parse_foreach(),
            TokenKind::Switch => self.parse_switch(),
            TokenKind::Break => self.parse_break_continue(true),
            TokenKind::Continue => self.parse_break_continue(false),
            TokenKind::Unset => self.parse_unset(),
            TokenKind::Const => self.parse_const(),
            TokenKind::Global => self.parse_global(),
            TokenKind::Function => self.parse_function(),
            TokenKind::Return => self.parse_return(),
            TokenKind::Declare => self.parse_declare(),
            TokenKind::Abstract | TokenKind::Final | TokenKind::Readonly => {
                let mut is_abstract = false;
                let mut is_final = false;
                let mut is_readonly = false;
                loop {
                    if self.match_kind(&TokenKind::Abstract) { is_abstract = true; continue; }
                    if self.match_kind(&TokenKind::Final) { is_final = true; continue; }
                    if self.match_kind(&TokenKind::Readonly) { is_readonly = true; continue; }
                    break;
                }
                self.expect(&TokenKind::Class, "Diharapkan 'class' setelah modifier class")?;
                self.parse_class_with_modifiers(is_abstract, is_final, is_readonly)
            }
            TokenKind::Class => self.parse_class(),
            TokenKind::Interface => self.parse_interface(),
            TokenKind::Trait => self.parse_trait(),
            TokenKind::Enum => self.parse_enum(),
            TokenKind::Namespace => self.parse_namespace(),
            TokenKind::Use => self.parse_use(),
            TokenKind::Try => self.parse_try_catch(),
            TokenKind::Throw => self.parse_throw(),
            _ => {
                let expr = self.parse_expression()?;
                self.consume_semicolon()?;
                Ok(Stmt::ExprEval(expr))
            }
        }
    }

    fn parse_echo(&mut self) -> Result<Stmt, String> {
        self.advance(); // lewati 'echo'
        let mut exprs = vec![self.parse_expression()?];
        while self.match_kind(&TokenKind::Comma) {
            exprs.push(self.parse_expression()?);
        }
        self.consume_semicolon()?;
        Ok(Stmt::Echo(exprs))
    }

    fn parse_if(&mut self) -> Result<Stmt, String> {
        self.advance(); // lewati 'if'
        self.expect(&TokenKind::LParen, "Diharapkan '(' setelah 'if'")?;
        let condition = self.parse_expression()?;
        self.expect(&TokenKind::RParen, "Diharapkan ')' setelah kondisi 'if'")?;
        let then_branch = self.parse_block()?;

        let mut else_if_branches = Vec::new();
        while self.match_kind(&TokenKind::ElseIf) {
            self.expect(&TokenKind::LParen, "Diharapkan '(' setelah 'elseif'")?;
            let elif_cond = self.parse_expression()?;
            self.expect(&TokenKind::RParen, "Diharapkan ')' setelah kondisi 'elseif'")?;
            let elif_body = self.parse_block()?;
            else_if_branches.push((elif_cond, elif_body));
        }

        let else_branch = if self.match_kind(&TokenKind::Else) {
            Some(self.parse_block()?)
        } else {
            None
        };

        Ok(Stmt::If {
            condition,
            then_branch,
            else_if_branches,
            else_branch,
        })
    }

    fn parse_while(&mut self) -> Result<Stmt, String> {
        self.advance(); // lewati 'while'
        self.expect(&TokenKind::LParen, "Diharapkan '(' setelah 'while'")?;
        let condition = self.parse_expression()?;
        self.expect(&TokenKind::RParen, "Diharapkan ')' setelah kondisi 'while'")?;
        let body = self.parse_block()?;

        Ok(Stmt::While { condition, body })
    }

    fn parse_do_while(&mut self) -> Result<Stmt, String> {
        self.advance(); // lewati 'do'
        let body = self.parse_block()?;
        self.expect(&TokenKind::While, "Diharapkan 'while' setelah blok 'do'")?;
        self.expect(&TokenKind::LParen, "Diharapkan '(' setelah 'while'")?;
        let condition = self.parse_expression()?;
        self.expect(&TokenKind::RParen, "Diharapkan ')' setelah kondisi 'while'")?;
        self.consume_semicolon()?;
        Ok(Stmt::DoWhile { body, condition })
    }

    fn parse_for(&mut self) -> Result<Stmt, String> {
        self.advance(); // lewati 'for'
        self.expect(&TokenKind::LParen, "Diharapkan '(' setelah 'for'")?;

        let init = self.parse_expr_list_until(&TokenKind::Semicolon)?;
        self.expect(&TokenKind::Semicolon, "Diharapkan ';' setelah inisialisasi 'for'")?;

        let condition = if self.check(&TokenKind::Semicolon) {
            None
        } else {
            Some(self.parse_expression()?)
        };
        self.expect(&TokenKind::Semicolon, "Diharapkan ';' setelah kondisi 'for'")?;

        let update = self.parse_expr_list_until(&TokenKind::RParen)?;
        self.expect(&TokenKind::RParen, "Diharapkan ')' setelah header 'for'")?;

        let body = self.parse_block()?;
        Ok(Stmt::For {
            init,
            condition,
            update,
            body,
        })
    }

    fn parse_expr_list_until(&mut self, terminator: &TokenKind) -> Result<Vec<Expr>, String> {
        let mut exprs = Vec::new();
        if self.check(terminator) {
            return Ok(exprs);
        }
        loop {
            exprs.push(self.parse_expression()?);
            if !self.match_kind(&TokenKind::Comma) {
                break;
            }
        }
        Ok(exprs)
    }

    fn parse_switch(&mut self) -> Result<Stmt, String> {
        self.advance(); // lewati 'switch'
        self.expect(&TokenKind::LParen, "Diharapkan '(' setelah 'switch'")?;
        let subject = self.parse_expression()?;
        self.expect(&TokenKind::RParen, "Diharapkan ')' setelah subjek 'switch'")?;
        self.expect(&TokenKind::LBrace, "Diharapkan '{' pembuka 'switch'")?;

        let mut cases: Vec<SwitchCase> = Vec::new();
        while !self.check(&TokenKind::RBrace) && !self.is_at_end() {
            let patterns = if self.match_kind(&TokenKind::Case) {
                let expr = self.parse_expression()?;
                self.expect(&TokenKind::Colon, "Diharapkan ':' setelah 'case'")?;
                Some(vec![expr])
            } else if self.match_kind(&TokenKind::Default) {
                self.expect(&TokenKind::Colon, "Diharapkan ':' setelah 'default'")?;
                None
            } else {
                let tok = self.peek();
                return Err(format!(
                    "[Parser Error] Baris {}: Diharapkan 'case' atau 'default' di dalam 'switch'",
                    tok.line
                ));
            };

            let mut body = Vec::new();
            while !self.check(&TokenKind::Case)
                && !self.check(&TokenKind::Default)
                && !self.check(&TokenKind::RBrace)
                && !self.is_at_end()
            {
                body.push(self.parse_statement()?);
            }
            cases.push(SwitchCase { patterns, body });
        }

        self.expect(&TokenKind::RBrace, "Diharapkan '}' penutup 'switch'")?;
        Ok(Stmt::Switch { subject, cases })
    }

    fn parse_break_continue(&mut self, is_break: bool) -> Result<Stmt, String> {
        self.advance(); // lewati 'break' / 'continue'
        let level = if let TokenKind::IntLit(n) = self.peek().kind {
            self.advance();
            if n < 1 {
                return Err(format!(
                    "[Parser Error] Baris {}: Level '{}' harus >= 1",
                    self.previous().line,
                    if is_break { "break" } else { "continue" }
                ));
            }
            Some(n as u32)
        } else {
            None
        };
        self.consume_semicolon()?;
        Ok(if is_break {
            Stmt::Break(level)
        } else {
            Stmt::Continue(level)
        })
    }

    fn parse_unset(&mut self) -> Result<Stmt, String> {
        self.advance(); // lewati 'unset'
        self.expect(&TokenKind::LParen, "Diharapkan '(' setelah 'unset'")?;
        let mut targets = Vec::new();
        if !self.check(&TokenKind::RParen) {
            loop {
                targets.push(self.parse_expression()?);
                if !self.match_kind(&TokenKind::Comma) {
                    break;
                }
            }
        }
        self.expect(&TokenKind::RParen, "Diharapkan ')' setelah argumen 'unset'")?;
        self.consume_semicolon()?;
        Ok(Stmt::Unset(targets))
    }

    fn parse_namespace(&mut self) -> Result<Stmt, String> {
        self.advance(); // lewati 'namespace'
        // namespace { ... }  (global/brace form)
        if self.check(&TokenKind::LBrace) {
            let body = self.parse_block()?;
            return Ok(Stmt::Namespace { name: None, body: Some(body) });
        }
        let name = self.parse_qualified_name_any("Diharapkan nama namespace")?;
        if self.match_kind(&TokenKind::Semicolon) {
            // statement form: namespace A\B; (berlaku sampai EOF)
            return Ok(Stmt::Namespace { name: Some(name), body: None });
        }
        // brace form: namespace A\B { ... }
        let body = self.parse_block()?;
        Ok(Stmt::Namespace { name: Some(name), body: Some(body) })
    }

    fn parse_use(&mut self) -> Result<Stmt, String> {
        self.advance(); // lewati 'use'
        let kind = if self.match_kind(&TokenKind::Function) {
            1
        } else if self.match_kind(&TokenKind::Const) {
            2
        } else {
            0
        };

        // Parse first name, detecting group `Prefix\{ ... }`
        let mut leading_bs = false;
        if self.match_kind(&TokenKind::Backslash) { leading_bs = true; }
        let mut path = self.expect_name_or_keyword("Diharapkan nama import")?;
        if leading_bs { path = format!("\\{}", path); }
        loop {
            if self.check(&TokenKind::Backslash) {
                // peek ahead: group?
                if self.pos + 1 < self.tokens.len() && matches!(self.tokens[self.pos + 1].kind, TokenKind::LBrace) {
                    self.advance(); // consume '\'
                    self.advance(); // consume '{'
                    let imports = self.parse_use_group(&path, kind)?;
                    self.expect(&TokenKind::Semicolon, "Diharapkan ';' setelah deklarasi use")?;
                    return Ok(match kind {
                        1 => Stmt::UseFunction { imports },
                        2 => Stmt::UseConst { imports },
                        _ => Stmt::Use { imports },
                    });
                }
                self.advance(); // consume '\'
                let seg = self.expect_name_or_keyword("Diharapkan identifier setelah '\\\\'")?;
                path.push('\\');
                path.push_str(&seg);
                continue;
            }
            break;
        }

        let mut imports = Vec::new();
        let alias = if self.match_kind(&TokenKind::As) {
            Some(self.expect_identifier("Diharapkan alias setelah 'as'")?)
        } else {
            None
        };
        imports.push(UseImport { path, alias });
        while self.match_kind(&TokenKind::Comma) {
            let p = self.parse_qualified_name_any("Diharapkan nama import")?;
            let a = if self.match_kind(&TokenKind::As) {
                Some(self.expect_identifier("Diharapkan alias setelah 'as'")?)
            } else {
                None
            };
            imports.push(UseImport { path: p, alias: a });
        }
        self.expect(&TokenKind::Semicolon, "Diharapkan ';' setelah deklarasi use")?;
        Ok(match kind {
            1 => Stmt::UseFunction { imports },
            2 => Stmt::UseConst { imports },
            _ => Stmt::Use { imports },
        })
    }


    fn parse_use_group(&mut self, prefix: &str, kind: u8) -> Result<Vec<UseImport>, String> {
        let mut imports = Vec::new();
        if !self.check(&TokenKind::RBrace) {
            loop {
                let mut inner_kind = kind;
                if kind == 0 {
                    if self.match_kind(&TokenKind::Function) { inner_kind = 1; }
                    else if self.match_kind(&TokenKind::Const) { inner_kind = 2; }
                }
                let name = self.parse_qualified_name_any("Diharapkan nama import dalam group")?;
                let alias = if self.match_kind(&TokenKind::As) {
                    Some(self.expect_identifier("Diharapkan alias setelah 'as'")?)
                } else {
                    None
                };
                // prefix is like "App\Http" (no trailing sep); inner is "Request"
                let path = format!("{}\\{}", prefix.trim_start_matches('\\'), name.trim_start_matches('\\'));
                let path = if prefix.starts_with('\\') { format!("\\{}", path) } else { path };
                // inner_kind currently unused (group mixed kinds rare) — keep simple
                let _ = inner_kind;
                imports.push(UseImport { path, alias });
                if !self.match_kind(&TokenKind::Comma) { break; }
            }
        }
        self.expect(&TokenKind::RBrace, "Diharapkan '}' penutup group use")?;
        Ok(imports)
    }


    fn parse_declare(&mut self) -> Result<Stmt, String> {
        self.advance(); // lewati 'declare'
        self.expect(&TokenKind::LParen, "Diharapkan '(' setelah 'declare'")?;
        let name = self.expect_identifier("Diharapkan nama directive setelah 'declare'")?;
        if name != "strict_types" {
            let tok = self.previous();
            return Err(format!(
                "[Parser Error] Baris {}: Directive declare '{}' tidak didukung (hanya strict_types)",
                tok.line, name
            ));
        }
        self.expect(&TokenKind::Assign, "Diharapkan '=' setelah nama directive")?;
        let enabled = match self.parse_expression()? {
            Expr::Literal(Literal::Int(1)) => true,
            Expr::Literal(Literal::Int(0)) | Expr::Literal(Literal::Bool(false)) => false,
            Expr::Literal(Literal::Bool(true)) => true,
            _ => {
                let tok = self.previous();
                return Err(format!(
                    "[Parser Error] Baris {}: strict_types harus 0 atau 1",
                    tok.line
                ));
            }
        };
        self.expect(&TokenKind::RParen, "Diharapkan ')' setelah 'declare'")?;
        self.consume_semicolon()?;
        Ok(Stmt::DeclareStrict(enabled))
    }

    fn parse_const(&mut self) -> Result<Stmt, String> {
        self.advance(); // lewati 'const'
        let name = self.expect_identifier("Diharapkan nama konstanta setelah 'const'")?;
        self.expect(&TokenKind::Assign, "Diharapkan '=' setelah nama konstanta")?;
        let value = self.parse_expression()?;
        self.consume_semicolon()?;
        Ok(Stmt::Const { name, value })
    }

    fn parse_global(&mut self) -> Result<Stmt, String> {
        self.advance(); // lewati 'global'
        let mut names = vec![self.expect_variable("Diharapkan variabel setelah 'global'")?];
        while self.match_kind(&TokenKind::Comma) {
            names.push(self.expect_variable("Diharapkan variabel setelah ','")?);
        }
        self.consume_semicolon()?;
        Ok(Stmt::Global(names))
    }

    fn parse_foreach(&mut self) -> Result<Stmt, String> {
        self.advance(); // lewati 'foreach'
        self.expect(&TokenKind::LParen, "Diharapkan '(' setelah 'foreach'")?;
        let iterable = self.parse_expression()?;
        self.expect(&TokenKind::As, "Diharapkan 'as' di dalam 'foreach'")?;

        let first_var = self.expect_variable("Diharapkan nama variabel setelah 'as'")?;
        let (key_var, value_var) = if self.match_kind(&TokenKind::Arrow) {
            let val_var = self.expect_variable("Diharapkan variabel value setelah '=>'")?;
            (Some(first_var), val_var)
        } else {
            (None, first_var)
        };

        self.expect(&TokenKind::RParen, "Diharapkan ')' setelah header 'foreach'")?;
        let body = self.parse_block()?;

        Ok(Stmt::ForEach {
            iterable,
            key_var,
            value_var,
            body,
        })
    }

    fn parse_function(&mut self) -> Result<Stmt, String> {
        self.advance(); // lewati 'function'
        let name = self.expect_identifier("Diharapkan nama fungsi setelah 'function'")?;
        self.expect(&TokenKind::LParen, "Diharapkan '(' setelah nama fungsi")?;
        let params = self.parse_param_list()?;
        self.expect(&TokenKind::RParen, "Diharapkan ')' setelah parameter fungsi")?;
        let return_type = if self.match_kind(&TokenKind::Colon) {
            self.parse_type_hint()?
        } else {
            None
        };
        let body = self.parse_block()?;

        Ok(Stmt::Function { name, params, body, return_type })
    }

    /// Baca nama terqualifikasi: `Foo`, `Foo\Bar`, atau `\Foo\Bar` (leading \ disimpan sebagai prefix).
    fn parse_qualified_name(&mut self, msg: &str) -> Result<String, String> {
        let mut name = String::new();
        if self.match_kind(&TokenKind::Backslash) {
            name.push('\\');
        }
        name.push_str(&self.expect_identifier(msg)?);
        while self.match_kind(&TokenKind::Backslash) {
            name.push('\\');
            name.push_str(&self.expect_identifier("Diharapkan identifier setelah '\\\\'")?);
        }
        Ok(name)
    }

    /// Seperti expect_identifier tapi menerima keyword yang valid sebagai nama type.
    fn expect_name_or_keyword(&mut self, msg: &str) -> Result<String, String> {
        let tok = self.peek().clone();
        let name = match tok.kind {
            TokenKind::Identifier(ref s) => s.clone(),
            TokenKind::SelfType => "self".to_string(),
            TokenKind::Static => "static".to_string(),
            TokenKind::Namespace => "namespace".to_string(),
            _ => {
                return Err(format!(
                    "[Parser Error] Baris {}: {} (ditemukan {:?})",
                    tok.line, msg, tok.kind
                ))
            }
        };
        self.advance();
        Ok(name)
    }

    fn parse_qualified_name_any(&mut self, msg: &str) -> Result<String, String> {
        let mut name = String::new();
        if self.match_kind(&TokenKind::Backslash) {
            name.push('\\');
        }
        name.push_str(&self.expect_name_or_keyword(msg)?);
        while self.match_kind(&TokenKind::Backslash) {
            name.push('\\');
            name.push_str(&self.expect_name_or_keyword("Diharapkan identifier setelah '\\\\'")?);
        }
        Ok(name)
    }

    fn parse_identifier_list(&mut self) -> Result<Vec<String>, String> {
        let mut items = vec![self.parse_qualified_name("Diharapkan nama identifier")?];
        while self.match_kind(&TokenKind::Comma) {
            items.push(self.parse_qualified_name("Diharapkan nama identifier setelah ','")?);
        }
        Ok(items)
    }

    fn parse_class(&mut self) -> Result<Stmt, String> {
        self.advance(); // lewati 'class'
        self.parse_class_with_modifiers(false, false, false)
    }

    fn parse_class_with_modifiers(&mut self, is_abstract: bool, is_final: bool, is_readonly: bool) -> Result<Stmt, String> {
        let name = self.expect_identifier("Diharapkan nama class setelah 'class'")?;

        let parent = if self.match_kind(&TokenKind::Extends) {
            Some(self.expect_identifier("Diharapkan nama parent class setelah 'extends'")?)
        } else {
            None
        };

        let interfaces = if self.match_kind(&TokenKind::Implements) {
            self.parse_identifier_list()?
        } else {
            Vec::new()
        };

        self.expect(&TokenKind::LBrace, "Diharapkan '{' pembuka body class")?;

        let mut traits = Vec::new();
        let mut properties = Vec::new();
        let mut constants = Vec::new();
        let mut methods = Vec::new();

        while !self.check(&TokenKind::RBrace) && !self.is_at_end() {
            // attributes on members: accepted, runtime ignored
            let _member_attrs = self.parse_attributes()?;
            if self.match_kind(&TokenKind::Use) {
                let mut used = self.parse_identifier_list()?;
                self.expect(&TokenKind::Semicolon, "Diharapkan ';' setelah 'use Trait'")?;
                traits.append(&mut used);
                continue;
            }

            if self.match_kind(&TokenKind::Const) {
                let const_name = self.expect_identifier("Diharapkan nama konstanta class")?;
                self.expect(&TokenKind::Assign, "Diharapkan '=' setelah nama konstanta")?;
                let value = self.parse_expression()?;
                self.expect(&TokenKind::Semicolon, "Diharapkan ';' setelah konstanta class")?;
                constants.push((const_name, value));
                continue;
            }

            // Method/property modifiers: visibility, static, abstract, final, readonly
            let mut visibility = Visibility::Public;
            let mut is_static = false;
            let mut is_abstract = false;
            let mut is_final = false;
            let mut is_readonly = false;
            loop {
                if self.match_kind(&TokenKind::Public) { visibility = Visibility::Public; continue; }
                if self.match_kind(&TokenKind::Private) { visibility = Visibility::Private; continue; }
                if self.match_kind(&TokenKind::Protected) { visibility = Visibility::Protected; continue; }
                if self.match_kind(&TokenKind::Static) { is_static = true; continue; }
                if self.match_kind(&TokenKind::Abstract) { is_abstract = true; continue; }
                if self.match_kind(&TokenKind::Final) { is_final = true; continue; }
                if self.match_kind(&TokenKind::Readonly) { is_readonly = true; continue; }
                break;
            }

            if self.match_kind(&TokenKind::Function) {
                let method_name =
                    self.expect_identifier("Diharapkan nama method setelah 'function'")?;
                self.expect(&TokenKind::LParen, "Diharapkan '(' setelah nama method")?;
                let params = self.parse_param_list()?;
                self.expect(&TokenKind::RParen, "Diharapkan ')' setelah parameter method")?;
                // Return type hint after ':'
                let return_type = if self.match_kind(&TokenKind::Colon) {
                    self.parse_type_hint()?
                } else {
                    None
                };
                let body = if is_abstract && self.match_kind(&TokenKind::Semicolon) {
                    Vec::new()
                } else {
                    self.parse_block()?
                };

                // Constructor property promotion: `public string $name` → prop + `$this->name = $name`
                let mut body = body;
                if method_name == "__construct" {
                    let mut promoted = Vec::new();
                    for p in &params {
                        if let Some(vis) = &p.visibility {
                            promoted.push(PropertyDecl {
                                name: p.name.clone(),
                                visibility: vis.clone(),
                                is_static: false,
                                is_readonly: p.is_readonly,
                                type_hint: p.type_hint.clone(),
                                default: None,
                            });
                            body.insert(0, Stmt::ExprEval(Expr::Assign {
                                target: Box::new(Expr::MemberAccess {
                                    object: Box::new(Expr::Variable("this".to_string())),
                                    member: p.name.clone(),
                                }),
                                value: Box::new(Expr::Variable(p.name.clone())),
                            }));
                        }
                    }
                    properties.extend(promoted);
                }

                methods.push(MethodDecl {
                    name: method_name,
                    visibility,
                    is_static,
                    is_abstract,
                    is_final,
                    is_readonly,
                    type_hint: None,
                    return_type,
                    params,
                    body,
                });
            } else if matches!(self.peek().kind, TokenKind::Variable(_))
                || matches!(
                    self.peek().kind,
                    TokenKind::IntType
                        | TokenKind::FloatType
                        | TokenKind::StringType
                        | TokenKind::BoolType
                        | TokenKind::ArrayType
                        | TokenKind::ObjectType
                        | TokenKind::CallableType
                        | TokenKind::MixedType
                        | TokenKind::VoidType
                        | TokenKind::NeverType
                        | TokenKind::SelfType
                        | TokenKind::Static
                )
            {
                // Property modifiers: visibility, static, readonly, type hint
                let mut prop_visibility = Visibility::Public;
                let mut prop_is_static = false;
                let mut prop_is_readonly = false;
                let mut prop_type_hint = None;
                loop {
                    if self.match_kind(&TokenKind::Public) { prop_visibility = Visibility::Public; continue; }
                    if self.match_kind(&TokenKind::Private) { prop_visibility = Visibility::Private; continue; }
                    if self.match_kind(&TokenKind::Protected) { prop_visibility = Visibility::Protected; continue; }
                    if self.match_kind(&TokenKind::Static) { prop_is_static = true; continue; }
                    if self.match_kind(&TokenKind::Readonly) { prop_is_readonly = true; continue; }
                    if let Some(h) = self.parse_type_hint()? { prop_type_hint = Some(h); continue; }
                    break;
                }
                // If next token is 'function', this is a method (modifiers already consumed)
                if self.match_kind(&TokenKind::Function) {
                    let method_name =
                        self.expect_identifier("Diharapkan nama method setelah 'function'")?;
                    self.expect(&TokenKind::LParen, "Diharapkan '(' setelah nama method")?;
                    let params = self.parse_param_list()?;
                    self.expect(&TokenKind::RParen, "Diharapkan ')' setelah parameter method")?;
                    let return_type = if self.match_kind(&TokenKind::Colon) {
                        self.parse_type_hint()?
                    } else {
                        None
                    };
                    let body = self.parse_block()?;
                    let mut body = body;
                    if method_name == "__construct" {
                        let mut promoted = Vec::new();
                        for p in &params {
                            if let Some(vis) = &p.visibility {
                                promoted.push(PropertyDecl {
                                    name: p.name.clone(),
                                    visibility: vis.clone(),
                                    is_static: false,
                                    is_readonly: p.is_readonly,
                                    type_hint: p.type_hint.clone(),
                                    default: None,
                                });
                                body.insert(0, Stmt::ExprEval(Expr::Assign {
                                    target: Box::new(Expr::MemberAccess {
                                        object: Box::new(Expr::Variable("this".to_string())),
                                        member: p.name.clone(),
                                    }),
                                    value: Box::new(Expr::Variable(p.name.clone())),
                                }));
                            }
                        }
                        properties.extend(promoted);
                    }
                    methods.push(MethodDecl {
                        name: method_name,
                        visibility: prop_visibility,
                        is_static: prop_is_static,
                        is_abstract: false,
                        is_final: false,
                        is_readonly: prop_is_readonly,
                        type_hint: None,
                        return_type,
                        params,
                        body,
                    });
                    continue;
                }
                let prop_name = self.expect_variable("Diharapkan nama properti ($prop)")?;
                let default = if self.match_kind(&TokenKind::Assign) {
                    Some(self.parse_expression()?)
                } else {
                    None
                };
                self.expect(&TokenKind::Semicolon, "Diharapkan ';' setelah deklarasi properti")?;

                properties.push(PropertyDecl {
                    name: prop_name,
                    visibility: prop_visibility,
                    is_static: prop_is_static,
                    is_readonly: prop_is_readonly,
                    type_hint: prop_type_hint,
                    default,
                });
            } else {
                let tok = self.peek();
                return Err(format!(
                    "[Parser Error] Baris {}: Deklarasi tidak valid di dalam class '{}'",
                    tok.line, name
                ));
            }
        }

        self.expect(&TokenKind::RBrace, "Diharapkan '}' penutup class")?;

        Ok(Stmt::ClassDecl {
            name,
            parent,
            interfaces,
            traits,
            is_abstract,
            is_final,
            is_readonly,
            properties,
            constants,
            methods,
        })
    }

    fn parse_interface(&mut self) -> Result<Stmt, String> {
        self.advance(); // lewati 'interface'
        let name = self.expect_identifier("Diharapkan nama interface")?;
        self.expect(&TokenKind::LBrace, "Diharapkan '{' pembuka interface")?;

        let mut methods = Vec::new();
        while !self.check(&TokenKind::RBrace) && !self.is_at_end() {
            let mut is_static = false;
            loop {
                if self.match_kind(&TokenKind::Public) {
                    continue;
                }
                if self.match_kind(&TokenKind::Static) {
                    is_static = true;
                    continue;
                }
                break;
            }
            self.expect(&TokenKind::Function, "Interface hanya boleh berisi deklarasi function")?;
            let method_name = self.expect_identifier("Diharapkan nama method interface")?;
            self.expect(&TokenKind::LParen, "Diharapkan '(' setelah nama method")?;
            let params = self.parse_param_list()?;
            self.expect(&TokenKind::RParen, "Diharapkan ')' setelah parameter")?;
            self.expect(&TokenKind::Semicolon, "Method interface harus diakhiri ';'")?;

            methods.push(MethodSignature {
                name: method_name,
                visibility: Visibility::Public,
                is_static,
                is_abstract: true,
                type_hint: None,
                return_type: None,
                params,
            });
        }

        self.expect(&TokenKind::RBrace, "Diharapkan '}' penutup interface")?;
        Ok(Stmt::InterfaceDecl { name, methods })
    }

    fn parse_trait(&mut self) -> Result<Stmt, String> {
        self.advance(); // lewati 'trait'
        let name = self.expect_identifier("Diharapkan nama trait")?;
        self.expect(&TokenKind::LBrace, "Diharapkan '{' pembuka trait")?;

        let mut properties = Vec::new();
        let mut methods = Vec::new();

        while !self.check(&TokenKind::RBrace) && !self.is_at_end() {
            let mut is_static = false;
            loop {
                if self.match_kind(&TokenKind::Public)
                    || self.match_kind(&TokenKind::Private)
                    || self.match_kind(&TokenKind::Protected)
                {
                    continue;
                }
                if self.match_kind(&TokenKind::Static) {
                    is_static = true;
                    continue;
                }
                break;
            }

            if self.match_kind(&TokenKind::Function) {
                let method_name = self.expect_identifier("Diharapkan nama method trait")?;
                self.expect(&TokenKind::LParen, "Diharapkan '(' setelah nama method")?;
                let params = self.parse_param_list()?;
                self.expect(&TokenKind::RParen, "Diharapkan ')' setelah parameter")?;
                let body = self.parse_block()?;

                methods.push(MethodDecl {
                    name: method_name,
                    visibility: Visibility::Public,
                    is_static,
                    is_abstract: false,
                    is_final: false,
                    is_readonly: false,
                    type_hint: None,
                    return_type: None,
                    params,
                    body,
                });
            } else if matches!(self.peek().kind, TokenKind::Variable(_)) {
                // Property modifiers: visibility, static, readonly, type hint
                let mut prop_visibility = Visibility::Public;
                let mut prop_is_static = false;
                let mut prop_is_readonly = false;
                let mut prop_type_hint = None;
                loop {
                    if self.match_kind(&TokenKind::Public) { prop_visibility = Visibility::Public; continue; }
                    if self.match_kind(&TokenKind::Private) { prop_visibility = Visibility::Private; continue; }
                    if self.match_kind(&TokenKind::Protected) { prop_visibility = Visibility::Protected; continue; }
                    if self.match_kind(&TokenKind::Static) { prop_is_static = true; continue; }
                    if self.match_kind(&TokenKind::Readonly) { prop_is_readonly = true; continue; }
                    if let Some(h) = self.parse_type_hint()? { prop_type_hint = Some(h); continue; }
                    break;
                }
                let prop_name = self.expect_variable("Diharapkan nama properti ($prop)")?;
                let default = if self.match_kind(&TokenKind::Assign) {
                    Some(self.parse_expression()?)
                } else {
                    None
                };
                self.expect(&TokenKind::Semicolon, "Diharapkan ';' setelah deklarasi properti")?;

                properties.push(PropertyDecl {
                    name: prop_name,
                    visibility: prop_visibility,
                    is_static: prop_is_static,
                    is_readonly: prop_is_readonly,
                    type_hint: prop_type_hint,
                    default,
                });
            } else {
                let tok = self.peek();
                return Err(format!(
                    "[Parser Error] Baris {}: Deklarasi tidak valid dalam trait '{}'",
                    tok.line, name
                ));
            }
        }

        self.expect(&TokenKind::RBrace, "Diharapkan '}' penutup trait")?;
        Ok(Stmt::TraitDecl {
            name,
            properties,
            methods,
        })
    }

    fn parse_enum(&mut self) -> Result<Stmt, String> {
        self.advance(); // lewati 'enum'
        let name = self.expect_identifier("Diharapkan nama enum")?;

        let backed_type = if self.match_kind(&TokenKind::Colon) {
            let scalar = self.expect_identifier("Diharapkan tipe scalar 'string' atau 'int'")?;
            if scalar != "string" && scalar != "int" {
                return Err(format!(
                    "[Parser Error] Tipe backed enum hanya boleh 'string' atau 'int', ditemukan '{}'",
                    scalar
                ));
            }
            Some(scalar)
        } else {
            None
        };

        let interfaces = if self.match_kind(&TokenKind::Implements) {
            self.parse_identifier_list()?
        } else {
            Vec::new()
        };

        self.expect(&TokenKind::LBrace, "Diharapkan '{' pembuka enum")?;

        let mut cases = Vec::new();
        let mut methods = Vec::new();

        while !self.check(&TokenKind::RBrace) && !self.is_at_end() {
            if self.match_kind(&TokenKind::Case) {
                let case_name = self.expect_identifier("Diharapkan nama case enum")?;
                let value = if self.match_kind(&TokenKind::Assign) {
                    Some(self.parse_expression()?)
                } else {
                    None
                };
                self.expect(&TokenKind::Semicolon, "Diharapkan ';' setelah case enum")?;
                cases.push(EnumCaseDecl {
                    name: case_name,
                    value,
                });
            } else {
                let mut is_static = false;
                loop {
                    if self.match_kind(&TokenKind::Public)
                        || self.match_kind(&TokenKind::Private)
                        || self.match_kind(&TokenKind::Protected)
                    {
                        continue;
                    }
                    if self.match_kind(&TokenKind::Static) {
                        is_static = true;
                        continue;
                    }
                    break;
                }
                self.expect(&TokenKind::Function, "Diharapkan 'case' atau 'function' di dalam enum")?;
                let method_name = self.expect_identifier("Diharapkan nama method enum")?;
                self.expect(&TokenKind::LParen, "Diharapkan '(' setelah nama method")?;
                let params = self.parse_param_list()?;
                self.expect(&TokenKind::RParen, "Diharapkan ')' setelah parameter")?;
                let body = self.parse_block()?;

                methods.push(MethodDecl {
                    name: method_name,
                    visibility: Visibility::Public,
                    is_static,
                    is_abstract: false,
                    is_final: false,
                    is_readonly: false,
                    type_hint: None,
                    return_type: None,
                    params,
                    body,
                });
            }
        }

        self.expect(&TokenKind::RBrace, "Diharapkan '}' penutup enum")?;
        Ok(Stmt::EnumDecl {
            name,
            backed_type,
            interfaces,
            cases,
            methods,
        })
    }

    fn parse_try_catch(&mut self) -> Result<Stmt, String> {
        self.advance(); // lewati 'try'
        let try_block = self.parse_block()?;

        let mut catches = Vec::new();
        while self.match_kind(&TokenKind::Catch) {
            self.expect(&TokenKind::LParen, "Diharapkan '(' setelah 'catch'")?;
            let mut types = vec![self.parse_qualified_name_any("Diharapkan nama class Exception")?];
            while self.match_kind(&TokenKind::Pipe) {
                types.push(self.parse_qualified_name_any("Diharapkan nama class Exception setelah '|'")?);
            }

            let var_name = if matches!(self.peek().kind, TokenKind::Variable(_)) {
                Some(self.expect_variable("Diharapkan variabel exception")?)
            } else {
                None
            };

            self.expect(&TokenKind::RParen, "Diharapkan ')' setelah header catch")?;
            let body = self.parse_block()?;
            catches.push(CatchClause {
                types,
                var_name,
                body,
            });
        }

        let finally_block = if self.match_kind(&TokenKind::Finally) {
            Some(self.parse_block()?)
        } else {
            None
        };

        if catches.is_empty() && finally_block.is_none() {
            return Err("[Parser Error] Blok 'try' minimal harus memiliki 'catch' atau 'finally'".to_string());
        }

        Ok(Stmt::TryCatch {
            try_block,
            catches,
            finally_block,
        })
    }

    fn parse_throw(&mut self) -> Result<Stmt, String> {
        self.advance(); // lewati 'throw'
        let expr = self.parse_expression()?;
        self.consume_semicolon()?;
        Ok(Stmt::Throw(expr))

    }

    /// Parse type hint: `int`, `string`, `?Type`, `TypeA|TypeB`, `ClassName`, `self`, `static`
    fn parse_type_hint(&mut self) -> Result<Option<TypeHint>, String> {
        let nullable = self.match_kind(&TokenKind::Ternary);
        let tok = self.peek().kind.clone();
        let hint = match tok {
            TokenKind::IntType => { self.advance(); TypeHint::Int }
            TokenKind::FloatType => { self.advance(); TypeHint::Float }
            TokenKind::StringType => { self.advance(); TypeHint::String }
            TokenKind::BoolType => { self.advance(); TypeHint::Bool }
            TokenKind::ArrayType => { self.advance(); TypeHint::Array }
            TokenKind::ObjectType => { self.advance(); TypeHint::Object }
            TokenKind::CallableType => { self.advance(); TypeHint::Callable }
            TokenKind::MixedType => { self.advance(); TypeHint::Mixed }
            TokenKind::VoidType => { self.advance(); TypeHint::Void }
            TokenKind::NeverType => { self.advance(); TypeHint::Never }
            TokenKind::SelfType => { self.advance(); TypeHint::Self_ }
            TokenKind::Static => { self.advance(); TypeHint::Static }
            _ => return Ok(None),
        };
        let hint = if nullable {
            TypeHint::Nullable(Box::new(hint))
        } else {
            hint
        };
        // union `|`
        if self.match_kind(&TokenKind::Pipe) {
            let mut parts = vec![hint];
            while self.match_kind(&TokenKind::Pipe) {
                // skip extra pipes
            }
            let next = self.parse_type_hint()?.unwrap_or(TypeHint::Mixed);
            parts.push(next);
            return Ok(Some(TypeHint::Union(parts)));
        }
        Ok(Some(hint))
    }

    fn parse_return(&mut self) -> Result<Stmt, String> {
        self.advance(); // lewati 'return'
        if self.check(&TokenKind::Semicolon) {
            self.advance();
            return Ok(Stmt::Return(None));
        }
        let expr = self.parse_expression()?;
        self.consume_semicolon()?;
        Ok(Stmt::Return(Some(expr)))
    }

    fn parse_block(&mut self) -> Result<Vec<Stmt>, String> {
        self.expect(&TokenKind::LBrace, "Diharapkan '{' untuk membuka blok")?;
        let mut stmts = Vec::new();
        while !self.check(&TokenKind::RBrace) && !self.is_at_end() {
            stmts.push(self.parse_statement()?);
        }
        self.expect(&TokenKind::RBrace, "Diharapkan '}' untuk menutup blok")?;
        Ok(stmts)
    }

    fn parse_param_list(&mut self) -> Result<Vec<Param>, String> {
        let mut params = Vec::new();
        if !self.check(&TokenKind::RParen) {
            loop {
                let _param_attrs = self.parse_attributes()?;
                let variadic = self.match_kind(&TokenKind::Ellipsis);
                // Constructor property promotion: `public`/`private`/`protected` [+ `readonly`]
                let mut promotion_visibility = None;
                let mut promotion_readonly = false;
                loop {
                    if self.match_kind(&TokenKind::Public) { promotion_visibility = Some(Visibility::Public); continue; }
                    if self.match_kind(&TokenKind::Private) { promotion_visibility = Some(Visibility::Private); continue; }
                    if self.match_kind(&TokenKind::Protected) { promotion_visibility = Some(Visibility::Protected); continue; }
                    if self.match_kind(&TokenKind::Readonly) { promotion_readonly = true; continue; }
                    break;
                }
                let type_hint = self.parse_type_hint()?;
                let name = self.expect_variable("Diharapkan parameter variabel ($param)")?;
                let default = if variadic {
                    None
                } else if self.match_kind(&TokenKind::Assign) {
                    Some(self.parse_expression()?)
                } else {
                    None
                };
                params.push(Param {
                    name,
                    type_hint,
                    default,
                    variadic,
                    is_by_ref: false,
                    visibility: promotion_visibility,
                    is_readonly: promotion_readonly,
                });
                if !self.match_kind(&TokenKind::Comma) {
                    break;
                }
            }
        }
        Ok(params)
    }

    // --- Parsing Expressions (Urutan Precedence dari terendah ke tertinggi) ---

    /// Rakit string interpolasi dari token `InterpolatedString` (placeholder
    /// sederhana dari lexer) menjadi `Expr::InterpolatedString`.
    fn parse_interpolated_string(&mut self, raw: String) -> Result<Expr, String> {
        // `raw` berisi string dengan placeholder `$var` dan `${EXPR:...}`.
        // Parser merakit `InterpolatedString` dari placeholder.
        let mut parts: Vec<Expr> = Vec::new();
        let mut i = 0;
        let mut current_literal = String::new();

        // Iterasi per-CHAR (bukan per-byte) agar UTF-8 multi-byte tidak
        // salah re-encode menjadi Latin-1 (bug: `é` -> "Ã©").
        let chars: Vec<char> = raw.chars().collect();
        while i < chars.len() {
            let c = chars[i];
            if c == '$' && i + 1 < chars.len() {
                let next = chars[i + 1];
                if crate::lexer::Lexer::is_ident_start(next) {
                    // Interpolasi: `$var`
                    if !current_literal.is_empty() {
                        parts.push(Expr::Literal(Literal::String(current_literal)));
                        current_literal = String::new();
                    }
                    i += 1; // skip `$`
                    let start = i;
                    while i < chars.len() && crate::lexer::Lexer::is_ident_continue(chars[i]) {
                        i += 1;
                    }
                    let var_name: String = chars[start..i].iter().collect();
                    if !var_name.is_empty() {
                        parts.push(Expr::Variable(var_name));
                    }
                } else if next == '{' {
                    // Interpolasi: `${EXPR:...}`
                    if !current_literal.is_empty() {
                        parts.push(Expr::Literal(Literal::String(current_literal)));
                        current_literal = String::new();
                    }
                    i += 2; // skip `${`
                    let start = i;
                    while i < chars.len() && chars[i] != '}' {
                        i += 1;
                    }
                    let expr_str: String = chars[start..i].iter().collect();
                    if let Some(expr_content) = expr_str.strip_prefix("EXPR:")
                        && !expr_content.is_empty()
                    {
                        // Parse ekspresi interpolasi
                        let expr = self.parse_expression_from_string(expr_content)?;
                        parts.push(expr);
                    }
                    i += 1; // skip `}`
                } else {
                    current_literal.push(c);
                    i += 1;
                }
            } else {
                current_literal.push(c);
                i += 1;
            }
        }

        if !current_literal.is_empty() {
            parts.push(Expr::Literal(Literal::String(current_literal)));
        }

        if parts.len() == 1
            && let Expr::Literal(Literal::String(s)) = &parts[0]
        {
            return Ok(Expr::Literal(Literal::String(s.clone())));
        }

        Ok(Expr::InterpolatedString(parts))
    }

    /// Parse ekspresi dari string (untuk interpolasi).
    /// Preprocess: tambahkan `$` ke identifier bare (bukan keyword).
    fn parse_expression_from_string(&mut self, s: &str) -> Result<Expr, String> {
        let processed = Self::preprocess_interpolation_expr(s);
        let mut lexer = crate::lexer::Lexer::new(&processed);
        lexer.in_code = true;
        let tokens = lexer.tokenize()?;
        let mut parser = crate::parser::Parser::new(tokens);
        parser.parse_expression()
    }

    /// Tambahkan `$` ke identifier bare di ekspresi interpolasi.
    fn preprocess_interpolation_expr(s: &str) -> String {
        let keywords = [
            "if", "else", "elseif", "while", "for", "foreach", "do", "switch",
            "case", "default", "break", "continue", "return", "function", "fn",
            "class", "interface", "trait", "enum", "extends", "implements",
            "use", "new", "echo", "isset", "empty", "instanceof", "const",
            "global", "static", "public", "private", "protected", "abstract",
            "final", "try", "catch", "finally", "throw", "include", "include_once",
            "require", "require_once", "die", "exit", "true", "false", "null",
            "and", "or", "xor", "not", "as", "yield", "from", "clone", "print",
            "__LINE__", "__FILE__", "__DIR__", "__FUNCTION__", "__CLASS__",
            "__METHOD__", "__NAMESPACE__", "__TRAIT__",
        ];
        let mut out = String::with_capacity(s.len() * 2);
        let chars: Vec<char> = s.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            if c == '$' {
                // Already a variable reference, copy as-is
                out.push('$');
                i += 1;
                while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                    out.push(chars[i]);
                    i += 1;
                }
            } else if c.is_ascii_alphabetic() || c == '_' {
                let start = i;
                while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                let ident: String = chars[start..i].iter().collect();
                // Peek ahead to see if this is a function call (followed by '(')
                let mut j = i;
                while j < chars.len() && chars[j].is_whitespace() {
                    j += 1;
                }
                let is_func_call = j < chars.len() && chars[j] == '(';
                if keywords.contains(&ident.as_str()) || is_func_call {
                    out.push_str(&ident);
                } else {
                    out.push('$');
                    out.push_str(&ident);
                }
            } else {
                out.push(c);
                i += 1;
            }
        }
        out
    }
    /// Dipanggil setelah '(' dikonsumsi; mengembalikan argumen sampai ')'.
    /// Parse and consume PHP 8 attributes: #[Name, Name(args)] — accepted, runtime ignored.
    fn parse_attributes(&mut self) -> Result<Vec<Attribute>, String> {
        let mut attrs = Vec::new();
        while self.match_kind(&TokenKind::AttributeStart) {
            loop {
                let name = self.parse_qualified_name_any("Diharapkan nama atribut")?;
                let args = if self.match_kind(&TokenKind::LParen) {
                    self.parse_call_args()?
                } else {
                    Vec::new()
                };
                attrs.push(Attribute { name, args });
                if !self.match_kind(&TokenKind::Comma) { break; }
            }
            self.expect(&TokenKind::RBracket, "Diharapkan ']' penutup atribut")?;
        }
        Ok(attrs)
    }

    fn parse_call_args(&mut self) -> Result<Vec<Arg>, String> {
        let mut args = Vec::new();
        if !self.check(&TokenKind::RParen) {
            loop {
                if self.match_kind(&TokenKind::Ellipsis) {
                    // first-class callable syntax: f(...) — ellipsis immediately before ')'
                    if self.check(&TokenKind::RParen) && args.is_empty() {
                        self.advance(); // ')'
                        return Ok(vec![Arg { name: None, value: Expr::Spread(Box::new(Expr::Literal(Literal::Null))) }]);
                    }
                    args.push(Arg { name: None, value: Expr::Spread(Box::new(self.parse_expression()?)) });
                } else {
                    // named arg: identifier ':' expr (but not class-const-like cases; keep conservative)
                    let named = if let TokenKind::Identifier(name) = self.peek().kind.clone() {
                        // lookahead: Identifier followed by Colon is a named arg
                        if matches!(self.tokens.get(self.pos + 1).map(|t| &t.kind), Some(TokenKind::Colon)) {
                            Some(name)
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    if let Some(name) = named {
                        self.advance(); // identifier
                        self.advance(); // ':'
                        let value = self.parse_expression()?;
                        args.push(Arg { name: Some(name), value });
                    } else {
                        args.push(Arg { name: None, value: self.parse_expression()? });
                    }
                }
                if !self.match_kind(&TokenKind::Comma) {
                    break;
                }
            }
        }
        self.expect(&TokenKind::RParen, "Diharapkan ')' setelah argumen")?;
        Ok(args)
    }

    fn is_first_class_callable(args: &[Arg]) -> bool {
        args.len() == 1 && matches!(&args[0], Arg { name: None, value: Expr::Spread(inner) } if matches!(inner.as_ref(), Expr::Literal(Literal::Null)))
    }

    /// `function ($x) use ($tax) { ... }` sebagai ekspresi.
    fn parse_closure(&mut self) -> Result<Expr, String> {
        self.advance(); // lewati 'function'
        self.expect(&TokenKind::LParen, "Diharapkan '(' setelah 'function'")?;
        let params = self.parse_param_list()?;
        self.expect(&TokenKind::RParen, "Diharapkan ')' setelah parameter closure")?;

        let mut uses = Vec::new();
        if self.match_kind(&TokenKind::Use) {
            self.expect(&TokenKind::LParen, "Diharapkan '(' setelah 'use'")?;
            if !self.check(&TokenKind::RParen) {
                loop {
                    uses.push(self.expect_variable("Diharapkan variabel pada 'use (...)'")?);
                    if !self.match_kind(&TokenKind::Comma) {
                        break;
                    }
                }
            }
            self.expect(&TokenKind::RParen, "Diharapkan ')' setelah daftar 'use'")?;
        }

        let body = self.parse_block()?;
        Ok(Expr::Closure {
            params,
            uses,
            body,
        })
    }

    fn parse_expression(&mut self) -> Result<Expr, String> {
        self.parse_assignment()
    }

    fn parse_assignment(&mut self) -> Result<Expr, String> {
        let expr = self.parse_null_coalesce_assign()?;

        // Handle compound assignment operators (+=, -=, *=, /=, %=, .=)
        let compound_op = if self.match_kind(&TokenKind::PlusEqual) {
            Some(CompoundAssignOp::Plus)
        } else if self.match_kind(&TokenKind::MinusEqual) {
            Some(CompoundAssignOp::Minus)
        } else if self.match_kind(&TokenKind::MulEqual) {
            Some(CompoundAssignOp::Mul)
        } else if self.match_kind(&TokenKind::DivEqual) {
            Some(CompoundAssignOp::Div)
        } else if self.match_kind(&TokenKind::ModEqual) {
            Some(CompoundAssignOp::Mod)
        } else if self.match_kind(&TokenKind::DotEqual) {
            Some(CompoundAssignOp::Concat)
        } else {
            None
        };

        if let Some(op) = compound_op {
            let line = self.previous().line;
            let value = self.parse_assignment()?;
            match expr {
                Expr::Variable(_)
                | Expr::IndexAccess { .. }
                | Expr::MemberAccess { .. }
                | Expr::StaticAccess { .. } => {
                    return Ok(Expr::CompoundAssign {
                        target: Box::new(expr),
                        op,
                        value: Box::new(value),
                    });
                }
                _ => {
                    return Err(format!(
                        "[Parser Error] Baris {}: Target compound assignment tidak valid",
                        line
                    ));
                }
            }
        }

        if self.match_kind(&TokenKind::Assign) {
            let line = self.previous().line;
            let value = self.parse_assignment()?;
            match expr {
                Expr::Array(entries) => {
                    let mut targets = Vec::with_capacity(entries.len());
                    for entry in entries {
                        match entry.value {
                            Expr::Variable(name) => targets.push(ArrayPatternEntry {
                                key: entry.key,
                                target: name,
                            }),
                            _ => {
                                return Err(format!(
                                    "[Parser Error] Baris {}: Target destructuring harus berupa variabel",
                                    line
                                ));
                            }
                        }
                    }
                    return Ok(Expr::ArrayDestructure {
                        targets,
                        value: Box::new(value),
                    });
                }
                Expr::Variable(_)
                | Expr::IndexAccess { .. }
                | Expr::MemberAccess { .. }
                | Expr::StaticAccess { .. } => {
                    return Ok(Expr::Assign {
                        target: Box::new(expr),
                        value: Box::new(value),
                    });
                }
                _ => {
                    return Err(format!(
                        "[Parser Error] Baris {}: Target assignment tidak valid",
                        line
                    ));
                }
            }
        }

        Ok(expr)
    }

    fn parse_null_coalesce_assign(&mut self) -> Result<Expr, String> {
        let expr = self.parse_ternary()?;

        if self.match_kind(&TokenKind::NullCoalesceAssign) {
            let line = self.previous().line;
            let value = self.parse_null_coalesce_assign()?;
            match expr {
                Expr::Variable(_)
                | Expr::IndexAccess { .. }
                | Expr::MemberAccess { .. }
                | Expr::StaticAccess { .. } => {
                    return Ok(Expr::CompoundAssign {
                        target: Box::new(expr),
                        op: CompoundAssignOp::Coalesce,
                        value: Box::new(value),
                    });
                }
                _ => {
                    return Err(format!(
                        "[Parser Error] Baris {}: Target ??= assignment tidak valid",
                        line
                    ));
                }
            }
        }

        Ok(expr)
    }

    fn parse_ternary(&mut self) -> Result<Expr, String> {
        let expr = self.parse_elvis()?;

        if self.match_kind(&TokenKind::Ternary) {
            let then_expr = self.parse_expression()?;
            self.expect(&TokenKind::Colon, "Diharapkan ':' setelah ekspresi then")?;
            let else_expr = self.parse_ternary()?;
            return Ok(Expr::Ternary {
                condition: Box::new(expr),
                then_expr: Box::new(then_expr),
                else_expr: Box::new(else_expr),
            });
        }

        Ok(expr)
    }

    fn parse_elvis(&mut self) -> Result<Expr, String> {
        let expr = self.parse_null_coalesce()?;

        if self.match_kind(&TokenKind::Elvis) {
            let right = self.parse_elvis()?;
            return Ok(Expr::Elvis {
                left: Box::new(expr),
                right: Box::new(right),
            });
        }

        Ok(expr)
    }

    fn parse_null_coalesce(&mut self) -> Result<Expr, String> {
        let mut expr = self.parse_or()?;

        while self.match_kind(&TokenKind::NullCoalesce) {
            let right = self.parse_or()?;
            expr = Expr::NullCoalesce {
                left: Box::new(expr),
                right: Box::new(right),
            };
        }

        Ok(expr)
    }

    fn parse_or(&mut self) -> Result<Expr, String> {
        let mut expr = self.parse_and()?;
        while self.match_kind(&TokenKind::Or) {
            let right = self.parse_and()?;
            expr = Expr::Binary {
                left: Box::new(expr),
                op: BinaryOp::Or,
                right: Box::new(right),
            };
        }
        Ok(expr)
    }

    fn parse_and(&mut self) -> Result<Expr, String> {
        let mut expr = self.parse_equality()?;
        while self.match_kind(&TokenKind::And) {
            let right = self.parse_equality()?;
            expr = Expr::Binary {
                left: Box::new(expr),
                op: BinaryOp::And,
                right: Box::new(right),
            };
        }
        Ok(expr)
    }

    fn parse_equality(&mut self) -> Result<Expr, String> {
        let mut expr = self.parse_comparison()?;
        loop {
            let op = if self.match_kind(&TokenKind::Eq) {
                BinaryOp::Eq
            } else if self.match_kind(&TokenKind::StrictEq) {
                BinaryOp::StrictEq
            } else if self.match_kind(&TokenKind::NotEq) {
                BinaryOp::NotEq
            } else if self.match_kind(&TokenKind::StrictNotEq) {
                BinaryOp::StrictNotEq
            } else {
                break;
            };
            let right = self.parse_comparison()?;
            expr = Expr::Binary {
                left: Box::new(expr),
                op,
                right: Box::new(right),
            };
        }
        Ok(expr)
    }

    fn parse_comparison(&mut self) -> Result<Expr, String> {
        let mut expr = self.parse_spaceship()?;
        loop {
            let op = if self.match_kind(&TokenKind::Lt) {
                BinaryOp::Lt
            } else if self.match_kind(&TokenKind::Gt) {
                BinaryOp::Gt
            } else if self.match_kind(&TokenKind::LtEq) {
                BinaryOp::LtEq
            } else if self.match_kind(&TokenKind::GtEq) {
                BinaryOp::GtEq
            } else if self.match_kind(&TokenKind::Instanceof) {
                let class_name = self.parse_qualified_name_any("Diharapkan nama class setelah 'instanceof'")?;
                return Ok(Expr::Instanceof {
                    object: Box::new(expr),
                    class_name,
                });
            } else {
                break;
            };
            let right = self.parse_spaceship()?;
            expr = Expr::Binary {
                left: Box::new(expr),
                op,
                right: Box::new(right),
            };
        }
        Ok(expr)
    }

    fn parse_spaceship(&mut self) -> Result<Expr, String> {
        let mut expr = self.parse_term()?;
        while self.match_kind(&TokenKind::Spaceship) {
            let right = self.parse_term()?;
            expr = Expr::Binary {
                left: Box::new(expr),
                op: BinaryOp::Spaceship,
                right: Box::new(right),
            };
        }
        Ok(expr)
    }

    fn parse_power(&mut self) -> Result<Expr, String> {
        let mut expr = self.parse_factor()?;
        while self.match_kind(&TokenKind::Power) {
            let right = self.parse_factor()?;
            expr = Expr::Binary {
                left: Box::new(expr),
                op: BinaryOp::Power,
                right: Box::new(right),
            };
        }
        Ok(expr)
    }

    fn parse_term(&mut self) -> Result<Expr, String> {
        let mut expr = self.parse_power()?;
        loop {
            let op = if self.match_kind(&TokenKind::Plus) {
                BinaryOp::Add
            } else if self.match_kind(&TokenKind::Minus) {
                BinaryOp::Sub
            } else if self.match_kind(&TokenKind::Dot) {
                BinaryOp::Concat
            } else {
                break;
            };
            let right = self.parse_factor()?;
            expr = Expr::Binary {
                left: Box::new(expr),
                op,
                right: Box::new(right),
            };
        }
        Ok(expr)
    }

    fn parse_factor(&mut self) -> Result<Expr, String> {
        let mut expr = self.parse_unary()?;
        loop {
            let op = if self.match_kind(&TokenKind::Star) {
                BinaryOp::Mul
            } else if self.match_kind(&TokenKind::Slash) {
                BinaryOp::Div
            } else if self.match_kind(&TokenKind::Percent) {
                BinaryOp::Mod
            } else {
                break;
            };
            let right = self.parse_unary()?;
            expr = Expr::Binary {
                left: Box::new(expr),
                op,
                right: Box::new(right),
            };
        }
        Ok(expr)
    }

    fn parse_unary(&mut self) -> Result<Expr, String> {
        if self.match_kind(&TokenKind::Bang) {
            let right = self.parse_unary()?;
            return Ok(Expr::Unary {
                op: UnaryOp::Not,
                right: Box::new(right),
            });
        }
        if self.match_kind(&TokenKind::Minus) {
            let right = self.parse_unary()?;
            return Ok(Expr::Unary {
                op: UnaryOp::Negate,
                right: Box::new(right),
            });
        }
        if self.match_kind(&TokenKind::At) {
            let right = self.parse_unary()?;
            return Ok(Expr::ErrorSuppress(Box::new(right)));
        }
        if self.match_kind(&TokenKind::Clone) {
            let target = self.parse_unary()?;
            return Ok(Expr::Clone(Box::new(target)));
        }
        if self.match_kind(&TokenKind::Increment) {
            let target = self.parse_unary()?;
            return Ok(Expr::PreIncrement(Box::new(target)));
        }
        if self.match_kind(&TokenKind::Decrement) {
            let target = self.parse_unary()?;
            return Ok(Expr::PreDecrement(Box::new(target)));
        }
        if self.match_kind(&TokenKind::LParen) {
            // Check if this is a cast: (type)expr
            let cast_type = match self.peek().kind {
                TokenKind::IntType => Some("int".to_string()),
                TokenKind::FloatType => Some("float".to_string()),
                TokenKind::StringType => Some("string".to_string()),
                TokenKind::BoolType => Some("bool".to_string()),
                TokenKind::ArrayType => Some("array".to_string()),
                TokenKind::ObjectType => Some("object".to_string()),
                _ => None,
            };
            if let Some(type_name) = cast_type {
                self.advance();
                self.expect(&TokenKind::RParen, "Diharapkan ')' setelah tipe cast")?;
                let expr = self.parse_unary()?;
                return Ok(Expr::Cast {
                    target_type: type_name,
                    expr: Box::new(expr),
                });
            }
            // Not a cast, treat as grouping
            let expr = self.parse_expression()?;
            self.expect(&TokenKind::RParen, "Diharapkan ')' setelah ekspresi")?;
            Ok(self.parse_postfix(expr)?)
        } else {
            let primary = self.parse_primary()?;
            self.parse_postfix(primary)
        }
    }

    fn parse_postfix(&mut self, mut expr: Expr) -> Result<Expr, String> {
        let mut nullsafe_chain = false;
        loop {
            if self.match_kind(&TokenKind::Increment) {
                expr = Expr::PostIncrement(Box::new(expr));
            } else if self.match_kind(&TokenKind::Decrement) {
                expr = Expr::PostDecrement(Box::new(expr));
            } else if self.match_kind(&TokenKind::LBracket) {
                let index = if self.check(&TokenKind::RBracket) {
                    None
                } else {
                    Some(Box::new(self.parse_expression()?))
                };
                self.expect(&TokenKind::RBracket, "Diharapkan ']' setelah indeks array")?;
                expr = Expr::IndexAccess {
                    target: Box::new(expr),
                    index,
                };
            } else if self.match_kind(&TokenKind::ThinArrow) {
                let member =
                    self.expect_identifier("Diharapkan nama properti atau method setelah '->'")?;
                if self.match_kind(&TokenKind::LParen) {
                    let args = self.parse_call_args()?;
                    if Self::is_first_class_callable(&args) {
                        expr = Expr::ClosureFromMethod { object: Box::new(expr), method: member };
                    } else if nullsafe_chain {
                        expr = Expr::NullsafeMethodCall { object: Box::new(expr), method: member, args };
                    } else {
                        expr = Expr::MethodCall { object: Box::new(expr), method: member, args };
                    }
                } else if nullsafe_chain {
                    expr = Expr::NullsafeMemberAccess { object: Box::new(expr), member };
                } else {
                    expr = Expr::MemberAccess { object: Box::new(expr), member };
                }
            } else if self.match_kind(&TokenKind::NullsafeArrow) {
                nullsafe_chain = true;
                let member =
                    self.expect_identifier("Diharapkan nama properti atau method setelah '?->'")?;
                if self.match_kind(&TokenKind::LParen) {
                    let args = self.parse_call_args()?;
                    expr = Expr::NullsafeMethodCall { object: Box::new(expr), method: member, args };
                } else {
                    expr = Expr::NullsafeMemberAccess { object: Box::new(expr), member };
                }
            } else {
                break;
            }
        }

        Ok(expr)
    }

    fn parse_primary(&mut self) -> Result<Expr, String> {
        let token = self.peek().clone();
        match token.kind {
            TokenKind::IntLit(v) => {
                self.advance();
                Ok(Expr::Literal(Literal::Int(v)))
            }
            TokenKind::FloatLit(v) => {
                self.advance();
                Ok(Expr::Literal(Literal::Float(v)))
            }
            TokenKind::StringLit(v) => {
                self.advance();
                Ok(Expr::Literal(Literal::String(v)))
            }
            TokenKind::InterpolatedString(raw) => {
                self.advance();
                self.parse_interpolated_string(raw)
            }
            TokenKind::True => {
                self.advance();
                Ok(Expr::Literal(Literal::Bool(true)))
            }
            TokenKind::False => {
                self.advance();
                Ok(Expr::Literal(Literal::Bool(false)))
            }
            TokenKind::Null => {
                self.advance();
                Ok(Expr::Literal(Literal::Null))
            }
            TokenKind::Variable(name) => {
                self.advance();
                if self.match_kind(&TokenKind::LParen) {
                    let args = self.parse_call_args()?;
                    return Ok(Expr::DynamicCall {
                        callee: Box::new(Expr::Variable(name)),
                        args,
                    });
                }
                Ok(Expr::Variable(name))
            }
            TokenKind::Throw => {
                self.advance();
                let expr = self.parse_expression()?;
                Ok(Expr::Throw(Box::new(expr)))
            }
            TokenKind::New => {
                self.advance();
                if self.match_kind(&TokenKind::Class) {
                    // Anonymous class: `new class extends Parent implements I { ... }`
                    let parent = if self.match_kind(&TokenKind::Extends) {
                        Some(self.expect_identifier("Diharapkan nama parent class setelah 'extends'")?)
                    } else {
                        None
                    };
                    let interfaces = if self.match_kind(&TokenKind::Implements) {
                        self.parse_identifier_list()?
                    } else {
                        Vec::new()
                    };
                    self.expect(&TokenKind::LBrace, "Diharapkan '{' pembuka body class anonim")?;
                    let mut properties = Vec::new();
                    let mut methods = Vec::new();
                    while !self.check(&TokenKind::RBrace) && !self.is_at_end() {
                        let mut visibility = Visibility::Public;
                        let mut is_static = false;
                        let mut is_abstract = false;
                        let mut is_final = false;
                        let mut is_readonly = false;
                        loop {
                            if self.match_kind(&TokenKind::Public) { visibility = Visibility::Public; continue; }
                            if self.match_kind(&TokenKind::Private) { visibility = Visibility::Private; continue; }
                            if self.match_kind(&TokenKind::Protected) { visibility = Visibility::Protected; continue; }
                            if self.match_kind(&TokenKind::Static) { is_static = true; continue; }
                            if self.match_kind(&TokenKind::Abstract) { is_abstract = true; continue; }
                            if self.match_kind(&TokenKind::Final) { is_final = true; continue; }
                            if self.match_kind(&TokenKind::Readonly) { is_readonly = true; continue; }
                            break;
                        }
                        if self.match_kind(&TokenKind::Function) {
                            let method_name =
                                self.expect_identifier("Diharapkan nama method setelah 'function'")?;
                            self.expect(&TokenKind::LParen, "Diharapkan '(' setelah nama method")?;
                            let params = self.parse_param_list()?;
                            self.expect(&TokenKind::RParen, "Diharapkan ')' setelah parameter method")?;
                            let return_type = if self.match_kind(&TokenKind::Colon) {
                                self.parse_type_hint()?
                            } else {
                                None
                            };
                            let body = if is_abstract && self.match_kind(&TokenKind::Semicolon) {
                                Vec::new()
                            } else {
                                self.parse_block()?
                            };
                            methods.push(MethodDecl {
                                name: method_name,
                                visibility,
                                is_static,
                                is_abstract,
                                is_final,
                                is_readonly,
                                type_hint: None,
                                return_type,
                                params,
                                body,
                            });
                        } else if matches!(self.peek().kind, TokenKind::Variable(_)) {
                            let prop_name = self.expect_variable("Diharapkan nama properti ($prop)")?;
                            let default = if self.match_kind(&TokenKind::Assign) {
                                Some(self.parse_expression()?)
                            } else {
                                None
                            };
                            self.expect(&TokenKind::Semicolon, "Diharapkan ';' setelah deklarasi properti")?;
                            properties.push(PropertyDecl {
                                name: prop_name,
                                visibility,
                                is_static,
                                is_readonly,
                                type_hint: None,
                                default,
                            });
                        } else {
                            let tok = self.peek();
                            return Err(format!(
                                "[Parser Error] Baris {}: Deklarasi tidak valid di dalam class anonim",
                                tok.line
                            ));
                        }
                    }
                    self.expect(&TokenKind::RBrace, "Diharapkan '}' penutup class anonim")?;
                    Ok(Expr::AnonymousClass {
                        parent,
                        interfaces,
                        properties,
                        methods,
                    })
                } else {
                    let class_name =
                        self.parse_qualified_name_any("Diharapkan nama class setelah 'new'")?;
                    let args = if self.match_kind(&TokenKind::LParen) {
                        self.parse_call_args()?
                    } else {
                        Vec::new()
                    };
                    Ok(Expr::New { class_name, args })
                }
            }
            TokenKind::Backslash => {
                // Fully-qualified name: \Foo\Bar::m() or new \Foo\Bar
                let name = self.parse_qualified_name_any("Diharapkan nama setelah '\\'")?;
                // prepend backslash marker (parse_qualified_name_any already did it via leading)
                if self.match_kind(&TokenKind::DoubleColon) {
                    if matches!(self.peek().kind, TokenKind::Variable(_)) {
                        let prop_name =
                            self.expect_variable("Diharapkan nama properti statis setelah '::'")?;
                        Ok(Expr::StaticAccess {
                            class_name: name,
                            member: prop_name,
                        })
                    } else {
                        let member_name =
                            self.expect_identifier("Diharapkan nama member statis setelah '::'")?;
                        if self.match_kind(&TokenKind::LParen) {
                            let args = self.parse_call_args()?;
                            if Self::is_first_class_callable(&args) {
                                Ok(Expr::ClosureFromStatic { class_name: name.clone(), method: member_name })
                            } else {
                                Ok(Expr::StaticCall {
                                    class_name: name,
                                    method: member_name,
                                    args,
                                })
                            }
                        } else {
                            Ok(Expr::StaticAccess {
                                class_name: name,
                                member: member_name,
                            })
                        }
                    }
                } else if self.match_kind(&TokenKind::LParen) {
                    let args = self.parse_call_args()?;
                    Ok(Expr::Call { callee: name, args })
                } else {
                    Ok(Expr::ConstantAccess(name))
                }
            }
            TokenKind::Identifier(name) => {
                let line = self.peek().line;
                self.advance();
                if self.match_kind(&TokenKind::DoubleColon) {
                    if matches!(self.peek().kind, TokenKind::Variable(_)) {
                        let prop_name =
                            self.expect_variable("Diharapkan nama properti statis setelah '::'")?;
                        Ok(Expr::StaticAccess {
                            class_name: name,
                            member: prop_name,
                        })
                    } else {
                        let member_name =
                            self.expect_identifier("Diharapkan nama member statis setelah '::'")?;
                        if self.match_kind(&TokenKind::LParen) {
                            let args = self.parse_call_args()?;
                            if Self::is_first_class_callable(&args) {
                                Ok(Expr::ClosureFromStatic { class_name: name.clone(), method: member_name })
                            } else {
                                Ok(Expr::StaticCall {
                                    class_name: name,
                                    method: member_name,
                                    args,
                                })
                            }
                        } else {
                            Ok(Expr::StaticAccess {
                                class_name: name,
                                member: member_name,
                            })
                        }
                    }
                } else if self.match_kind(&TokenKind::LParen) {
                    let args = self.parse_call_args()?;
                    if Self::is_first_class_callable(&args) {
                        Ok(Expr::ClosureFromFunction(name))
                    } else {
                        Ok(Expr::Call { callee: name, args })
                    }
                } else if name == "__LINE__" {
                    Ok(Expr::Literal(Literal::Int(line as i64)))
                } else {
                    Ok(Expr::ConstantAccess(name))
                }
            }
            TokenKind::Static => {
                self.advance();
                if self.match_kind(&TokenKind::DoubleColon) {
                    if matches!(self.peek().kind, TokenKind::Variable(_)) {
                        let prop_name =
                            self.expect_variable("Diharapkan nama properti statis setelah '::'")?;
                        Ok(Expr::StaticAccess {
                            class_name: "static".to_string(),
                            member: prop_name,
                        })
                    } else {
                        let member_name =
                            self.expect_identifier("Diharapkan nama member statis setelah '::'")?;
                        if self.match_kind(&TokenKind::LParen) {
                            let args = self.parse_call_args()?;
                            Ok(Expr::StaticCall {
                                class_name: "static".to_string(),
                                method: member_name,
                                args,
                            })
                        } else {
                            Ok(Expr::StaticAccess {
                                class_name: "static".to_string(),
                                member: member_name,
                            })
                        }
                    }
                } else {
                    Ok(Expr::ConstantAccess("static".to_string()))
                }
            }
            TokenKind::Function => self.parse_closure(),
            TokenKind::LBracket => self.parse_array_literal(),
            TokenKind::Match => self.parse_match(),
            TokenKind::Fn => self.parse_arrow_fn(),
            TokenKind::LParen => {
                self.advance();
                let expr = self.parse_expression()?;
                self.expect(&TokenKind::RParen, "Diharapkan ')' setelah ekspresi")?;
                Ok(expr)
            }
            TokenKind::Include => {
                self.advance();
                let path = self.parse_expression()?;
                Ok(Expr::Include {
                    kind: IncludeKind::Include,
                    path: Box::new(path),
                })
            }
            TokenKind::IncludeOnce => {
                self.advance();
                let path = self.parse_expression()?;
                Ok(Expr::Include {
                    kind: IncludeKind::IncludeOnce,
                    path: Box::new(path),
                })
            }
            TokenKind::Require => {
                self.advance();
                let path = self.parse_expression()?;
                Ok(Expr::Include {
                    kind: IncludeKind::Require,
                    path: Box::new(path),
                })
            }
            TokenKind::RequireOnce => {
                self.advance();
                let path = self.parse_expression()?;
                Ok(Expr::Include {
                    kind: IncludeKind::RequireOnce,
                    path: Box::new(path),
                })
            }
            TokenKind::Die => {
                self.advance();
                if self.match_kind(&TokenKind::LParen) {
                    let msg = if self.check(&TokenKind::RParen) {
                        None
                    } else {
                        Some(Box::new(self.parse_expression()?))
                    };
                    self.expect(&TokenKind::RParen, "Diharapkan ')' setelah die/exit")?;
                    Ok(Expr::Die(msg))
                } else {
                    Ok(Expr::Die(None))
                }
            }
            TokenKind::Isset => {
                self.advance();
                self.expect(&TokenKind::LParen, "Diharapkan '(' setelah 'isset'")?;
                let mut args = Vec::new();
                if !self.check(&TokenKind::RParen) {
                    loop {
                        args.push(self.parse_expression()?);
                        if !self.match_kind(&TokenKind::Comma) {
                            break;
                        }
                    }
                }
                self.expect(&TokenKind::RParen, "Diharapkan ')' setelah argumen isset")?;
                Ok(Expr::Isset(args))
            }
            TokenKind::Empty => {
                self.advance();
                self.expect(&TokenKind::LParen, "Diharapkan '(' setelah 'empty'")?;
                let target = self.parse_expression()?;
                self.expect(&TokenKind::RParen, "Diharapkan ')' setelah argumen empty")?;
                Ok(Expr::Empty(Box::new(target)))
            }
            _ => Err(format!(
                "[Parser Error] Baris {}: Token tidak terduga {:?}",
                token.line, token.kind
            )),
        }
    }

    fn parse_array_literal(&mut self) -> Result<Expr, String> {
        self.advance(); // lewati '['
        let mut entries = Vec::new();

        while !self.check(&TokenKind::RBracket) && !self.is_at_end() {
            let first = self.parse_expression()?;
            if self.match_kind(&TokenKind::Arrow) {
                let value = self.parse_expression()?;
                entries.push(ArrayEntry {
                    key: Some(first),
                    value,
                });
            } else {
                entries.push(ArrayEntry {
                    key: None,
                    value: first,
                });
            }

            if !self.match_kind(&TokenKind::Comma) {
                break;
            }
        }

        self.expect(&TokenKind::RBracket, "Diharapkan ']' penutup array")?;
        Ok(Expr::Array(entries))
    }

    fn parse_match(&mut self) -> Result<Expr, String> {
        self.advance(); // lewati 'match'
        self.expect(&TokenKind::LParen, "Diharapkan '(' setelah 'match'")?;
        let subject = self.parse_expression()?;
        self.expect(&TokenKind::RParen, "Diharapkan ')' setelah subjek 'match'")?;
        self.expect(&TokenKind::LBrace, "Diharapkan '{' untuk blok 'match'")?;

        let mut arms = Vec::new();
        while !self.check(&TokenKind::RBrace) && !self.is_at_end() {
            let patterns = if self.check(&TokenKind::Default) {
                self.advance();
                None
            } else {
                Some(self.parse_match_patterns()?)
            };

            self.expect(&TokenKind::Arrow, "Diharapkan '=>' pada lengan 'match'")?;
            let body = self.parse_expression()?;
            arms.push(MatchArm { patterns, body });

            if !self.match_kind(&TokenKind::Comma) {
                break;
            }
        }

        self.expect(&TokenKind::RBrace, "Diharapkan '}' penutup 'match'")?;
        Ok(Expr::Match {
            subject: Box::new(subject),
            arms,
        })
    }

    fn parse_match_patterns(&mut self) -> Result<Vec<Expr>, String> {
        let mut patterns = vec![self.parse_expression()?];
        while self.match_kind(&TokenKind::Comma) {
            // Cegah trailing comma sebelum =>
            if self.check(&TokenKind::Arrow) {
                break;
            }
            patterns.push(self.parse_expression()?);
        }
        Ok(patterns)
    }

    fn parse_arrow_fn(&mut self) -> Result<Expr, String> {
        self.advance(); // lewati 'fn'
        self.expect(&TokenKind::LParen, "Diharapkan '(' setelah 'fn'")?;
        let params = self.parse_param_list()?;
        self.expect(&TokenKind::RParen, "Diharapkan ')' setelah parameter 'fn'")?;
        self.expect(&TokenKind::Arrow, "Diharapkan '=>' pada arrow function")?;
        let body = self.parse_expression()?;

        Ok(Expr::ArrowFn {
            params,
            body: Box::new(body),
        })
    }

    // --- Helper Navigasi Token ---

    fn consume_semicolon(&mut self) -> Result<(), String> {
        // Di PHP, statement terakhir tepat sebelum tag penutup ?> tidak wajib memakai ';'
        if self.is_at_end() || matches!(self.peek().kind, TokenKind::RawHtml(_)) {
            return Ok(());
        }
        self.expect(&TokenKind::Semicolon, "Diharapkan ';' di akhir statement")?;
        Ok(())
    }

    fn expect(&mut self, expected: &TokenKind, msg: &str) -> Result<Token, String> {
        if self.check(expected) {
            Ok(self.advance())
        } else {
            let tok = self.peek();
            Err(format!(
                "[Parser Error] Baris {}: {} (ditemukan {:?})",
                tok.line, msg, tok.kind
            ))
        }
    }

    fn expect_variable(&mut self, msg: &str) -> Result<String, String> {
        let tok = self.peek().clone();
        if let TokenKind::Variable(name) = tok.kind {
            self.advance();
            Ok(name)
        } else {
            Err(format!(
                "[Parser Error] Baris {}: {} (ditemukan {:?})",
                tok.line, msg, tok.kind
            ))
        }
    }

    fn expect_identifier(&mut self, msg: &str) -> Result<String, String> {
        let tok = self.peek().clone();
        if let TokenKind::Identifier(name) = tok.kind {
            self.advance();
            Ok(name)
        } else {
            Err(format!(
                "[Parser Error] Baris {}: {} (ditemukan {:?})",
                tok.line, msg, tok.kind
            ))
        }
    }

    fn match_kind(&mut self, kind: &TokenKind) -> bool {
        if self.check(kind) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn check(&self, kind: &TokenKind) -> bool {
        if self.is_at_end() {
            return false;
        }
        std::mem::discriminant(&self.peek().kind) == std::mem::discriminant(kind)
    }

    fn advance(&mut self) -> Token {
        if !self.is_at_end() {
            self.pos += 1;
        }
        self.previous()
    }

    fn is_at_end(&self) -> bool {
        self.peek().kind == TokenKind::Eof
    }

    fn peek(&self) -> &Token {
        &self.tokens[self.pos]
    }

    fn previous(&self) -> Token {
        self.tokens[self.pos - 1].clone()
    }
}


