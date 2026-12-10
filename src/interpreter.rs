use crate::ast::{
    BinaryOp, CompoundAssignOp, Expr, IncludeKind, Literal, MethodDecl, MethodSignature, Param,
    PropertyDecl, Stmt, UnaryOp,
};
use crate::lexer::Lexer;
use crate::parser::Parser;
use crate::value::{ArrayKey, RadrArray, RadrEnumCase, RadrObject, Value};
use rusqlite::types::{Value as SqlValue, ValueRef};
use rusqlite::{params_from_iter, Connection};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

enum ControlFlow {
    None,
    Return(Value),
    Throw(Value),
    Exit,
    Break(u32),
    Continue(u32),
}

#[derive(Debug, Clone)]
struct ClassDef {
    _name: String,
    parent: Option<String>,
    interfaces: Vec<String>,
    properties: Vec<PropertyDecl>,
    methods: HashMap<String, MethodDecl>,
}

#[derive(Debug, Clone)]
struct InterfaceDef {
    methods: Vec<MethodSignature>,
}

#[derive(Debug, Clone)]
struct TraitDef {
    properties: Vec<PropertyDecl>,
    methods: Vec<MethodDecl>,
}

#[derive(Debug, Clone)]
struct EnumDef {
    _name: String,
    backed_type: Option<String>,
    cases: Vec<RadrEnumCase>,
    methods: HashMap<String, MethodDecl>,
}

pub struct Interpreter {
    scopes: Vec<HashMap<String, Value>>,
    functions: HashMap<String, Value>,
    classes: HashMap<String, ClassDef>,
    interfaces: HashMap<String, InterfaceDef>,
    traits: HashMap<String, TraitDef>,
    enums: HashMap<String, EnumDef>,
    static_props: HashMap<(String, String), Value>,
    class_constants: HashMap<(String, String), Value>,
    global_constants: HashMap<String, Value>,
    /// Nama variabel yang di-`global`-kan pada frame fungsi saat ini.
    global_bindings: Vec<HashSet<String>>,
    class_stack: Vec<String>,
    db_connections: HashMap<i64, Connection>,
    next_db_id: i64,
    current_file: Option<PathBuf>,
    included_files: HashSet<PathBuf>,
    pending_exception: Option<Value>,
    pub response_status: u16,
    pub response_headers: Vec<(String, String)>,
    pub output: String,
}

fn plain_params(names: &[&str]) -> Vec<Param> {
    names
        .iter()
        .map(|n| Param {
            name: n.to_string(),
            default: None,
            variadic: false,
        })
        .collect()
}

impl Interpreter {
    pub fn new() -> Self {        let mut interp = Self {
            scopes: vec![HashMap::new()],
            functions: HashMap::new(),
            classes: HashMap::new(),
            interfaces: HashMap::new(),
            traits: HashMap::new(),
            enums: HashMap::new(),
            static_props: HashMap::new(),
            class_constants: HashMap::new(),
            global_constants: HashMap::new(),
            global_bindings: Vec::new(),
            class_stack: Vec::new(),
            db_connections: HashMap::new(),
            next_db_id: 1,
            current_file: None,
            included_files: HashSet::new(),
            pending_exception: None,
            response_status: 200,
            response_headers: Vec::new(),
            output: String::new(),
        };
        interp.register_builtin_exceptions();
        interp
    }

    fn register_builtin_exceptions(&mut self) {
        let mut base_methods = HashMap::new();
        base_methods.insert(
            "__construct".to_string(),
            MethodDecl {
                name: "__construct".to_string(),
                is_static: false,
                params: plain_params(&["message", "code"]),
                body: vec![
                    Stmt::ExprEval(Expr::Assign {
                        target: Box::new(Expr::MemberAccess {
                            object: Box::new(Expr::Variable("this".to_string())),
                            member: "message".to_string(),
                        }),
                        value: Box::new(Expr::Variable("message".to_string())),
                    }),
                    Stmt::ExprEval(Expr::Assign {
                        target: Box::new(Expr::MemberAccess {
                            object: Box::new(Expr::Variable("this".to_string())),
                            member: "code".to_string(),
                        }),
                        value: Box::new(Expr::Variable("code".to_string())),
                    }),
                ],
            },
        );
        base_methods.insert(
            "getMessage".to_string(),
            MethodDecl {
                name: "getMessage".to_string(),
                is_static: false,
                params: Vec::new(),
                body: vec![Stmt::Return(Some(Expr::MemberAccess {
                    object: Box::new(Expr::Variable("this".to_string())),
                    member: "message".to_string(),
                }))],
            },
        );
        base_methods.insert(
            "getCode".to_string(),
            MethodDecl {
                name: "getCode".to_string(),
                is_static: false,
                params: Vec::new(),
                body: vec![Stmt::Return(Some(Expr::MemberAccess {
                    object: Box::new(Expr::Variable("this".to_string())),
                    member: "code".to_string(),
                }))],
            },
        );

        self.classes.insert(
            "Exception".to_string(),
            ClassDef {
                _name: "Exception".to_string(),
                parent: None,
                interfaces: Vec::new(),
                properties: vec![
                    PropertyDecl {
                        name: "message".to_string(),
                        is_static: false,
                        default: Some(Expr::Literal(Literal::String(String::new()))),
                    },
                    PropertyDecl {
                        name: "code".to_string(),
                        is_static: false,
                        default: Some(Expr::Literal(Literal::Int(0))),
                    },
                ],
                methods: base_methods,
            },
        );

        for sub in ["RuntimeException", "InvalidArgumentException", "ValueError"] {
            self.classes.insert(
                sub.to_string(),
                ClassDef {
                    _name: sub.to_string(),
                    parent: Some("Exception".to_string()),
                    interfaces: Vec::new(),
                    properties: Vec::new(),
                    methods: HashMap::new(),
                },
            );
        }
    }

    pub fn set_global(&mut self, name: &str, value: Value) {
        if let Some(global_scope) = self.scopes.first_mut() {
            global_scope.insert(name.to_string(), value);
        }
    }

    pub fn set_current_file(&mut self, path: &Path) {
        if let Ok(canon) = fs::canonicalize(path) {
            self.included_files.insert(canon.clone());
            self.current_file = Some(canon);
        } else {
            self.current_file = Some(path.to_path_buf());
        }
    }

    pub fn run(&mut self, statements: &[Stmt]) -> Result<String, String> {
        for stmt in statements {
            match self.execute_stmt(stmt)? {
                ControlFlow::Return(_) | ControlFlow::Exit => break,
                ControlFlow::Throw(exc) => {
                    return Err(self.format_uncaught_exception(&exc));
                }
                ControlFlow::Break(_) | ControlFlow::Continue(_) => {
                    return Err("[Runtime Error] 'break'/'continue' di luar loop".to_string());
                }
                ControlFlow::None => {}
            }
        }
        Ok(self.output.clone())
    }

    fn execute_stmt(&mut self, stmt: &Stmt) -> Result<ControlFlow, String> {
        match stmt {
            Stmt::RawHtml(html) => {
                self.output.push_str(html);
                Ok(ControlFlow::None)
            }
            Stmt::Echo(exprs) => {
                for expr in exprs {
                    match self.eval_expr(expr) {
                        Ok(val) => self.output.push_str(&val.to_radr_string()),
                        Err(e) if e == "__RADR_THROW__" => {
                            let exc = self.pending_exception.take().unwrap_or(Value::Null);
                            return Ok(ControlFlow::Throw(exc));
                        }
                        Err(e) => return Err(e),
                    }
                }
                Ok(ControlFlow::None)
            }
            Stmt::ExprEval(expr) => {
                if let Expr::Die(msg_opt) = expr {
                    if let Some(msg_expr) = msg_opt {
                        match self.eval_expr(msg_expr) {
                            Ok(val) => self.output.push_str(&val.to_radr_string()),
                            Err(e) if e == "__RADR_THROW__" => {
                                let exc = self.pending_exception.take().unwrap_or(Value::Null);
                                return Ok(ControlFlow::Throw(exc));
                            }
                            Err(e) => return Err(e),
                        }
                    }
                    return Ok(ControlFlow::Exit);
                }
                match self.eval_expr(expr) {
                    Ok(_) => Ok(ControlFlow::None),
                    Err(e) if e == "__RADR_THROW__" => {
                        let exc = self.pending_exception.take().unwrap_or(Value::Null);
                        Ok(ControlFlow::Throw(exc))
                    }
                    Err(e) => Err(e),
                }
            }
            Stmt::If {
                condition,
                then_branch,
                else_if_branches,
                else_branch,
            } => {
                let cond_val = match self.eval_expr(condition) {
                    Ok(v) => v,
                    Err(e) if e == "__RADR_THROW__" => {
                        let exc = self.pending_exception.take().unwrap_or(Value::Null);
                        return Ok(ControlFlow::Throw(exc));
                    }
                    Err(e) => return Err(e),
                };

                if cond_val.is_truthy() {
                    return self.execute_block(then_branch);
                }
                for (elif_cond, elif_body) in else_if_branches {
                    let elif_val = match self.eval_expr(elif_cond) {
                        Ok(v) => v,
                        Err(e) if e == "__RADR_THROW__" => {
                            let exc = self.pending_exception.take().unwrap_or(Value::Null);
                            return Ok(ControlFlow::Throw(exc));
                        }
                        Err(e) => return Err(e),
                    };
                    if elif_val.is_truthy() {
                        return self.execute_block(elif_body);
                    }
                }
                if let Some(else_stmts) = else_branch {
                    return self.execute_block(else_stmts);
                }
                Ok(ControlFlow::None)
            }
            Stmt::While { condition, body } => {
                loop {
                    let cond_val = match self.eval_expr(condition) {
                        Ok(v) => v,
                        Err(e) if e == "__RADR_THROW__" => {
                            let exc = self.pending_exception.take().unwrap_or(Value::Null);
                            return Ok(ControlFlow::Throw(exc));
                        }
                        Err(e) => return Err(e),
                    };
                    if !cond_val.is_truthy() {
                        break;
                    }
                    match self.execute_block(body)? {
                        ControlFlow::None => {}
                        ControlFlow::Continue(1) => {}
                        ControlFlow::Break(1) => break,
                        ControlFlow::Break(n) => return Ok(ControlFlow::Break(n - 1)),
                        ControlFlow::Continue(n) => return Ok(ControlFlow::Continue(n - 1)),
                        other => return Ok(other),
                    }
                }
                Ok(ControlFlow::None)
            }
            Stmt::DoWhile { body, condition } => {
                loop {
                    match self.execute_block(body)? {
                        ControlFlow::None => {}
                        ControlFlow::Continue(1) => {}
                        ControlFlow::Break(1) => break,
                        ControlFlow::Break(n) => return Ok(ControlFlow::Break(n - 1)),
                        ControlFlow::Continue(n) => return Ok(ControlFlow::Continue(n - 1)),
                        other => return Ok(other),
                    }
                    let cond_val = match self.eval_expr(condition) {
                        Ok(v) => v,
                        Err(e) if e == "__RADR_THROW__" => {
                            let exc = self.pending_exception.take().unwrap_or(Value::Null);
                            return Ok(ControlFlow::Throw(exc));
                        }
                        Err(e) => return Err(e),
                    };
                    if !cond_val.is_truthy() {
                        break;
                    }
                }
                Ok(ControlFlow::None)
            }
            Stmt::For {
                init,
                condition,
                update,
                body,
            } => {
                for e in init {
                    self.eval_expr(e)?;
                }
                loop {
                    if let Some(cond) = condition {
                        let cond_val = match self.eval_expr(cond) {
                            Ok(v) => v,
                            Err(e) if e == "__RADR_THROW__" => {
                                let exc = self.pending_exception.take().unwrap_or(Value::Null);
                                return Ok(ControlFlow::Throw(exc));
                            }
                            Err(e) => return Err(e),
                        };
                        if !cond_val.is_truthy() {
                            break;
                        }
                    }
                    match self.execute_block(body)? {
                        ControlFlow::None => {}
                        ControlFlow::Continue(1) => {}
                        ControlFlow::Break(1) => break,
                        ControlFlow::Break(n) => return Ok(ControlFlow::Break(n - 1)),
                        ControlFlow::Continue(n) => return Ok(ControlFlow::Continue(n - 1)),
                        other => return Ok(other),
                    }
                    for e in update {
                        self.eval_expr(e)?;
                    }
                }
                Ok(ControlFlow::None)
            }
            Stmt::Switch { subject, cases } => {
                let subject_val = match self.eval_expr(subject) {
                    Ok(v) => v,
                    Err(e) if e == "__RADR_THROW__" => {
                        let exc = self.pending_exception.take().unwrap_or(Value::Null);
                        return Ok(ControlFlow::Throw(exc));
                    }
                    Err(e) => return Err(e),
                };

                // PHP: `default` hanya dijalankan bila tidak ada `case` yang cocok,
                // dan posisinya tidak memengaruhi urutan pencocokan.
                let mut start: Option<usize> = None;
                let mut default_idx: Option<usize> = None;
                for (i, case) in cases.iter().enumerate() {
                    if case.patterns.is_none() {
                        default_idx.get_or_insert(i);
                        continue;
                    }
                    for pat in case.patterns.as_ref().unwrap() {
                        let pat_val = match self.eval_expr(pat) {
                            Ok(v) => v,
                            Err(e) if e == "__RADR_THROW__" => {
                                let exc = self.pending_exception.take().unwrap_or(Value::Null);
                                return Ok(ControlFlow::Throw(exc));
                            }
                            Err(e) => return Err(e),
                        };
                        if self.is_loose_equal(&subject_val, &pat_val) {
                            start = Some(i);
                            break;
                        }
                    }
                    if start.is_some() {
                        break;
                    }
                }

                let Some(mut idx) = start.or(default_idx) else {
                    return Ok(ControlFlow::None);
                };
                while idx < cases.len() {
                    match self.execute_block(&cases[idx].body)? {
                        ControlFlow::None => {} // fallthrough ke case berikutnya
                        ControlFlow::Break(1) => return Ok(ControlFlow::None),
                        ControlFlow::Break(n) => return Ok(ControlFlow::Break(n - 1)),
                        other => return Ok(other),
                    }
                    idx += 1;
                }
                Ok(ControlFlow::None)
            }
            Stmt::Break(level) => Ok(ControlFlow::Break(level.unwrap_or(1))),
            Stmt::Continue(level) => Ok(ControlFlow::Continue(level.unwrap_or(1))),
            Stmt::Unset(targets) => {
                for target in targets {
                    self.unset_target(target)?;
                }
                Ok(ControlFlow::None)
            }
            Stmt::Const { name, value } => {
                let val = self.eval_expr(value)?;
                self.global_constants.insert(name.clone(), val);
                Ok(ControlFlow::None)
            }
            Stmt::Global(names) => {
                let frame = self
                    .global_bindings
                    .last_mut()
                    .expect("Global binding stack kosong");
                for name in names {
                    frame.insert(name.clone());
                }
                Ok(ControlFlow::None)
            }
            Stmt::ForEach {
                iterable,
                key_var,
                value_var,
                body,
            } => {
                let iter_val = match self.eval_expr(iterable) {
                    Ok(v) => v,
                    Err(e) if e == "__RADR_THROW__" => {
                        let exc = self.pending_exception.take().unwrap_or(Value::Null);
                        return Ok(ControlFlow::Throw(exc));
                    }
                    Err(e) => return Err(e),
                };

                let entries = match iter_val {
                    Value::Array(arr) => arr.entries,
                    _ => return Err("[Runtime Error] Argumen 'foreach' harus berupa array".to_string()),
                };

                for (k, v) in entries {
                    if let Some(k_name) = key_var {
                        let key_val = match k {
                            ArrayKey::Int(i) => Value::Int(i),
                            ArrayKey::Str(s) => Value::String(s),
                        };
                        self.set_var(k_name, key_val);
                    }
                    self.set_var(value_var, v);

                    match self.execute_block(body)? {
                        ControlFlow::None => {}
                        ControlFlow::Continue(1) => continue,
                        ControlFlow::Break(1) => break,
                        ControlFlow::Break(n) => return Ok(ControlFlow::Break(n - 1)),
                        ControlFlow::Continue(n) => return Ok(ControlFlow::Continue(n - 1)),
                        other => return Ok(other),
                    }
                }
                Ok(ControlFlow::None)
            }
            Stmt::Function { name, params, body } => {
                self.functions.insert(
                    name.clone(),
                    Value::UserFunction {
                        params: params.clone(),
                        body: body.clone(),
                    },
                );
                Ok(ControlFlow::None)
            }
            Stmt::Return(expr_opt) => {
                let val = match expr_opt {
                    Some(expr) => match self.eval_expr(expr) {
                        Ok(v) => v,
                        Err(e) if e == "__RADR_THROW__" => {
                            let exc = self.pending_exception.take().unwrap_or(Value::Null);
                            return Ok(ControlFlow::Throw(exc));
                        }
                        Err(e) => return Err(e),
                    },
                    None => Value::Null,
                };
                Ok(ControlFlow::Return(val))
            }
            Stmt::InterfaceDecl { name, methods } => {
                self.interfaces.insert(
                    name.clone(),
                    InterfaceDef {
                        methods: methods.clone(),
                    },
                );
                Ok(ControlFlow::None)
            }
            Stmt::TraitDecl {
                name,
                properties,
                methods,
            } => {
                self.traits.insert(
                    name.clone(),
                    TraitDef {
                        properties: properties.clone(),
                        methods: methods.clone(),
                    },
                );
                Ok(ControlFlow::None)
            }
            Stmt::ClassDecl {
                name,
                parent,
                interfaces,
                traits,
                properties,
                constants,
                methods,
            } => {
                let mut merged_props = Vec::new();
                let mut method_map = HashMap::new();

                for trait_name in traits {
                    let t_def = self.traits.get(trait_name).cloned().ok_or_else(|| {
                        format!("[Fatal Error] Trait '{}' tidak ditemukan", trait_name)
                    })?;
                    merged_props.extend(t_def.properties);
                    for m in t_def.methods {
                        method_map.insert(m.name.clone(), m);
                    }
                }

                merged_props.extend(properties.clone());
                for m in methods {
                    method_map.insert(m.name.clone(), m.clone());
                }

                for prop in &merged_props {
                    if prop.is_static {
                        let init_val = match &prop.default {
                            Some(expr) => self.eval_expr(expr)?,
                            None => Value::Null,
                        };
                        self.static_props
                            .insert((name.clone(), prop.name.clone()), init_val);
                    }
                }

                for (const_name, const_expr) in constants {
                    let val = self.eval_expr(const_expr)?;
                    self.class_constants
                        .insert((name.clone(), const_name.clone()), val);
                }

                self.classes.insert(
                    name.clone(),
                    ClassDef {
                        _name: name.clone(),
                        parent: parent.clone(),
                        interfaces: interfaces.clone(),
                        properties: merged_props,
                        methods: method_map,
                    },
                );

                self.validate_interfaces(name, interfaces)?;
                Ok(ControlFlow::None)
            }
            Stmt::EnumDecl {
                name,
                backed_type,
                interfaces,
                cases,
                methods,
            } => {
                let mut eval_cases = Vec::new();
                for c in cases {
                    let val_opt = match (&backed_type, &c.value) {
                        (Some(expected_type), Some(expr)) => {
                            let v = self.eval_expr(expr)?;
                            let valid = matches!(
                                (expected_type.as_str(), &v),
                                ("string", Value::String(_)) | ("int", Value::Int(_))
                            );
                            if !valid {
                                return Err(format!(
                                    "[Fatal Error] Case '{}::{}' harus bertipe {}",
                                    name, c.name, expected_type
                                ));
                            }
                            Some(Box::new(v))
                        }
                        (Some(_), None) => {
                            return Err(format!(
                                "[Fatal Error] Backed enum '{}::{}' wajib memiliki nilai",
                                name, c.name
                            ));
                        }
                        (None, Some(_)) => {
                            return Err(format!(
                                "[Fatal Error] Pure enum '{}' tidak boleh memiliki nilai pada case '{}'",
                                name, c.name
                            ));
                        }
                        (None, None) => None,
                    };

                    eval_cases.push(RadrEnumCase {
                        enum_name: name.clone(),
                        case_name: c.name.clone(),
                        backed_value: val_opt,
                    });
                }

                let mut method_map = HashMap::new();
                for m in methods {
                    method_map.insert(m.name.clone(), m.clone());
                }

                for iface_name in interfaces {
                    let iface = self.interfaces.get(iface_name).cloned().ok_or_else(|| {
                        format!("[Fatal Error] Interface '{}' tidak ditemukan", iface_name)
                    })?;
                    for sig in &iface.methods {
                        let m = method_map.get(&sig.name).ok_or_else(|| {
                            format!(
                                "[Fatal Error] Enum '{}' harus mengimplementasikan '{}::{}()'",
                                name, iface_name, sig.name
                            )
                        })?;
                        if m.params.len() < sig.params.len() {
                            return Err(format!(
                                "[Fatal Error] Deklarasi '{}::{}()' tidak cocok dengan interface '{}'",
                                name, sig.name, iface_name
                            ));
                        }
                    }
                }

                self.enums.insert(
                    name.clone(),
                    EnumDef {
                        _name: name.clone(),
                        backed_type: backed_type.clone(),
                        cases: eval_cases,
                        methods: method_map,
                    },
                );
                Ok(ControlFlow::None)
            }
            Stmt::Throw(expr) => {
                let exc = match self.eval_expr(expr) {
                    Ok(v) => v,
                    Err(e) if e == "__RADR_THROW__" => {
                        self.pending_exception.take().unwrap_or(Value::Null)
                    }
                    Err(e) => return Err(e),
                };
                Ok(ControlFlow::Throw(exc))
            }
            Stmt::TryCatch {
                try_block,
                catches,
                finally_block,
            } => {
                let mut flow = self.execute_block(try_block)?;

                if let ControlFlow::Throw(ref exc_val) = flow {
                    for clause in catches {
                        if self.matches_exception_types(exc_val, &clause.types) {
                            if let Some(var_name) = &clause.var_name {
                                self.set_var(var_name, exc_val.clone());
                            }
                            flow = self.execute_block(&clause.body)?;
                            break;
                        }
                    }
                }

                if let Some(fin_stmts) = finally_block {
                    let fin_flow = self.execute_block(fin_stmts)?;
                    if !matches!(fin_flow, ControlFlow::None) {
                        return Ok(fin_flow);
                    }
                }

                Ok(flow)
            }
        }
    }

    fn execute_block(&mut self, stmts: &[Stmt]) -> Result<ControlFlow, String> {
        for stmt in stmts {
            match self.execute_stmt(stmt)? {
                ControlFlow::None => {}
                other => return Ok(other),
            }
        }
        Ok(ControlFlow::None)
    }

    // --- Evaluasi Expressions ---

    fn eval_expr(&mut self, expr: &Expr) -> Result<Value, String> {
        match expr {
            Expr::InterpolatedString(parts) => {
                let mut out = String::new();
                for p in parts {
                    let val = self.eval_expr(p)?;
                    out.push_str(&val.to_radr_string());
                }
                Ok(Value::String(out))
            }
            Expr::Literal(lit) => Ok(match lit {
                Literal::Int(i) => Value::Int(*i),
                Literal::Float(f) => Value::Float(*f),
                Literal::String(s) => Value::String(s.clone()),
                Literal::Bool(b) => Value::Bool(*b),
                Literal::Null => Value::Null,
            }),
            Expr::Variable(name) => self.get_var(name),
            Expr::Assign { target, value } => {
                let val = self.eval_expr(value)?;
                self.assign_target(target, val.clone())?;
                Ok(val)
            }
            Expr::Unary { op, right } => {
                let r_val = self.eval_expr(right)?;
                match op {
                    UnaryOp::Not => Ok(Value::Bool(!r_val.is_truthy())),
                    UnaryOp::Negate => match r_val {
                        Value::Int(i) => Ok(Value::Int(-i)),
                        Value::Float(f) => Ok(Value::Float(-f)),
                        _ => Err("[Runtime Error] Operator '-' hanya untuk angka".to_string()),
                    },
                }
            }
            Expr::Binary { left, op, right } => self.eval_binary(left, *op, right),
            Expr::Array(entries) => {
                let mut arr = RadrArray::new();
                for entry in entries {
                    let val = self.eval_expr(&entry.value)?;
                    match &entry.key {
                        Some(k_expr) => {
                            let key = self.eval_expr(k_expr)?.to_array_key()?;
                            arr.set(key, val);
                        }
                        None => arr.push(val),
                    }
                }
                Ok(Value::Array(arr))
            }
            Expr::IndexAccess { target, index } => {
                let target_val = self.eval_expr(target)?;
                let idx_expr = index
                    .as_ref()
                    .ok_or_else(|| "[Runtime Error] Tidak bisa membaca indeks kosong '[]'".to_string())?;
                let key = self.eval_expr(idx_expr)?.to_array_key()?;

                match target_val {
                    Value::Array(arr) => Ok(arr.get(&key).cloned().unwrap_or(Value::Null)),
                    _ => Err("[Runtime Error] Mencoba mengakses indeks pada tipe bukan array".to_string()),
                }
            }
            Expr::Match { subject, arms } => {
                let subj_val = self.eval_expr(subject)?;
                for arm in arms {
                    match &arm.patterns {
                        Some(patterns) => {
                            for pat_expr in patterns {
                                let pat_val = self.eval_expr(pat_expr)?;
                                if self.is_strict_equal(&subj_val, &pat_val) {
                                    return self.eval_expr(&arm.body);
                                }
                            }
                        }
                        None => return self.eval_expr(&arm.body),
                    }
                }
                Err("[Runtime Error] UnhandledMatchError: tidak ada lengan match yang cocok".to_string())
            }
            Expr::ArrowFn { params, body } => Ok(Value::ArrowFn {
                params: params.clone(),
                body: body.clone(),
            }),
            Expr::Closure { params, uses, body } => {
                let mut captured = Vec::with_capacity(uses.len());
                for name in uses {
                    let val = self.get_var(name)?;
                    captured.push((name.clone(), val));
                }
                Ok(Value::Closure {
                    params: params.clone(),
                    captured,
                    body: body.clone(),
                })
            }
            Expr::DynamicCall { callee, args } => {
                let callable = self.eval_expr(callee)?;
                let mut eval_args = Vec::with_capacity(args.len());
                for a in args {
                    self.push_args(a, &mut eval_args)?;
                }
                self.invoke_callable(callable, eval_args)
            }
            Expr::Spread(inner) => self.eval_expr(inner),
            Expr::ConstantAccess(name) => self
                .global_constants
                .get(name)
                .cloned()
                .ok_or_else(|| format!("[Runtime Error] Konstanta '{}' belum didefinisikan", name)),
            Expr::ArrayDestructure { targets, value } => {
                let src = self.eval_expr(value)?;
                let arr = match src {
                    Value::Array(a) => a,
                    _ => {
                        return Err(
                            "[Runtime Error] Destructuring hanya berlaku untuk array".to_string()
                        );
                    }
                };
                let mut pos = 0;
                for entry in targets {
                    let val = match &entry.key {
                        Some(k_expr) => {
                            let key = self.eval_expr(k_expr)?.to_array_key()?;
                            arr.get(&key).cloned().unwrap_or(Value::Null)
                        }
                        None => {
                            let key = ArrayKey::Int(pos);
                            pos += 1;
                            arr.get(&key).cloned().unwrap_or(Value::Null)
                        }
                    };
                    self.set_var(&entry.target, val);
                }
                Ok(Value::Null)
            }
            Expr::Include { kind, path } => {
                let path_str = self.eval_expr(path)?.to_radr_string();
                self.eval_include(*kind, &path_str)
            }
            Expr::Die(msg_opt) => {
                if let Some(msg_expr) = msg_opt {
                    let val = self.eval_expr(msg_expr)?;
                    self.output.push_str(&val.to_radr_string());
                }
                Err("__RADR_EXIT__".to_string())
            }
            Expr::Call { callee, args } => self.eval_call(callee, args),
            Expr::New { class_name, args } => {
                let mut eval_args = Vec::with_capacity(args.len());
                for a in args {
                    self.push_args(a, &mut eval_args)?;
                }
                self.instantiate_class(class_name, eval_args)
            }
            Expr::MemberAccess { object, member } => {
                let obj_val = self.eval_expr(object)?;
                match obj_val {
                    Value::Object(obj_rc) => Ok(obj_rc
                        .borrow()
                        .properties
                        .get(member)
                        .cloned()
                        .unwrap_or(Value::Null)),
                    Value::EnumCase(ec) => match member.as_str() {
                        "name" => Ok(Value::String(ec.case_name.clone())),
                        "value" => Ok(ec
                            .backed_value
                            .as_deref()
                            .cloned()
                            .unwrap_or(Value::Null)),
                        _ => Err(format!(
                            "[Runtime Error] Properti '{}::${}' tidak ada pada enum",
                            ec.enum_name, member
                        )),
                    },
                    _ => Err("[Runtime Error] Operator '->' hanya bisa dipakai pada object".to_string()),
                }
            }
            Expr::MethodCall {
                object,
                method,
                args,
            } => {
                let obj_val = self.eval_expr(object)?;
                let mut eval_args = Vec::with_capacity(args.len());
                for a in args {
                    self.push_args(a, &mut eval_args)?;
                }
                if let Value::EnumCase(ref ec) = obj_val {
                    return self.call_enum_instance_method(ec, method, eval_args);
                }
                self.call_instance_method(obj_val, method, eval_args)
            }
            Expr::StaticAccess { class_name, member } => {
                let target_class = self.resolve_class_keyword(class_name)?;
                if let Some(enum_def) = self.enums.get(&target_class) {
                    if let Some(found_case) =
                        enum_def.cases.iter().find(|c| c.case_name == *member)
                    {
                        return Ok(Value::EnumCase(found_case.clone()));
                    }
                    return Err(format!(
                        "[Runtime Error] Case '{}::{}' tidak ditemukan pada enum",
                        target_class, member
                    ));
                }
                if let Some(val) = self.get_class_constant(&target_class, member) {
                    return Ok(val);
                }
                self.get_static_prop(&target_class, member)
            }
            Expr::StaticCall {
                class_name,
                method,
                args,
            } => {
                let target_class = self.resolve_class_keyword(class_name)?;
                let mut eval_args = Vec::with_capacity(args.len());
                for a in args {
                    self.push_args(a, &mut eval_args)?;
                }
                if self.enums.contains_key(&target_class) {
                    return self.call_enum_static_method(&target_class, method, eval_args);
                }
                self.call_static_method(&target_class, method, eval_args)
            }
            Expr::Isset(args) => {
                if args.is_empty() {
                    return Err("[Runtime Error] isset() membutuhkan minimal 1 argumen".to_string());
                }
                for arg in args {
                    match self.eval_safe_lookup(arg) {
                        Some(Value::Null) | None => return Ok(Value::Bool(false)),
                        Some(_) => {}
                    }
                }
                Ok(Value::Bool(true))
            }
            Expr::Empty(target) => {
                let is_empty = match self.eval_safe_lookup(target) {
                    None | Some(Value::Null) => true,
                    Some(Value::Bool(b)) => !b,
                    Some(Value::Int(i)) => i == 0,
                    Some(Value::Float(f)) => f == 0.0,
                    Some(Value::String(s)) => s.is_empty() || s == "0",
                    Some(Value::Array(arr)) => arr.entries.is_empty(),
                    _ => false,
                };
                Ok(Value::Bool(is_empty))
            }
            // Phase 1 expressions
            Expr::NullCoalesce { left, right } => {
                // PHP: `??` tidak memicu error untuk variabel/kunci yang tidak ada.
                let l = match self.eval_expr(left) {
                    Ok(v) => v,
                    Err(e) if e == "__RADR_THROW__" => return Err(e),
                    Err(_) => Value::Null,
                };
                if !matches!(l, Value::Null) {
                    Ok(l)
                } else {
                    self.eval_expr(right)
                }
            }
            Expr::Elvis { left, right } => {
                let l = self.eval_expr(left)?;
                if l.is_truthy() {
                    Ok(l)
                } else {
                    self.eval_expr(right)
                }
            }
            Expr::Ternary { condition, then_expr, else_expr } => {
                let cond = self.eval_expr(condition)?;
                if cond.is_truthy() {
                    self.eval_expr(then_expr)
                } else {
                    self.eval_expr(else_expr)
                }
            }
            Expr::Instanceof { object, class_name } => {
                let obj_val = self.eval_expr(object)?;
                let target_class = self.resolve_class_keyword(class_name)?;
                let result = match &obj_val {
                    Value::Object(obj_rc) => self.class_satisfies(&obj_rc.borrow().class_name, &target_class),
                    _ => false,
                };
                Ok(Value::Bool(result))
            }
            Expr::Cast { target_type, expr } => {
                let val = self.eval_expr(expr)?;
                let t = target_type.to_lowercase();
                match t.as_str() {
                    "int" => Ok(Value::Int(val.to_int()?)),
                    "float" => Ok(Value::Float(val.to_float()?)),
                    "string" => Ok(Value::String(val.to_radr_string())),
                    "bool" => Ok(Value::Bool(val.is_truthy())),
                    "array" => match val {
                        Value::Array(arr) => Ok(Value::Array(arr)),
                        _ => {
                            let mut arr = RadrArray::new();
                            arr.set(ArrayKey::Int(0), val);
                            Ok(Value::Array(arr))
                        }
                    },
                    "object" => match val {
                        Value::Object(obj) => Ok(Value::Object(obj)),
                        // PHP `(object)$arr` → objek dengan properti dari key array.
                        Value::Array(arr) => {
                            let mut props = HashMap::new();
                            for (k, v) in arr.entries {
                                props.insert(k.to_string(), v);
                            }
                            Ok(Value::Object(Rc::new(RefCell::new(RadrObject {
                                class_name: "stdClass".to_string(),
                                properties: props,
                            }))))
                        }
                        other => Ok(Value::Object(Rc::new(RefCell::new(RadrObject {
                            class_name: "stdClass".to_string(),
                            properties: HashMap::from([("scalar".to_string(), other)]),
                        })))),
                    },
                    _ => Err(format!("[Runtime Error] Tipe cast tidak dikenal: {}", target_type)),
                }
            }
            Expr::PreIncrement(target) => {
                let val = self.eval_expr(target)?;
                let new_val = match val {
                    Value::Int(i) => Value::Int(i + 1),
                    Value::Float(f) => Value::Float(f + 1.0),
                    _ => return Err("[Runtime Error] Increment hanya untuk angka".to_string()),
                };
                self.assign_target(target, new_val.clone())?;
                Ok(new_val)
            }
            Expr::PreDecrement(target) => {
                let val = self.eval_expr(target)?;
                let new_val = match val {
                    Value::Int(i) => Value::Int(i - 1),
                    Value::Float(f) => Value::Float(f - 1.0),
                    _ => return Err("[Runtime Error] Decrement hanya untuk angka".to_string()),
                };
                self.assign_target(target, new_val.clone())?;
                Ok(new_val)
            }
            Expr::PostIncrement(target) => {
                let val = self.eval_expr(target)?;
                let new_val = match val {
                    Value::Int(i) => Value::Int(i + 1),
                    Value::Float(f) => Value::Float(f + 1.0),
                    _ => return Err("[Runtime Error] Increment hanya untuk angka".to_string()),
                };
                self.assign_target(target, new_val)?;
                Ok(val)
            }
            Expr::PostDecrement(target) => {
                let val = self.eval_expr(target)?;
                let new_val = match val {
                    Value::Int(i) => Value::Int(i - 1),
                    Value::Float(f) => Value::Float(f - 1.0),
                    _ => return Err("[Runtime Error] Decrement hanya untuk angka".to_string()),
                };
                self.assign_target(target, new_val)?;
                Ok(val)
            }
            Expr::CompoundAssign { target, op, value } => {
                let current = self.eval_expr(target)?;
                let new_val = self.eval_expr(value)?;
                let result = match op {
                    CompoundAssignOp::Plus => self.numeric_op(&current, &new_val, |a, b| a + b, |a, b| a + b)?,
                    CompoundAssignOp::Minus => self.numeric_op(&current, &new_val, |a, b| a - b, |a, b| a - b)?,
                    CompoundAssignOp::Mul => self.numeric_op(&current, &new_val, |a, b| a * b, |a, b| a * b)?,
                    CompoundAssignOp::Div => {
                        if self.is_zero(&new_val) {
                            return Err("[Runtime Error] DivisionByZeroError: pembagian dengan nol".to_string());
                        }
                        self.numeric_op(&current, &new_val, |a, b| a / b, |a, b| a / b)?
                    }
                    CompoundAssignOp::Mod => match (&current, &new_val) {
                        (Value::Int(a), Value::Int(b)) => {
                            if *b == 0 {
                                return Err("[Runtime Error] Modulo dengan nol".to_string());
                            }
                            Value::Int(a % b)
                        }
                        _ => return Err("[Runtime Error] Operator '%=' membutuhkan integer".to_string()),
                    },
                    CompoundAssignOp::Concat => {
                        let s = format!("{}{}", current.to_radr_string(), new_val.to_radr_string());
                        Value::String(s)
                    }
                    CompoundAssignOp::Coalesce => {
                        if matches!(current, Value::Null) {
                            new_val
                        } else {
                            current
                        }
                    }
                };
                self.assign_target(target, result.clone())?;
                Ok(result)
            }
            Expr::ErrorSuppress(expr) => {
                match self.eval_expr(expr) {
                    Ok(v) => Ok(v),
                    Err(_) => Ok(Value::Null),
                }
            }
        }
    }

    fn eval_include(&mut self, kind: IncludeKind, raw_path: &str) -> Result<Value, String> {
        let candidate = Path::new(raw_path);
        let resolved = if candidate.is_absolute() {
            candidate.to_path_buf()
        } else if let Some(ref cur) = self.current_file {
            if let Some(parent) = cur.parent() {
                parent.join(candidate)
            } else {
                candidate.to_path_buf()
            }
        } else {
            candidate.to_path_buf()
        };

        let is_required = matches!(kind, IncludeKind::Require | IncludeKind::RequireOnce);
        let is_once = matches!(kind, IncludeKind::IncludeOnce | IncludeKind::RequireOnce);

        let canon = match fs::canonicalize(&resolved) {
            Ok(p) => p,
            Err(_) => {
                if is_required {
                    return Err(format!(
                        "[Fatal Error] require(): Gagal membuka file '{}'",
                        resolved.display()
                    ));
                } else {
                    eprintln!(
                        "[Warning] include(): Gagal membuka file '{}'",
                        resolved.display()
                    );
                    return Ok(Value::Bool(false));
                }
            }
        };

        if is_once && self.included_files.contains(&canon) {
            return Ok(Value::Bool(true));
        }

        let source = fs::read_to_string(&canon).map_err(|e| {
            format!(
                "[Runtime Error] Gagal membaca '{}': {}",
                canon.display(),
                e
            )
        })?;

        self.included_files.insert(canon.clone());

        let mut lexer = Lexer::new(&source);
        let tokens = lexer.tokenize()?;
        let mut parser = Parser::new(tokens);
        let stmts = parser.parse()?;

        let prev_file = self.current_file.replace(canon);
        let exec_res = self.execute_block(&stmts);
        self.current_file = prev_file;

        match exec_res? {
            ControlFlow::Return(val) => Ok(val),
            ControlFlow::None => Ok(Value::Int(1)),
            ControlFlow::Throw(exc) => {
                self.pending_exception = Some(exc);
                Err("__RADR_THROW__".to_string())
            }
            ControlFlow::Exit => Err("__RADR_EXIT__".to_string()),
            ControlFlow::Break(_) | ControlFlow::Continue(_) => {
                Err("[Runtime Error] 'break'/'continue' di luar loop".to_string())
            }
        }
    }

    fn eval_binary(&mut self, left: &Expr, op: BinaryOp, right: &Expr) -> Result<Value, String> {
        if op == BinaryOp::And {
            let l = self.eval_expr(left)?;
            if !l.is_truthy() {
                return Ok(Value::Bool(false));
            }
            return Ok(Value::Bool(self.eval_expr(right)?.is_truthy()));
        }
        if op == BinaryOp::Or {
            let l = self.eval_expr(left)?;
            if l.is_truthy() {
                return Ok(Value::Bool(true));
            }
            return Ok(Value::Bool(self.eval_expr(right)?.is_truthy()));
        }

        let l = self.eval_expr(left)?;
        let r = self.eval_expr(right)?;

        match op {
            BinaryOp::Concat => Ok(Value::String(format!(
                "{}{}",
                l.to_radr_string(),
                r.to_radr_string()
            ))),
            BinaryOp::Add => self.numeric_op(&l, &r, |a, b| a + b, |a, b| a + b),
            BinaryOp::Sub => self.numeric_op(&l, &r, |a, b| a - b, |a, b| a - b),
            BinaryOp::Mul => self.numeric_op(&l, &r, |a, b| a * b, |a, b| a * b),
            BinaryOp::Div => {
                if self.is_zero(&r) {
                    return Err("[Runtime Error] DivisionByZeroError: pembagian dengan nol".to_string());
                }
                self.numeric_op(&l, &r, |a, b| a / b, |a, b| a / b)
            }
            BinaryOp::Mod => match (&l, &r) {
                (Value::Int(a), Value::Int(b)) => {
                    if *b == 0 {
                        Err("[Runtime Error] Modulo dengan nol".to_string())
                    } else {
                        Ok(Value::Int(a % b))
                    }
                }
                _ => Err("[Runtime Error] Operator '%' membutuhkan integer".to_string()),
            },
            BinaryOp::StrictEq => Ok(Value::Bool(self.is_strict_equal(&l, &r))),
            BinaryOp::StrictNotEq => Ok(Value::Bool(!self.is_strict_equal(&l, &r))),
            BinaryOp::Eq => Ok(Value::Bool(self.is_loose_equal(&l, &r))),
            BinaryOp::NotEq => Ok(Value::Bool(!self.is_loose_equal(&l, &r))),
            BinaryOp::Lt => self.compare_op(&l, &r, |a, b| a < b, |a, b| a < b),
            BinaryOp::Gt => self.compare_op(&l, &r, |a, b| a > b, |a, b| a > b),
            BinaryOp::LtEq => self.compare_op(&l, &r, |a, b| a <= b, |a, b| a <= b),
            BinaryOp::GtEq => self.compare_op(&l, &r, |a, b| a >= b, |a, b| a >= b),
            BinaryOp::And | BinaryOp::Or => unreachable!(),
            BinaryOp::Spaceship => {
                let cmp = self.compare_values(&l, &r)?;
                Ok(Value::Int(cmp))
            }
            BinaryOp::Power => {
                match (&l, &r) {
                    (Value::Int(a), Value::Int(b)) => Ok(Value::Int(a.pow(*b as u32))),
                    (Value::Float(a), Value::Float(b)) => Ok(Value::Float(a.powf(*b))),
                    (Value::Int(a), Value::Float(b)) => Ok(Value::Float((*a as f64).powf(*b))),
                    (Value::Float(a), Value::Int(b)) => Ok(Value::Float(a.powf(*b as f64))),
                    _ => Err("[Runtime Error] Operator '**' membutuhkan tipe numerik".to_string()),
                }
            }
        }
    }

    /// Evaluasi satu argumen; ekspansi `...$arr` menjadi argumen individual.
    fn push_args(&mut self, arg_expr: &Expr, out: &mut Vec<Value>) -> Result<(), String> {
        if let Expr::Spread(inner) = arg_expr {
            let val = self.eval_expr(inner)?;
            match val {
                Value::Array(arr) => out.extend(arr.entries.into_iter().map(|(_, v)| v)),
                other => out.push(other),
            }
            return Ok(());
        }
        out.push(self.eval_expr(arg_expr)?);
        Ok(())
    }

    fn eval_call(&mut self, callee: &str, arg_exprs: &[Expr]) -> Result<Value, String> {
        let mut args = Vec::with_capacity(arg_exprs.len());
        for arg_expr in arg_exprs {
            self.push_args(arg_expr, &mut args)?;
        }

        if let Some(res) = self.call_builtin(callee, &args)? {
            return Ok(res);
        }

        let func_val = if let Some(f) = self.functions.get(callee).cloned() {
            f
        } else if let Ok(v) = self.get_var(callee) {
            v
        } else {
            return Err(format!(
                "[Runtime Error] Fungsi '{}' tidak ditemukan",
                callee
            ));
        };

        self.invoke_callable(func_val, args)
    }

    fn resolve_relative_path(&self, raw_path: &str) -> PathBuf {
        let p = Path::new(raw_path);
        if p.is_absolute() {
            return p.to_path_buf();
        }
        if let Some(ref curr) = self.current_file
            && let Some(parent) = curr.parent()
        {
            let candidate = parent.join(p);
            if candidate.exists() {
                return candidate;
            }
        }
        p.to_path_buf()
    }

    fn invoke_callable(&mut self, callable: Value, args: Vec<Value>) -> Result<Value, String> {
        match callable {
            Value::ArrowFn { .. } | Value::UserFunction { .. } | Value::Closure { .. } => {
                self.call_user_callable(callable, args)
            }
            Value::String(target) => {
                if let Some((cls, method)) = target.split_once("::") {
                    self.call_static_method(cls, method, args)
                } else if let Some(func_val) = self.functions.get(&target).cloned() {
                    self.call_user_callable(func_val, args)
                } else if let Some(res) = self.call_builtin(&target, &args)? {
                    Ok(res)
                } else {
                    Err(format!(
                        "[Runtime Error] Callable '{}' tidak ditemukan",
                        target
                    ))
                }
            }
            Value::Array(arr) => {
                let items: Vec<Value> = arr.entries.iter().map(|(_, v)| v.clone()).collect();
                if items.len() != 2 {
                    return Err(
                        "[Runtime Error] Array callable harus berisi [object/class, method]"
                            .to_string(),
                    );
                }
                let method_name = items[1].to_radr_string();
                match &items[0] {
                    Value::Object(_) => {
                        self.call_instance_method(items[0].clone(), &method_name, args)
                    }
                    Value::String(cls_name) => {
                        self.call_static_method(cls_name, &method_name, args)
                    }
                    _ => Err("[Runtime Error] Target callable array tidak valid".to_string()),
                }
            }
            _ => Err("[Runtime Error] Argumen bukan callable yang valid".to_string()),
        }
    }

    fn call_builtin(&mut self, name: &str, args: &[Value]) -> Result<Option<Value>, String> {
        match name {
            "define" => {
                let const_name = args
                    .first()
                    .ok_or("[Runtime Error] define() butuh nama konstanta")?
                    .to_radr_string();
                let val = args.get(1).cloned().unwrap_or(Value::Null);
                self.global_constants.insert(const_name, val);
                Ok(Some(Value::Bool(true)))
            }
            "constant" => {
                let const_name = args
                    .first()
                    .ok_or("[Runtime Error] constant() butuh nama konstanta")?
                    .to_radr_string();
                match self.global_constants.get(&const_name).cloned() {
                    Some(v) => Ok(Some(v)),
                    None => Err(format!(
                        "[Runtime Error] Konstanta '{}' belum didefinisikan",
                        const_name
                    )),
                }
            }
            // --- HTTP Response Helpers ---
            "header" => {
                let raw = args
                    .first()
                    .ok_or("[Runtime Error] header() butuh 1 argumen")?
                    .to_radr_string();
                if let Some((k, v)) = raw.split_once(':') {
                    let key = k.trim().to_string();
                    let val = v.trim().to_string();
                    self.response_headers
                        .retain(|(ek, _)| !ek.eq_ignore_ascii_case(&key));
                    self.response_headers.push((key, val));
                }
                Ok(Some(Value::Null))
            }
            "http_response_code" => {
                if let Some(Value::Int(code)) = args.first() {
                    self.response_status = *code as u16;
                }
                Ok(Some(Value::Int(self.response_status as i64)))
            }

            // --- JSON (PHP 8.1 / 8.3) ---
            "json_encode" => {
                let val = args
                    .first()
                    .ok_or("[Runtime Error] json_encode() butuh minimal 1 argumen")?;
                let json_val = Self::radr_to_json(val);
                let out = serde_json::to_string(&json_val)
                    .map_err(|e| format!("[JSON Error] Gagal encode JSON: {}", e))?;
                Ok(Some(Value::String(out)))
            }
            "json_decode" => {
                let raw = args
                    .first()
                    .ok_or("[Runtime Error] json_decode() butuh minimal 1 argumen")?
                    .to_radr_string();
                match serde_json::from_str::<serde_json::Value>(&raw) {
                    Ok(parsed) => Ok(Some(Self::json_to_radr(parsed))),
                    Err(_) => Ok(Some(Value::Null)),
                }
            }
            "json_validate" => {
                let raw = args
                    .first()
                    .ok_or("[Runtime Error] json_validate() butuh 1 argumen")?
                    .to_radr_string();
                let is_valid = serde_json::from_str::<serde_json::Value>(&raw).is_ok();
                Ok(Some(Value::Bool(is_valid)))
            }

            // --- Array & PHP 8.1 - 8.5 Helpers ---
            "count" => {
                let arr = args.first().ok_or("[Runtime Error] count() butuh 1 argumen")?;
                match arr {
                    Value::Array(a) => Ok(Some(Value::Int(a.entries.len() as i64))),
                    _ => Err("[Runtime Error] count() hanya menerima array".to_string()),
                }
            }
            "array_is_list" => {
                let arr = args
                    .first()
                    .ok_or("[Runtime Error] array_is_list() butuh 1 argumen")?;
                match arr {
                    Value::Array(a) => {
                        let is_list = a
                            .entries
                            .iter()
                            .enumerate()
                            .all(|(i, (k, _))| k == &ArrayKey::Int(i as i64));
                        Ok(Some(Value::Bool(is_list)))
                    }
                    _ => Err("[Runtime Error] array_is_list() hanya menerima array".to_string()),
                }
            }
            "array_first" => {
                let arr = args
                    .first()
                    .ok_or("[Runtime Error] array_first() butuh 1 argumen")?;
                match arr {
                    Value::Array(a) => Ok(Some(
                        a.entries.first().map(|(_, v)| v.clone()).unwrap_or(Value::Null),
                    )),
                    _ => Err("[Runtime Error] array_first() hanya menerima array".to_string()),
                }
            }
            "array_last" => {
                let arr = args
                    .first()
                    .ok_or("[Runtime Error] array_last() butuh 1 argumen")?;
                match arr {
                    Value::Array(a) => Ok(Some(
                        a.entries.last().map(|(_, v)| v.clone()).unwrap_or(Value::Null),
                    )),
                    _ => Err("[Runtime Error] array_last() hanya menerima array".to_string()),
                }
            }
            "array_keys" => {
                let arr = args
                    .first()
                    .ok_or("[Runtime Error] array_keys() butuh 1 argumen")?;
                match arr {
                    Value::Array(a) => {
                        let mut out = RadrArray::new();
                        for (k, _) in &a.entries {
                            match k {
                                ArrayKey::Int(i) => out.push(Value::Int(*i)),
                                ArrayKey::Str(s) => out.push(Value::String(s.clone())),
                            }
                        }
                        Ok(Some(Value::Array(out)))
                    }
                    _ => Err("[Runtime Error] array_keys() hanya menerima array".to_string()),
                }
            }
            "array_values" => {
                let arr = args
                    .first()
                    .ok_or("[Runtime Error] array_values() butuh 1 argumen")?;
                match arr {
                    Value::Array(a) => {
                        let mut out = RadrArray::new();
                        for (_, v) in &a.entries {
                            out.push(v.clone());
                        }
                        Ok(Some(Value::Array(out)))
                    }
                    _ => Err("[Runtime Error] array_values() hanya menerima array".to_string()),
                }
            }
            "in_array" => {
                if args.len() < 2 {
                    return Err("[Runtime Error] in_array() butuh 2 argumen ($needle, $haystack)".to_string());
                }
                let needle = &args[0];
                let strict = args.get(2).map(|v| v.is_truthy()).unwrap_or(false);
                match &args[1] {
                    Value::Array(a) => {
                        let found = a.entries.iter().any(|(_, v)| {
                            if strict {
                                self.is_strict_equal(needle, v)
                            } else {
                                self.is_loose_equal(needle, v)
                            }
                        });
                        Ok(Some(Value::Bool(found)))
                    }
                    _ => Err("[Runtime Error] Argumen ke-2 in_array() harus array".to_string()),
                }
            }
            "array_map" => {
                if args.len() != 2 {
                    return Err("[Runtime Error] array_map() butuh 2 argumen (callback, array)".to_string());
                }
                let callback = args[0].clone();
                let arr = match &args[1] {
                    Value::Array(a) => a.clone(),
                    _ => return Err("[Runtime Error] Argumen ke-2 array_map() harus array".to_string()),
                };

                let mut mapped = RadrArray::new();
                for (k, v) in arr.entries {
                    let new_v = self.invoke_callable(callback.clone(), vec![v])?;
                    mapped.set(k, new_v);
                }
                Ok(Some(Value::Array(mapped)))
            }
            "array_filter" => {
                if args.is_empty() {
                    return Err("[Runtime Error] array_filter() butuh minimal 1 argumen".to_string());
                }
                let arr = match &args[0] {
                    Value::Array(a) => a.clone(),
                    _ => return Err("[Runtime Error] Argumen ke-1 array_filter() harus array".to_string()),
                };
                let callback_opt = args.get(1).cloned();

                let mut filtered = RadrArray::new();
                for (k, v) in arr.entries {
                    let keep = match &callback_opt {
                        Some(cb) => self.invoke_callable(cb.clone(), vec![v.clone()])?.is_truthy(),
                        None => v.is_truthy(),
                    };
                    if keep {
                        filtered.set(k, v);
                    }
                }
                Ok(Some(Value::Array(filtered)))
            }
            "array_find" => {
                if args.len() != 2 {
                    return Err("[Runtime Error] array_find() butuh 2 argumen ($array, $callback)".to_string());
                }
                let arr = match &args[0] {
                    Value::Array(a) => a.clone(),
                    _ => return Err("[Runtime Error] Argumen ke-1 array_find() harus array".to_string()),
                };
                let cb = args[1].clone();
                for (_, v) in arr.entries {
                    if self.invoke_callable(cb.clone(), vec![v.clone()])?.is_truthy() {
                        return Ok(Some(v));
                    }
                }
                Ok(Some(Value::Null))
            }
            "array_any" => {
                if args.len() != 2 {
                    return Err("[Runtime Error] array_any() butuh 2 argumen ($array, $callback)".to_string());
                }
                let arr = match &args[0] {
                    Value::Array(a) => a.clone(),
                    _ => return Err("[Runtime Error] Argumen ke-1 array_any() harus array".to_string()),
                };
                let cb = args[1].clone();
                for (_, v) in arr.entries {
                    if self.invoke_callable(cb.clone(), vec![v])?.is_truthy() {
                        return Ok(Some(Value::Bool(true)));
                    }
                }
                Ok(Some(Value::Bool(false)))
            }
            "array_all" => {
                if args.len() != 2 {
                    return Err("[Runtime Error] array_all() butuh 2 argumen ($array, $callback)".to_string());
                }
                let arr = match &args[0] {
                    Value::Array(a) => a.clone(),
                    _ => return Err("[Runtime Error] Argumen ke-1 array_all() harus array".to_string()),
                };
                let cb = args[1].clone();
                for (_, v) in arr.entries {
                    if !self.invoke_callable(cb.clone(), vec![v])?.is_truthy() {
                        return Ok(Some(Value::Bool(false)));
                    }
                }
                Ok(Some(Value::Bool(true)))
            }

            // --- String Helpers ---
            "strlen" => {
                let val = args.first().ok_or("[Runtime Error] strlen() butuh 1 argumen")?;
                Ok(Some(Value::Int(val.to_radr_string().chars().count() as i64)))
            }
            "strtoupper" => {
                let val = args.first().ok_or("[Runtime Error] strtoupper() butuh 1 argumen")?;
                Ok(Some(Value::String(val.to_radr_string().to_uppercase())))
            }
            "strtolower" => {
                let val = args.first().ok_or("[Runtime Error] strtolower() butuh 1 argumen")?;
                Ok(Some(Value::String(val.to_radr_string().to_lowercase())))
            }
            "trim" => {
                let val = args.first().ok_or("[Runtime Error] trim() butuh 1 argumen")?;
                Ok(Some(Value::String(val.to_radr_string().trim().to_string())))
            }
            "explode" => {
                if args.len() < 2 {
                    return Err("[Runtime Error] explode() butuh 2 argumen ($separator, $string)".to_string());
                }
                let sep = args[0].to_radr_string();
                let text = args[1].to_radr_string();
                let mut out = RadrArray::new();
                for part in text.split(&sep) {
                    out.push(Value::String(part.to_string()));
                }
                Ok(Some(Value::Array(out)))
            }
            "implode" => {
                if args.len() < 2 {
                    return Err("[Runtime Error] implode() butuh 2 argumen ($separator, $array)".to_string());
                }
                let sep = args[0].to_radr_string();
                match &args[1] {
                    Value::Array(a) => {
                        let parts: Vec<String> =
                            a.entries.iter().map(|(_, v)| v.to_radr_string()).collect();
                        Ok(Some(Value::String(parts.join(&sep))))
                    }
                    _ => Err("[Runtime Error] Argumen ke-2 implode() harus array".to_string()),
                }
            }

            // --- PHP 8.1+ String Functions ---
            "strpos" => {
                if args.len() < 2 {
                    return Err("[Runtime Error] strpos() butuh 2 argumen ($haystack, $needle)".to_string());
                }
                let haystack = args[0].to_radr_string();
                let needle = args[1].to_radr_string();
                let offset = args.get(2).and_then(|v| v.to_radr_string().parse::<usize>().ok()).unwrap_or(0);
                if let Some(pos) = haystack[offset..].find(&needle) {
                    Ok(Some(Value::Int((pos + offset) as i64)))
                } else {
                    Ok(Some(Value::Bool(false)))
                }
            }
            "strrpos" => {
                if args.len() < 2 {
                    return Err("[Runtime Error] strrpos() butuh 2 argumen ($haystack, $needle)".to_string());
                }
                let haystack = args[0].to_radr_string();
                let needle = args[1].to_radr_string();
                let offset = args.get(2).and_then(|v| v.to_radr_string().parse::<usize>().ok()).unwrap_or(0);
                let search_area = if offset > 0 { &haystack[..haystack.len().saturating_sub(offset)] } else { &haystack };
                if let Some(pos) = search_area.rfind(&needle) {
                    Ok(Some(Value::Int(pos as i64)))
                } else {
                    Ok(Some(Value::Bool(false)))
                }
            }
            "stripos" => {
                if args.len() < 2 {
                    return Err("[Runtime Error] stripos() butuh 2 argumen ($haystack, $needle)".to_string());
                }
                let haystack = args[0].to_radr_string().to_lowercase();
                let needle = args[1].to_radr_string().to_lowercase();
                let offset = args.get(2).and_then(|v| v.to_radr_string().parse::<usize>().ok()).unwrap_or(0);
                if let Some(pos) = haystack[offset..].find(&needle) {
                    Ok(Some(Value::Int((pos + offset) as i64)))
                } else {
                    Ok(Some(Value::Bool(false)))
                }
            }
            "substr" => {
                if args.len() < 2 {
                    return Err("[Runtime Error] substr() butuh 2 argumen ($string, $offset)".to_string());
                }
                let string = args[0].to_radr_string();
                let offset = args[1].to_radr_string().parse::<isize>().unwrap_or(0);
                let length = args.get(2).and_then(|v| v.to_radr_string().parse::<usize>().ok());
                let chars: Vec<char> = string.chars().collect();
                let len = chars.len() as isize;
                let start = if offset < 0 { (len + offset).max(0) as usize } else { offset as usize };
                let end = match length {
                    Some(l) => (start + l).min(chars.len()),
                    None => chars.len(),
                };
                if start >= chars.len() {
                    Ok(Some(Value::String(String::new())))
                } else {
                    Ok(Some(Value::String(chars[start..end].iter().collect())))
                }
            }
            "str_contains" => {
                if args.len() < 2 {
                    return Err("[Runtime Error] str_contains() butuh 2 argumen ($haystack, $needle)".to_string());
                }
                let haystack = args[0].to_radr_string();
                let needle = args[1].to_radr_string();
                Ok(Some(Value::Bool(haystack.contains(&needle))))
            }
            "str_starts_with" => {
                if args.len() < 2 {
                    return Err("[Runtime Error] str_starts_with() butuh 2 argumen ($haystack, $needle)".to_string());
                }
                let haystack = args[0].to_radr_string();
                let needle = args[1].to_radr_string();
                Ok(Some(Value::Bool(haystack.starts_with(&needle))))
            }
            "str_ends_with" => {
                if args.len() < 2 {
                    return Err("[Runtime Error] str_ends_with() butuh 2 argumen ($haystack, $needle)".to_string());
                }
                let haystack = args[0].to_radr_string();
                let needle = args[1].to_radr_string();
                Ok(Some(Value::Bool(haystack.ends_with(&needle))))
            }
            "htmlspecialchars" => {
                let string = args.first().ok_or("[Runtime Error] htmlspecialchars() butuh 1 argumen")?.to_radr_string();
                let mut out = String::with_capacity(string.len());
                for c in string.chars() {
                    match c {
                        '&' => out.push_str("&amp;"),
                        '"' => out.push_str("&quot;"),
                        '\'' => out.push_str("&#039;"),
                        '<' => out.push_str("&lt;"),
                        '>' => out.push_str("&gt;"),
                        _ => out.push(c),
                    }
                }
                Ok(Some(Value::String(out)))
            }
            "strip_tags" => {
                let string = args.first().ok_or("[Runtime Error] strip_tags() butuh 1 argumen")?.to_radr_string();
                let allowed = args.get(1).map(|v| v.to_radr_string()).unwrap_or_default();
                let mut out = String::with_capacity(string.len());
                let mut in_tag = false;
                let mut tag_buffer = String::new();
                for c in string.chars() {
                    if c == '<' {
                        in_tag = true;
                        tag_buffer.clear();
                        tag_buffer.push(c);
                    } else if c == '>' && in_tag {
                        in_tag = false;
                        tag_buffer.push(c);
                        // Check if tag is allowed
                        let tag_name = tag_buffer[1..tag_buffer.len()-1].split_whitespace().next().unwrap_or("");
                        if !allowed.is_empty() && allowed.contains(tag_name) {
                            out.push_str(&tag_buffer);
                        }
                    } else if in_tag {
                        tag_buffer.push(c);
                    } else {
                        out.push(c);
                    }
                }
                Ok(Some(Value::String(out)))
            }

            // --- SQLite Database Functions ---
            "db_connect" => {
                let path = args
                    .first()
                    .ok_or("[Runtime Error] db_connect() butuh 1 argumen (path file)")?
                    .to_radr_string();

                let conn = Connection::open(&path)
                    .map_err(|e| format!("[DB Error] Gagal membuka database '{}': {}", path, e))?;

                let id = self.next_db_id;
                self.next_db_id += 1;
                self.db_connections.insert(id, conn);

                Ok(Some(Value::DbConn(id)))
            }
            "db_exec" => {
                if args.len() < 2 {
                    return Err("[Runtime Error] db_exec() butuh minimal 2 argumen ($db, $sql, [$params])".to_string());
                }
                let conn_id = Self::extract_db_id(&args[0])?;
                let sql = args[1].to_radr_string();
                let sql_params = Self::extract_sql_params(args.get(2))?;

                let conn = self
                    .db_connections
                    .get(&conn_id)
                    .ok_or("[DB Error] Koneksi database tidak ditemukan atau sudah ditutup")?;

                let affected = conn
                    .execute(&sql, params_from_iter(sql_params))
                    .map_err(|e| format!("[DB Error] Gagal eksekusi SQL: {}", e))?;

                Ok(Some(Value::Int(affected as i64)))
            }
            "db_query" => {
                if args.len() < 2 {
                    return Err("[Runtime Error] db_query() butuh minimal 2 argumen ($db, $sql, [$params])".to_string());
                }
                let conn_id = Self::extract_db_id(&args[0])?;
                let sql = args[1].to_radr_string();
                let sql_params = Self::extract_sql_params(args.get(2))?;

                let conn = self
                    .db_connections
                    .get(&conn_id)
                    .ok_or("[DB Error] Koneksi database tidak ditemukan atau sudah ditutup")?;

                let mut stmt = conn
                    .prepare(&sql)
                    .map_err(|e| format!("[DB Error] Query tidak valid: {}", e))?;

                let col_names: Vec<String> = stmt
                    .column_names()
                    .iter()
                    .map(|name| name.to_string())
                    .collect();

                let mut rows = stmt
                    .query(params_from_iter(sql_params))
                    .map_err(|e| format!("[DB Error] Gagal menjalankan query: {}", e))?;

                let mut result_list = RadrArray::new();
                while let Some(row) = rows
                    .next()
                    .map_err(|e| format!("[DB Error] Gagal membaca baris data: {}", e))?
                {
                    let mut row_assoc = RadrArray::new();
                    for (i, col_name) in col_names.iter().enumerate() {
                        let cell_val = match row.get_ref(i) {
                            Ok(ValueRef::Null) => Value::Null,
                            Ok(ValueRef::Integer(n)) => Value::Int(n),
                            Ok(ValueRef::Real(f)) => Value::Float(f),
                            Ok(ValueRef::Text(bytes)) => {
                                Value::String(String::from_utf8_lossy(bytes).into_owned())
                            }
                            Ok(ValueRef::Blob(bytes)) => {
                                Value::String(format!("<BLOB {} bytes>", bytes.len()))
                            }
                            Err(e) => return Err(format!("[DB Error] Gagal membaca kolom '{}': {}", col_name, e)),
                        };
                        row_assoc.set(ArrayKey::Str(col_name.clone()), cell_val);
                    }
                    result_list.push(Value::Array(row_assoc));
                }

                Ok(Some(Value::Array(result_list)))
            }
            "db_last_insert_id" => {
                let val = args
                    .first()
                    .ok_or("[Runtime Error] db_last_insert_id() butuh 1 argumen ($db)")?;
                let conn_id = Self::extract_db_id(val)?;
                let conn = self
                    .db_connections
                    .get(&conn_id)
                    .ok_or("[DB Error] Koneksi database tidak ditemukan")?;

                Ok(Some(Value::Int(conn.last_insert_rowid())))
            }
            // --- Filesystem & Output ---
            "file_exists" => {
                let path = args.first().map(|v| v.to_radr_string()).unwrap_or_default();
                let resolved = self.resolve_relative_path(&path);
                Ok(Some(Value::Bool(resolved.exists())))
            }
            "is_file" => {
                let path = args.first().map(|v| v.to_radr_string()).unwrap_or_default();
                let resolved = self.resolve_relative_path(&path);
                Ok(Some(Value::Bool(resolved.is_file())))
            }
            "is_dir" => {
                let path = args.first().map(|v| v.to_radr_string()).unwrap_or_default();
                let resolved = self.resolve_relative_path(&path);
                Ok(Some(Value::Bool(resolved.is_dir())))
            }
            "readfile" => {
                let path = args
                    .first()
                    .ok_or("[Runtime Error] readfile() membutuhkan path file")?
                    .to_radr_string();
                let resolved = self.resolve_relative_path(&path);
                let bytes = fs::read(&resolved).map_err(|e| {
                    format!("[Runtime Error] readfile gagal membaca '{}': {}", path, e)
                })?;
                let len = bytes.len() as i64;
                let content = String::from_utf8_lossy(&bytes);
                self.output.push_str(&content);
                Ok(Some(Value::Int(len)))
            }

            // --- Type Introspection ---
            "is_null" => {
                let res = matches!(args.first(), None | Some(Value::Null));
                Ok(Some(Value::Bool(res)))
            }
            "is_bool" => Ok(Some(Value::Bool(matches!(args.first(), Some(Value::Bool(_)))))),
            "is_int" | "is_integer" | "is_long" => {
                Ok(Some(Value::Bool(matches!(args.first(), Some(Value::Int(_))))))
            }
            "is_float" | "is_double" => {
                Ok(Some(Value::Bool(matches!(args.first(), Some(Value::Float(_))))))
            }
            "is_numeric" => {
                let res = match args.first() {
                    Some(Value::Int(_)) | Some(Value::Float(_)) => true,
                    Some(Value::String(s)) => s.trim().parse::<f64>().is_ok(),
                    _ => false,
                };
                Ok(Some(Value::Bool(res)))
            }
            "is_string" => Ok(Some(Value::Bool(matches!(args.first(), Some(Value::String(_)))))),
            "is_array" => Ok(Some(Value::Bool(matches!(args.first(), Some(Value::Array(_)))))),
            "is_object" => Ok(Some(Value::Bool(matches!(args.first(), Some(Value::Object(_)))))),
            "is_callable" => {
                let res = match args.first() {
                    Some(Value::UserFunction { .. }) | Some(Value::ArrowFn { .. }) => true,
                    Some(Value::String(fn_name)) => self.functions.contains_key(fn_name),
                    Some(Value::Array(arr)) => {
                        let items = &arr.entries;
                        if items.len() == 2 {
                            let method = items[1].1.to_radr_string();
                            match &items[0].1 {
                                Value::Object(obj) => self
                                    .find_method_in_hierarchy(&obj.borrow().class_name, &method)
                                    .is_some(),
                                Value::String(cls) => {
                                    self.find_method_in_hierarchy(cls, &method).is_some()
                                }
                                _ => false,
                            }
                        } else {
                            false
                        }
                    }
                    _ => false,
                };
                Ok(Some(Value::Bool(res)))
            }
            "get_class" => match args.first() {
                Some(Value::Object(obj)) => Ok(Some(Value::String(obj.borrow().class_name.clone()))),
                _ => Err("[Runtime Error] get_class() mengharapkan argumen bertipe object".to_string()),
            },

            // --- Reflection / Existence Checks ---
            "function_exists" => {
                let fn_name = args.first().map(|v| v.to_radr_string()).unwrap_or_default();
                let builtins = [
                    "strlen", "str_replace", "strtolower", "strtoupper", "trim", "explode",
                    "implode", "substr", "str_contains", "str_starts_with", "str_ends_with",
                    "strpos", "strrpos", "stripos", "htmlspecialchars", "strip_tags",
                    "count", "array_push", "array_pop", "array_merge", "array_keys",
                    "array_values", "in_array", "array_key_exists", "json_encode", "json_decode",
                    "json_validate", "header", "http_response_code", "db_connect", "db_exec",
                    "db_query", "db_last_insert_id", "file_exists", "is_file", "is_dir",
                    "readfile", "is_null", "is_bool", "is_int", "is_float", "is_numeric",
                    "is_string", "is_array", "is_object", "is_callable", "get_class",
                    "function_exists", "class_exists", "method_exists", "property_exists",
                    "call_user_func", "call_user_func_array",
                ];
                let exists = self.functions.contains_key(&fn_name) || builtins.contains(&fn_name.as_str());
                Ok(Some(Value::Bool(exists)))
            }
            "class_exists" => {
                let cls_name = args.first().map(|v| v.to_radr_string()).unwrap_or_default();
                Ok(Some(Value::Bool(self.classes.contains_key(&cls_name))))
            }
            "method_exists" => {
                if args.len() < 2 {
                    return Err("[Runtime Error] method_exists() membutuhkan 2 argumen".to_string());
                }
                let method_name = args[1].to_radr_string();
                let class_name = match &args[0] {
                    Value::Object(obj) => obj.borrow().class_name.clone(),
                    Value::String(s) => s.clone(),
                    _ => return Ok(Some(Value::Bool(false))),
                };
                let exists = self
                    .find_method_in_hierarchy(&class_name, &method_name)
                    .is_some();
                Ok(Some(Value::Bool(exists)))
            }
            "property_exists" => {
                if args.len() < 2 {
                    return Err("[Runtime Error] property_exists() membutuhkan 2 argumen".to_string());
                }
                let prop_name = args[1].to_radr_string();
                let exists = match &args[0] {
                    Value::Object(obj) => {
                        let borrowed = obj.borrow();
                        borrowed.properties.contains_key(&prop_name)
                            || self.static_props.contains_key(&(borrowed.class_name.clone(), prop_name))
                    }
                    Value::String(cls) => {
                        self.static_props.contains_key(&(cls.clone(), prop_name.clone()))
                            || self.classes.get(cls).is_some_and(|def| {
                                def.properties.iter().any(|p| p.name == prop_name)
                            })
                    }
                    _ => false,
                };
                Ok(Some(Value::Bool(exists)))
            }

            // --- Dynamic Callback Execution ---
            "call_user_func" => {
                let callable = args
                    .first()
                    .ok_or("[Runtime Error] call_user_func() membutuhkan argumen callable")?
                    .clone();
                let call_args = args[1..].to_vec();
                let result = self.invoke_callable(callable, call_args)?;
                Ok(Some(result))
            }
            "call_user_func_array" => {
                if args.len() < 2 {
                    return Err("[Runtime Error] call_user_func_array() membutuhkan 2 argumen".to_string());
                }
                let callable = args[0].clone();
                let call_args = match &args[1] {
                    Value::Array(arr) => arr.entries.iter().map(|(_, v)| v.clone()).collect(),
                    _ => {
                        return Err(
                            "[Runtime Error] Argumen ke-2 call_user_func_array() harus berupa array"
                                .to_string(),
                        )
                    }
                };
                let result = self.invoke_callable(callable, call_args)?;
                Ok(Some(result))
            }
            _ => Ok(None),
        }
    }

    // --- Helper OOP, Enum & Exception ---

    fn resolve_class_keyword(&self, name: &str) -> Result<String, String> {
        match name {
            "self" => self
                .class_stack
                .last()
                .cloned()
                .ok_or_else(|| "[Runtime Error] 'self' digunakan di luar konteks class/enum".to_string()),
            "parent" => {
                let current = self.class_stack.last().ok_or_else(|| {
                    "[Runtime Error] 'parent' digunakan di luar konteks class".to_string()
                })?;
                let def = self
                    .classes
                    .get(current)
                    .ok_or_else(|| format!("[Runtime Error] Class '{}' tidak ditemukan", current))?;
                def.parent.clone().ok_or_else(|| {
                    format!("[Runtime Error] Class '{}' tidak memiliki parent class", current)
                })
            }
            other => Ok(other.to_string()),
        }
    }

    fn collect_inheritance_chain(&self, class_name: &str) -> Result<Vec<ClassDef>, String> {
        let mut chain = Vec::new();
        let mut cursor = Some(class_name.to_string());
        while let Some(curr_name) = cursor {
            let def = self
                .classes
                .get(&curr_name)
                .cloned()
                .ok_or_else(|| format!("[Runtime Error] Class '{}' tidak ditemukan", curr_name))?;
            cursor = def.parent.clone();
            chain.push(def);
        }
        chain.reverse();
        Ok(chain)
    }

    fn find_method_in_hierarchy(
        &self,
        start_class: &str,
        method_name: &str,
    ) -> Option<(String, MethodDecl)> {
        let mut cursor = Some(start_class.to_string());
        while let Some(curr_name) = cursor {
            if let Some(def) = self.classes.get(&curr_name) {
                if let Some(m) = def.methods.get(method_name) {
                    return Some((curr_name, m.clone()));
                }
                cursor = def.parent.clone();
            } else {
                break;
            }
        }
        None
    }

    fn instantiate_class(&mut self, class_name: &str, args: Vec<Value>) -> Result<Value, String> {
        let chain = self.collect_inheritance_chain(class_name)?;
        let mut props = HashMap::new();

        for def in &chain {
            for prop in &def.properties {
                if !prop.is_static {
                    let val = match &prop.default {
                        Some(expr) => self.eval_expr(expr)?,
                        None => Value::Null,
                    };
                    props.insert(prop.name.clone(), val);
                }
            }
        }

        let obj_rc = Rc::new(RefCell::new(RadrObject {
            class_name: class_name.to_string(),
            properties: props,
        }));
        let obj_val = Value::Object(obj_rc);

        if self.find_method_in_hierarchy(class_name, "__construct").is_some() {
            self.call_instance_method(obj_val.clone(), "__construct", args)?;
        }

        Ok(obj_val)
    }

    fn call_instance_method(
        &mut self,
        obj_val: Value,
        method_name: &str,
        args: Vec<Value>,
    ) -> Result<Value, String> {
        let class_name = match &obj_val {
            Value::Object(obj_rc) => obj_rc.borrow().class_name.clone(),
            _ => return Err("[Runtime Error] Memanggil method pada nilai bukan object".to_string()),
        };

        let (owner_class, method) = self
            .find_method_in_hierarchy(&class_name, method_name)
            .ok_or_else(|| {
                format!(
                    "[Runtime Error] Method '{}::{}()' tidak ditemukan",
                    class_name, method_name
                )
            })?;

        let mut local_scope = HashMap::new();
        local_scope.insert("this".to_string(), obj_val);
        self.bind_params(&method.params, &args, &mut local_scope)?;

        self.scopes.push(local_scope);
        self.class_stack.push(owner_class);
        let exec_res = self.execute_block(&method.body);
        self.class_stack.pop();
        self.scopes.pop();

        match exec_res? {
            ControlFlow::Return(v) => Ok(v),
            ControlFlow::None => Ok(Value::Null),
            ControlFlow::Throw(exc) => {
                self.pending_exception = Some(exc);
                Err("__RADR_THROW__".to_string())
            }
            ControlFlow::Exit => Err("__RADR_EXIT__".to_string()),
            ControlFlow::Break(_) | ControlFlow::Continue(_) => {
                Err("[Runtime Error] 'break'/'continue' di luar loop".to_string())
            }
        }
    }

    fn call_static_method(
        &mut self,
        class_name: &str,
        method_name: &str,
        args: Vec<Value>,
    ) -> Result<Value, String> {
        let (owner_class, method) = self
            .find_method_in_hierarchy(class_name, method_name)
            .ok_or_else(|| {
                format!(
                    "[Runtime Error] Static method '{}::{}()' tidak ditemukan",
                    class_name, method_name
                )
            })?;

        let mut local_scope = HashMap::new();
        if let Ok(this_val) = self.get_var("this") {
            local_scope.insert("this".to_string(), this_val);
        }
        self.bind_params(&method.params, &args, &mut local_scope)?;

        self.scopes.push(local_scope);
        self.class_stack.push(owner_class);
        let exec_res = self.execute_block(&method.body);
        self.class_stack.pop();
        self.scopes.pop();

        match exec_res? {
            ControlFlow::Return(v) => Ok(v),
            ControlFlow::None => Ok(Value::Null),
            ControlFlow::Throw(exc) => {
                self.pending_exception = Some(exc);
                Err("__RADR_THROW__".to_string())
            }
            ControlFlow::Exit => Err("__RADR_EXIT__".to_string()),
            ControlFlow::Break(_) | ControlFlow::Continue(_) => {
                Err("[Runtime Error] 'break'/'continue' di luar loop".to_string())
            }
        }
    }

    fn call_enum_instance_method(
        &mut self,
        ec: &RadrEnumCase,
        method_name: &str,
        args: Vec<Value>,
    ) -> Result<Value, String> {
        let enum_def = self.enums.get(&ec.enum_name).cloned().ok_or_else(|| {
            format!("[Runtime Error] Enum '{}' tidak ditemukan", ec.enum_name)
        })?;

        let method = enum_def.methods.get(method_name).cloned().ok_or_else(|| {
            format!(
                "[Runtime Error] Method '{}::{}()' tidak ditemukan",
                ec.enum_name, method_name
            )
        })?;

        let mut local_scope = HashMap::new();
        local_scope.insert("this".to_string(), Value::EnumCase(ec.clone()));
        self.bind_params(&method.params, &args, &mut local_scope)?;

        self.scopes.push(local_scope);
        self.class_stack.push(ec.enum_name.clone());
        let exec_res = self.execute_block(&method.body);
        self.class_stack.pop();
        self.scopes.pop();

        match exec_res? {
            ControlFlow::Return(v) => Ok(v),
            ControlFlow::None => Ok(Value::Null),
            ControlFlow::Throw(exc) => {
                self.pending_exception = Some(exc);
                Err("__RADR_THROW__".to_string())
            }
            ControlFlow::Exit => Err("__RADR_EXIT__".to_string()),
            ControlFlow::Break(_) | ControlFlow::Continue(_) => {
                Err("[Runtime Error] 'break'/'continue' di luar loop".to_string())
            }
        }
    }

    fn call_enum_static_method(
        &mut self,
        enum_name: &str,
        method_name: &str,
        args: Vec<Value>,
    ) -> Result<Value, String> {
        let enum_def = self.enums.get(enum_name).cloned().ok_or_else(|| {
            format!("[Runtime Error] Enum '{}' tidak ditemukan", enum_name)
        })?;

        match method_name {
            "cases" => {
                let mut arr = RadrArray::new();
                for c in enum_def.cases {
                    arr.push(Value::EnumCase(c));
                }
                Ok(Value::Array(arr))
            }
            "from" | "tryFrom" => {
                if enum_def.backed_type.is_none() {
                    return Err(format!(
                        "[Runtime Error] Pure enum '{}' tidak memiliki method '{}()'",
                        enum_name, method_name
                    ));
                }
                let needle = args.first().ok_or_else(|| {
                    format!("[Runtime Error] {}::{}() butuh 1 argumen", enum_name, method_name)
                })?;

                for c in &enum_def.cases {
                    if let Some(ref backed) = c.backed_value
                        && self.is_strict_equal(needle, backed)
                    {
                        return Ok(Value::EnumCase(c.clone()));
                    }
                }

                if method_name == "tryFrom" {
                    Ok(Value::Null)
                } else {
                    let msg = format!(
                        "\"{}\" is not a valid backing value for enum {}",
                        needle.to_radr_string(),
                        enum_name
                    );
                    let exc = self.instantiate_class("ValueError", vec![Value::String(msg)])?;
                    self.pending_exception = Some(exc);
                    Err("__RADR_THROW__".to_string())
                }
            }
            custom => {
                let method = enum_def.methods.get(custom).cloned().ok_or_else(|| {
                    format!(
                        "[Runtime Error] Static method '{}::{}()' tidak ditemukan",
                        enum_name, custom
                    )
                })?;

                let mut local_scope = HashMap::new();
                self.bind_params(&method.params, &args, &mut local_scope)?;

                self.scopes.push(local_scope);
                self.class_stack.push(enum_name.to_string());
                let exec_res = self.execute_block(&method.body);
                self.class_stack.pop();
                self.scopes.pop();

                match exec_res? {
                    ControlFlow::Return(v) => Ok(v),
                    ControlFlow::None => Ok(Value::Null),
                    ControlFlow::Throw(exc) => {
                        self.pending_exception = Some(exc);
                        Err("__RADR_THROW__".to_string())
                    }
                    ControlFlow::Exit => Err("__RADR_EXIT__".to_string()),
                    ControlFlow::Break(_) | ControlFlow::Continue(_) => {
                        Err("[Runtime Error] 'break'/'continue' di luar loop".to_string())
                    }
                }
            }
        }
    }

    fn get_class_constant(&self, start_class: &str, member: &str) -> Option<Value> {
        let mut cursor = Some(start_class.to_string());
        while let Some(curr) = cursor {
            if let Some(val) = self.class_constants.get(&(curr.clone(), member.to_string())) {
                return Some(val.clone());
            }
            cursor = self.classes.get(&curr).and_then(|c| c.parent.clone());
        }
        None
    }

    fn get_static_prop(&self, start_class: &str, member: &str) -> Result<Value, String> {
        let mut cursor = Some(start_class.to_string());
        while let Some(curr) = cursor {
            if let Some(val) = self.static_props.get(&(curr.clone(), member.to_string())) {
                return Ok(val.clone());
            }
            cursor = self.classes.get(&curr).and_then(|d| d.parent.clone());
        }
        Err(format!(
            "[Runtime Error] Static property '{}::${}' tidak ditemukan",
            start_class, member
        ))
    }

    fn set_static_prop(&mut self, start_class: &str, member: &str, val: Value) -> Result<(), String> {
        let mut cursor = Some(start_class.to_string());
        while let Some(curr) = cursor {
            let key = (curr.clone(), member.to_string());
            if let Some(slot) = self.static_props.get_mut(&key) {
                *slot = val;
                return Ok(());
            }
            cursor = self.classes.get(&curr).and_then(|d| d.parent.clone());
        }
        Err(format!(
            "[Runtime Error] Static property '{}::${}' tidak ditemukan",
            start_class, member
        ))
    }

    /// True jika `class_name` adalah `target` atau turunannya, atau
    /// mengimplementasikan interface `target` (langsung maupun via parent).
    fn class_satisfies(&self, class_name: &str, target: &str) -> bool {
        let mut current = Some(class_name);
        while let Some(cls) = current {
            if cls == target {
                return true;
            }
            let Some(def) = self.classes.get(cls) else {
                return false;
            };
            if def.interfaces.iter().any(|i| i == target) {
                return true;
            }
            current = def.parent.as_deref();
        }
        false
    }

    fn validate_interfaces(&self, class_name: &str, interfaces: &[String]) -> Result<(), String> {
        for iface_name in interfaces {
            let iface = self.interfaces.get(iface_name).cloned().ok_or_else(|| {
                format!("[Fatal Error] Interface '{}' tidak ditemukan", iface_name)
            })?;
            for sig in &iface.methods {
                let (_, m) = self
                    .find_method_in_hierarchy(class_name, &sig.name)
                    .ok_or_else(|| {
                        format!(
                            "[Fatal Error] Class '{}' harus mengimplementasikan method '{}::{}()'",
                            class_name, iface_name, sig.name
                        )
                    })?;
                if m.params.len() < sig.params.len() {
                    return Err(format!(
                        "[Fatal Error] Method '{}::{}()' memiliki parameter lebih sedikit dari interface '{}'",
                        class_name, sig.name, iface_name
                    ));
                }
            }
        }
        Ok(())
    }

    fn matches_exception_types(&self, exc_val: &Value, expected_types: &[String]) -> bool {
        let actual_class = match exc_val {
            Value::Object(obj_rc) => obj_rc.borrow().class_name.clone(),
            _ => return false,
        };

        let mut cursor = Some(actual_class);
        while let Some(curr) = cursor {
            if expected_types.iter().any(|t| t == &curr) {
                return true;
            }
            cursor = self.classes.get(&curr).and_then(|d| d.parent.clone());
        }
        false
    }

    fn format_uncaught_exception(&self, exc_val: &Value) -> String {
        if let Value::Object(obj_rc) = exc_val {
            let b = obj_rc.borrow();
            let msg = b
                .properties
                .get("message")
                .map(|v| v.to_radr_string())
                .unwrap_or_default();
            return format!("[Uncaught {}] {}", b.class_name, msg);
        }
        format!("[Uncaught Exception] {}", exc_val.to_radr_string())
    }

    // --- Helper JSON Conversion ---

    fn radr_to_json(val: &Value) -> serde_json::Value {
        match val {
            Value::Null => serde_json::Value::Null,
            Value::Bool(b) => serde_json::Value::Bool(*b),
            Value::Int(i) => serde_json::json!(i),
            Value::Float(f) => serde_json::json!(f),
            Value::String(s) => serde_json::Value::String(s.clone()),
            Value::Array(arr) => {
                let is_list = arr
                    .entries
                    .iter()
                    .enumerate()
                    .all(|(i, (k, _))| k == &ArrayKey::Int(i as i64));

                if is_list {
                    let list: Vec<serde_json::Value> = arr
                        .entries
                        .iter()
                        .map(|(_, v)| Self::radr_to_json(v))
                        .collect();
                    serde_json::Value::Array(list)
                } else {
                    let mut map = serde_json::Map::new();
                    for (k, v) in &arr.entries {
                        map.insert(k.to_string(), Self::radr_to_json(v));
                    }
                    serde_json::Value::Object(map)
                }
            }
            Value::Object(obj_rc) => {
                let borrowed = obj_rc.borrow();
                let mut map = serde_json::Map::new();
                for (k, v) in &borrowed.properties {
                    map.insert(k.clone(), Self::radr_to_json(v));
                }
                serde_json::Value::Object(map)
            }
            Value::EnumCase(ec) => match &ec.backed_value {
                Some(inner) => Self::radr_to_json(inner),
                None => serde_json::Value::String(ec.case_name.clone()),
            },
            Value::DbConn(_)
            | Value::UserFunction { .. }
            | Value::ArrowFn { .. }
            | Value::Closure { .. } => {
                serde_json::Value::Null
            }
        }
    }

    fn json_to_radr(val: serde_json::Value) -> Value {
        match val {
            serde_json::Value::Null => Value::Null,
            serde_json::Value::Bool(b) => Value::Bool(b),
            serde_json::Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    Value::Int(i)
                } else {
                    Value::Float(n.as_f64().unwrap_or(0.0))
                }
            }
            serde_json::Value::String(s) => Value::String(s),
            serde_json::Value::Array(items) => {
                let mut arr = RadrArray::new();
                for item in items {
                    arr.push(Self::json_to_radr(item));
                }
                Value::Array(arr)
            }
            serde_json::Value::Object(map) => {
                let mut arr = RadrArray::new();
                for (k, v) in map {
                    arr.set(ArrayKey::Str(k), Self::json_to_radr(v));
                }
                Value::Array(arr)
            }
        }
    }

    // --- Helper Database ---

    fn extract_db_id(val: &Value) -> Result<i64, String> {
        match val {
            Value::DbConn(id) => Ok(*id),
            _ => Err("[Runtime Error] Argumen pertama harus berupa koneksi database dari db_connect()".to_string()),
        }
    }

    fn extract_sql_params(param_arg: Option<&Value>) -> Result<Vec<SqlValue>, String> {
        let Some(val) = param_arg else {
            return Ok(Vec::new());
        };

        let arr = match val {
            Value::Array(a) => a,
            _ => return Err("[Runtime Error] Parameter SQL ke-3 harus berupa array".to_string()),
        };

        let mut sql_params = Vec::with_capacity(arr.entries.len());
        for (_, item) in &arr.entries {
            let converted = match item {
                Value::Int(i) => SqlValue::Integer(*i),
                Value::Float(f) => SqlValue::Real(*f),
                Value::String(s) => SqlValue::Text(s.clone()),
                Value::Bool(b) => SqlValue::Integer(if *b { 1 } else { 0 }),
                Value::Null => SqlValue::Null,
                _ => return Err("[Runtime Error] Tipe data parameter SQL tidak didukung".to_string()),
            };
            sql_params.push(converted);
        }
        Ok(sql_params)
    }

    // --- Manajemen Variabel & Assignment ---

    fn current_scope(&self) -> &HashMap<String, Value> {
        self.scopes.last().expect("Scope stack kosong")
    }

    fn current_scope_mut(&mut self) -> &mut HashMap<String, Value> {
        self.scopes.last_mut().expect("Scope stack kosong")
    }

    fn get_var(&self, name: &str) -> Result<Value, String> {
        if self.is_global_bound(name)
            && let Some(global_scope) = self.scopes.first()
            && let Some(v) = global_scope.get(name)
        {
            return Ok(v.clone());
        }
        self.current_scope()
            .get(name)
            .cloned()
            .ok_or_else(|| format!("[Runtime Error] Variabel '${}' belum didefinisikan", name))
    }

    fn is_global_bound(&self, name: &str) -> bool {
        self.global_bindings
            .last()
            .is_some_and(|frame| frame.contains(name))
    }

    fn set_var(&mut self, name: &str, value: Value) {
        if self.is_global_bound(name)
            && let Some(global_scope) = self.scopes.first_mut()
        {
            global_scope.insert(name.to_string(), value);
            return;
        }
        self.current_scope_mut().insert(name.to_string(), value);
    }

    fn unset_target(&mut self, target: &Expr) -> Result<(), String> {
        match target {
            Expr::Variable(name) => {
                self.current_scope_mut().remove(name);
                Ok(())
            }
            Expr::MemberAccess { object, member } => {
                let obj_val = self.eval_expr(object)?;
                match obj_val {
                    Value::Object(obj_rc) => {
                        obj_rc.borrow_mut().properties.remove(member);
                        Ok(())
                    }
                    _ => Err("[Runtime Error] Tidak bisa menghapus properti pada tipe bukan object".to_string()),
                }
            }
            Expr::IndexAccess { .. } => {
                let mut indices = Vec::new();
                let mut current = target;
                while let Expr::IndexAccess { target: inner, index } = current {
                    let key_opt = match index {
                        Some(idx_expr) => Some(self.eval_expr(idx_expr)?.to_array_key()?),
                        None => None,
                    };
                    indices.push(key_opt);
                    current = inner;
                }
                indices.reverse();

                let root_name = match current {
                    Expr::Variable(name) => name.clone(),
                    _ => return Err("[Runtime Error] Target unset array tidak valid".to_string()),
                };

                let Some(mut root_val) = self.current_scope().get(&root_name).cloned() else {
                    return Ok(());
                };

                Self::remove_nested_index(&mut root_val, &indices)?;
                self.set_var(&root_name, root_val);
                Ok(())
            }
            _ => Err("[Runtime Error] Target unset tidak valid".to_string()),
        }
    }

    fn remove_nested_index(
        current_val: &mut Value,
        indices: &[Option<ArrayKey>],
    ) -> Result<(), String> {
        let Some((first, rest)) = indices.split_first() else {
            return Err("[Runtime Error] Target unset tidak valid".to_string());
        };
        let arr = match current_val {
            Value::Array(a) => a,
            _ => return Ok(()),
        };

        if rest.is_empty() {
            if let Some(key) = first {
                arr.entries.retain(|(k, _)| k != key);
            }
            return Ok(());
        }

        let key = first
            .as_ref()
            .ok_or("[Runtime Error] Tidak bisa memakai '[]' di tengah rantai indeks")?;
        if let Some((_, next_val)) = arr.entries.iter_mut().find(|(k, _)| k == key) {
            Self::remove_nested_index(next_val, rest)?;
        }
        Ok(())
    }

    fn assign_target(&mut self, target: &Expr, value: Value) -> Result<(), String> {
        match target {
            Expr::Variable(name) => {
                self.set_var(name, value);
                Ok(())
            }
            Expr::MemberAccess { object, member } => {
                let obj_val = self.eval_expr(object)?;
                match obj_val {
                    Value::Object(obj_rc) => {
                        obj_rc.borrow_mut().properties.insert(member.clone(), value);
                        Ok(())
                    }
                    _ => Err("[Runtime Error] Tidak bisa mengisi properti pada tipe bukan object".to_string()),
                }
            }
            Expr::StaticAccess { class_name, member } => {
                let target_class = self.resolve_class_keyword(class_name)?;
                self.set_static_prop(&target_class, member, value)
            }
            Expr::IndexAccess { .. } => {
                let mut indices = Vec::new();
                let mut current = target;
                while let Expr::IndexAccess { target: inner, index } = current {
                    let key_opt = match index {
                        Some(idx_expr) => Some(self.eval_expr(idx_expr)?.to_array_key()?),
                        None => None,
                    };
                    indices.push(key_opt);
                    current = inner;
                }
                indices.reverse();

                let root_name = match current {
                    Expr::Variable(name) => name.clone(),
                    _ => return Err("[Runtime Error] Target assignment array tidak valid".to_string()),
                };

                let mut root_val = self
                    .current_scope()
                    .get(&root_name)
                    .cloned()
                    .unwrap_or_else(|| Value::Array(RadrArray::new()));

                Self::write_nested_index(&mut root_val, &indices, value)?;
                self.set_var(&root_name, root_val);
                Ok(())
            }
            _ => Err("[Runtime Error] Target assignment tidak valid".to_string()),
        }
    }

    fn write_nested_index(
        current_val: &mut Value,
        indices: &[Option<ArrayKey>],
        new_value: Value,
    ) -> Result<(), String> {
        if indices.is_empty() {
            *current_val = new_value;
            return Ok(());
        }

        let arr = match current_val {
            Value::Array(a) => a,
            _ => return Err("[Runtime Error] Mencoba mengisi indeks pada nilai bukan array".to_string()),
        };

        let (first, rest) = indices.split_first().unwrap();

        if rest.is_empty() {
            match first {
                Some(key) => arr.set(key.clone(), new_value),
                None => arr.push(new_value),
            }
            return Ok(());
        }

        let key = first
            .as_ref()
            .ok_or("[Runtime Error] Tidak bisa memakai '[]' di tengah rantai indeks")?;

        if arr.get(key).is_none() {
            arr.set(key.clone(), Value::Array(RadrArray::new()));
        }

        let next_val = arr
            .entries
            .iter_mut()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
            .unwrap();

        Self::write_nested_index(next_val, rest, new_value)
    }

    // --- Helper Operasi Aritmatika & Perbandingan ---

    fn numeric_op<FI, FF>(&self, l: &Value, r: &Value, int_op: FI, float_op: FF) -> Result<Value, String>
    where
        FI: Fn(i64, i64) -> i64,
        FF: Fn(f64, f64) -> f64,
    {
        match (l, r) {
            (Value::Int(a), Value::Int(b)) => Ok(Value::Int(int_op(*a, *b))),
            (Value::Float(a), Value::Float(b)) => Ok(Value::Float(float_op(*a, *b))),
            (Value::Int(a), Value::Float(b)) => Ok(Value::Float(float_op(*a as f64, *b))),
            (Value::Float(a), Value::Int(b)) => Ok(Value::Float(float_op(*a, *b as f64))),
            _ => Err("[Runtime Error] Operasi aritmatika membutuhkan tipe numerik".to_string()),
        }
    }

    fn compare_op<FI, FF>(&self, l: &Value, r: &Value, int_cmp: FI, float_cmp: FF) -> Result<Value, String>
    where
        FI: Fn(i64, i64) -> bool,
        FF: Fn(f64, f64) -> bool,
    {
        let to_num = |v: &Value| -> Option<f64> {
            match v {
                Value::Int(i) => Some(*i as f64),
                Value::Float(f) => Some(*f),
                Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
                Value::Null => Some(0.0),
                Value::String(s) => s.trim().parse::<f64>().ok(),
                _ => None,
            }
        };

        match (l, r) {
            (Value::Int(a), Value::Int(b)) => Ok(Value::Bool(int_cmp(*a, *b))),
            (Value::Float(a), Value::Float(b)) => Ok(Value::Bool(float_cmp(*a, *b))),
            (Value::Int(a), Value::Float(b)) => Ok(Value::Bool(float_cmp(*a as f64, *b))),
            (Value::Float(a), Value::Int(b)) => Ok(Value::Bool(float_cmp(*a, *b as f64))),
            (Value::String(a), Value::String(b)) => {
                if let (Ok(na), Ok(nb)) = (a.trim().parse::<f64>(), b.trim().parse::<f64>()) {
                    Ok(Value::Bool(float_cmp(na, nb)))
                } else {
                    let ord = a.cmp(b);
                    let res = match ord {
                        std::cmp::Ordering::Less => int_cmp(-1, 0),
                        std::cmp::Ordering::Equal => int_cmp(0, 0),
                        std::cmp::Ordering::Greater => int_cmp(1, 0),
                    };
                    Ok(Value::Bool(res))
                }
            }
            _ => {
                if let (Some(na), Some(nb)) = (to_num(l), to_num(r)) {
                    Ok(Value::Bool(float_cmp(na, nb)))
                } else {
                    Err(format!(
                        "[Runtime Error] Tipe data tidak dapat dibandingkan ({:?} vs {:?})",
                        l, r
                    ))
                }
            }
        }
    }

    fn compare_values(&self, l: &Value, r: &Value) -> Result<i64, String> {
        let to_num = |v: &Value| -> Option<f64> {
            match v {
                Value::Int(i) => Some(*i as f64),
                Value::Float(f) => Some(*f),
                Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
                Value::Null => Some(0.0),
                Value::String(s) => s.trim().parse::<f64>().ok(),
                _ => None,
            }
        };

        match (l, r) {
            (Value::Int(a), Value::Int(b)) => Ok(a.cmp(b) as i64),
            (Value::Float(a), Value::Float(b)) => {
                if a < b { Ok(-1) } else if a > b { Ok(1) } else { Ok(0) }
            }
            (Value::Int(a), Value::Float(b)) => {
                let a_f = *a as f64;
                if a_f < *b { Ok(-1) } else if a_f > *b { Ok(1) } else { Ok(0) }
            }
            (Value::Float(a), Value::Int(b)) => {
                let b_f = *b as f64;
                if *a < b_f { Ok(-1) } else if *a > b_f { Ok(1) } else { Ok(0) }
            }
            (Value::String(a), Value::String(b)) => {
                if let (Ok(na), Ok(nb)) = (a.trim().parse::<f64>(), b.trim().parse::<f64>()) {
                    if na < nb { Ok(-1) } else if na > nb { Ok(1) } else { Ok(0) }
                } else {
                    Ok(a.cmp(b) as i64)
                }
            }
            _ => {
                if let (Some(na), Some(nb)) = (to_num(l), to_num(r)) {
                    if na < nb { Ok(-1) } else if na > nb { Ok(1) } else { Ok(0) }
                } else {
                    Err(format!(
                        "[Runtime Error] Tipe data tidak dapat dibandingkan ({:?} vs {:?})",
                        l, r
                    ))
                }
            }
        }
    }

    fn is_zero(&self, val: &Value) -> bool {
        match val {
            Value::Int(0) => true,
            Value::Float(f) => *f == 0.0,
            _ => false,
        }
    }

    fn is_strict_equal(&self, l: &Value, r: &Value) -> bool {
        match (l, r) {
            (Value::Int(a), Value::Int(b)) => a == b,
            (Value::Float(a), Value::Float(b)) => a == b,
            (Value::String(a), Value::String(b)) => a == b,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Null, Value::Null) => true,
            (Value::Array(a), Value::Array(b)) => a == b,
            (Value::Object(a), Value::Object(b)) => Rc::ptr_eq(a, b),
            (Value::EnumCase(a), Value::EnumCase(b)) => {
                a.enum_name == b.enum_name && a.case_name == b.case_name
            }
            _ => false,
        }
    }

    fn is_loose_equal(&self, l: &Value, r: &Value) -> bool {
        if self.is_strict_equal(l, r) {
            return true;
        }
        match (l, r) {
            (Value::Int(a), Value::Float(b)) => (*a as f64) == *b,
            (Value::Float(a), Value::Int(b)) => *a == (*b as f64),
            (Value::Int(a), Value::String(b)) | (Value::String(b), Value::Int(a)) => {
                b.parse::<i64>().map(|parsed| parsed == *a).unwrap_or(false)
            }
            (Value::Bool(b), other) | (other, Value::Bool(b)) => *b == other.is_truthy(),
            (Value::Null, Value::String(s)) | (Value::String(s), Value::Null) => s.is_empty(),
            _ => false,
        }
    }

    fn eval_safe_lookup(&mut self, expr: &Expr) -> Option<Value> {
        match expr {
            Expr::Variable(name) => self.get_var(name).ok(),
            Expr::IndexAccess { target, index: Some(idx_expr) } => {
                let container = self.eval_safe_lookup(target)?;
                let idx_val = self.eval_expr(idx_expr).ok()?;
                if let Value::Array(arr) = container {
                    let key = match idx_val {
                        Value::Int(n) => ArrayKey::Int(n),
                        other => ArrayKey::Str(other.to_radr_string()),
                    };
                    arr.entries
                        .iter()
                        .find(|(k, _)| k == &key)
                        .map(|(_, v)| v.clone())
                } else {
                    None
                }
            }
            Expr::MemberAccess { object, member } => {
                let obj = self.eval_safe_lookup(object)?;
                if let Value::Object(obj_rc) = obj {
                    obj_rc.borrow().properties.get(member).cloned()
                } else {
                    None
                }
            }
            other => self.eval_expr(other).ok(),
        }
    }

    /// Bind parameter (default + variadic) ke scope baru.
    fn bind_params(&mut self, params: &[Param], args: &[Value], scope: &mut HashMap<String, Value>) -> Result<(), String> {
        let mut idx = 0;
        for p in params {
            if p.variadic {
                let mut arr = RadrArray::new();
                for v in args.iter().skip(idx) {
                    arr.push(v.clone());
                }
                scope.insert(p.name.clone(), Value::Array(arr));
                idx = args.len();
                continue;
            }
            let val = match args.get(idx) {
                Some(v) => v.clone(),
                None => match &p.default {
                    Some(expr) => self.eval_expr(expr)?,
                    None => Value::Null,
                },
            };
            scope.insert(p.name.clone(), val);
            idx += 1;
        }
        Ok(())
    }

    fn call_user_callable(&mut self, func_val: Value, args: Vec<Value>) -> Result<Value, String> {
        match func_val {
            Value::UserFunction { params, body } => {
                let mut local_scope = HashMap::new();
                self.bind_params(&params, &args, &mut local_scope)?;
                self.scopes.push(local_scope);
                self.global_bindings.push(HashSet::new());
                let exec_res = self.execute_block(&body);
                self.global_bindings.pop();
                self.scopes.pop();

                match exec_res? {
                    ControlFlow::Return(v) => Ok(v),
                    ControlFlow::None => Ok(Value::Null),
                    ControlFlow::Exit => Err("__RADR_EXIT__".to_string()),
                    ControlFlow::Throw(err_val) => Err(format!(
                        "[Uncaught Exception] {}",
                        err_val.to_radr_string()
                    )),
                    ControlFlow::Break(_) | ControlFlow::Continue(_) => {
                        Err("[Runtime Error] 'break'/'continue' di luar loop".to_string())
                    }
                }
            }
            Value::Closure {
                params,
                captured,
                body,
            } => {
                let mut local_scope: HashMap<String, Value> = captured.into_iter().collect();
                self.bind_params(&params, &args, &mut local_scope)?;
                self.scopes.push(local_scope);
                self.global_bindings.push(HashSet::new());
                let exec_res = self.execute_block(&body);
                self.global_bindings.pop();
                self.scopes.pop();

                match exec_res? {
                    ControlFlow::Return(v) => Ok(v),
                    ControlFlow::None => Ok(Value::Null),
                    ControlFlow::Exit => Err("__RADR_EXIT__".to_string()),
                    ControlFlow::Throw(err_val) => Err(format!(
                        "[Uncaught Exception] {}",
                        err_val.to_radr_string()
                    )),
                    ControlFlow::Break(_) | ControlFlow::Continue(_) => {
                        Err("[Runtime Error] 'break'/'continue' di luar loop".to_string())
                    }
                }
            }
            Value::ArrowFn { params, body } => {
                let mut local_scope = HashMap::new();
                self.bind_params(&params, &args, &mut local_scope)?;
                self.scopes.push(local_scope);
                let result = self.eval_expr(&body);
                self.scopes.pop();
                result
            }
            _ => Err("[Runtime Error] Nilai bukan fungsi yang dapat dipanggil".to_string()),
        }
    }
}

