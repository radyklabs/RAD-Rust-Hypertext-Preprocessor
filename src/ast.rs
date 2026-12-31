#[derive(Debug, Clone, PartialEq)]
pub struct UseImport {
    pub path: String,
    pub alias: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stmt {
    RawHtml(String),
    DeclareStrict(bool),
    Namespace {
        name: Option<String>,
        body: Option<Vec<Stmt>>,
    },
    Use {
        imports: Vec<UseImport>,
    },
    UseFunction {
        imports: Vec<UseImport>,
    },
    UseConst {
        imports: Vec<UseImport>,
    },
    Echo(Vec<Expr>),
    ExprEval(Expr),
    If {
        condition: Expr,
        then_branch: Vec<Stmt>,
        else_if_branches: Vec<(Expr, Vec<Stmt>)>,
        else_branch: Option<Vec<Stmt>>,
    },
    While {
        condition: Expr,
        body: Vec<Stmt>,
    },
    ForEach {
        iterable: Expr,
        key_var: Option<String>,
        value_var: String,
        body: Vec<Stmt>,
    },
    Function {
        name: String,
        params: Vec<Param>,
        body: Vec<Stmt>,
        return_type: Option<TypeHint>,
    },
    For {
        init: Vec<Expr>,
        condition: Option<Expr>,
        update: Vec<Expr>,
        body: Vec<Stmt>,
    },
    DoWhile {
        body: Vec<Stmt>,
        condition: Expr,
    },
    Switch {
        subject: Expr,
        cases: Vec<SwitchCase>,
    },
    Break(Option<u32>),
    Continue(Option<u32>),
    Unset(Vec<Expr>),
    Const {
        name: String,
        value: Expr,
    },
    Global(Vec<String>),
    Return(Option<Expr>),
    ClassDecl {
        name: String,
        parent: Option<String>,
        interfaces: Vec<String>,
        is_abstract: bool,
        is_final: bool,
        is_readonly: bool,
        traits: Vec<String>,
        properties: Vec<PropertyDecl>,
        constants: Vec<(String, Expr)>,
        methods: Vec<MethodDecl>,
    },
    InterfaceDecl {
        name: String,
        methods: Vec<MethodSignature>,
    },
    TraitDecl {
        name: String,
        properties: Vec<PropertyDecl>,
        methods: Vec<MethodDecl>,
    },
    EnumDecl {
        name: String,
        backed_type: Option<String>, // Some("string") atau Some("int")
        interfaces: Vec<String>,
        cases: Vec<EnumCaseDecl>,
        methods: Vec<MethodDecl>,
    },
    TryCatch {
        try_block: Vec<Stmt>,
        catches: Vec<CatchClause>,
        finally_block: Option<Vec<Stmt>>,
    },
    Throw(Expr),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Visibility {
    Public,
    Protected,
    Private,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TypeHint {
    Int,
    Float,
    String,
    Bool,
    Array,
    Object,
    Callable,
    Mixed,
    Void,
    Never,
    Self_,
    Static,
    #[allow(dead_code)]
    Class(String),
    Nullable(Box<TypeHint>),
    Union(Vec<TypeHint>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct PropertyDecl {
    pub name: String,
    pub visibility: Visibility,
    pub is_static: bool,
    pub is_readonly: bool,
    pub type_hint: Option<TypeHint>,
    pub default: Option<Expr>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MethodDecl {
    pub name: String,
    pub visibility: Visibility,
    pub is_static: bool,
    pub is_abstract: bool,
    pub is_final: bool,
    pub is_readonly: bool,
    pub type_hint: Option<TypeHint>,
    pub return_type: Option<TypeHint>,
    pub params: Vec<Param>,
    pub body: Vec<Stmt>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MethodSignature {
    pub name: String,
    pub visibility: Visibility,
    pub is_static: bool,
    pub is_abstract: bool,
    pub type_hint: Option<TypeHint>,
    pub return_type: Option<TypeHint>,
    pub params: Vec<Param>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub name: String,
    pub type_hint: Option<TypeHint>,
    pub default: Option<Expr>,
    pub variadic: bool,
    pub is_by_ref: bool,
    pub visibility: Option<Visibility>,
    pub is_readonly: bool,
}


#[derive(Debug, Clone, PartialEq)]
pub struct ArrayPatternEntry {
    pub key: Option<Expr>,
    pub target: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SwitchCase {
    /// `None` untuk `default:`
    pub patterns: Option<Vec<Expr>>,
    pub body: Vec<Stmt>,
}


#[derive(Debug, Clone, PartialEq)]
pub struct EnumCaseDecl {
    pub name: String,
    pub value: Option<Expr>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CatchClause {
    pub types: Vec<String>,
    pub var_name: Option<String>,
    pub body: Vec<Stmt>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Literal {
    Int(i64),
    Float(f64),
    String(String),
    Bool(bool),
    Null,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum UnaryOp {
    Negate, // -
    Not,    // !
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BinaryOp {
    Add,              // +
    Sub,              // -
    Mul,              // *
    Div,              // /
    Mod,              // %
    Concat,           // .
    Eq,               // ==
    StrictEq,         // ===
    NotEq,            // !=
    StrictNotEq,      // !==
    Lt,               // <
    Gt,               // >
    LtEq,             // <=
    GtEq,             // >=
    And,              // &&
    Or,               // ||
    Spaceship,        // <=>
    Power,            // **
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CompoundAssignOp {
    Plus,       // +=
    Minus,      // -=
    Mul,        // *=
    Div,        // /=
    Mod,        // %=
    Concat,     // .=
    Coalesce,   // ??=
}

#[derive(Debug, Clone, PartialEq)]
pub struct ArrayEntry {
    pub key: Option<Expr>,
    pub value: Expr,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MatchArm {
    pub patterns: Option<Vec<Expr>>, // None untuk lengan `default => ...`
    pub body: Expr,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum IncludeKind {
    Include,
    IncludeOnce,
    Require,
    RequireOnce,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Attribute {
    pub name: String,
    pub args: Vec<Arg>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Arg {
    pub name: Option<String>,
    pub value: Expr,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Literal(Literal),
    Variable(String),
    Assign {
        target: Box<Expr>, // Bisa Variable atau IndexAccess ($arr["k"] = "v")
        value: Box<Expr>,
    },
    Unary {
        op: UnaryOp,
        right: Box<Expr>,
    },
    Binary {
        left: Box<Expr>,
        op: BinaryOp,
        right: Box<Expr>,
    },
    Call {
        callee: String,
        args: Vec<Arg>,
    },
    /// `"..."` dengan interpolasi: `"Halo $name"` → `[Lit("Halo "), Variable("name")]`.
    InterpolatedString(Vec<Expr>),
    /// `$fn(...)` atau `$obj->prop(...)`
    DynamicCall {
        callee: Box<Expr>,
        args: Vec<Arg>,
    },
    Spread(Box<Expr>),
    ConstantAccess(String),
    Array(Vec<ArrayEntry>),
    IndexAccess {
        target: Box<Expr>,
        index: Option<Box<Expr>>, // None untuk syntax append: $arr[] = 10
    },
    Match {
        subject: Box<Expr>,
        arms: Vec<MatchArm>,
    },
    Throw(Box<Expr>),
    // PHP 8.1 first-class callable syntax: strlen(...)
    ClosureFromFunction(String),
    ClosureFromMethod { object: Box<Expr>, method: String },
    ClosureFromStatic { class_name: String, method: String },
    ArrowFn {
        params: Vec<Param>,
        body: Box<Expr>,
    },
    Closure {
        params: Vec<Param>,
        uses: Vec<String>,
        body: Vec<Stmt>,
    },
    ArrayDestructure {
        targets: Vec<ArrayPatternEntry>,
        value: Box<Expr>,
    },
    Include {
        kind: IncludeKind,
        path: Box<Expr>,
    },
    Die(Option<Box<Expr>>),
    Clone(Box<Expr>),
    New {
        class_name: String,
        args: Vec<Arg>,
    },
    AnonymousClass {
        parent: Option<String>,
        interfaces: Vec<String>,
        properties: Vec<PropertyDecl>,
        methods: Vec<MethodDecl>,
    },
    MemberAccess {
        object: Box<Expr>,
        member: String,
    },
    MethodCall {
        object: Box<Expr>,
        method: String,
        args: Vec<Arg>,
    },
    NullsafeMemberAccess {
        object: Box<Expr>,
        member: String,
    },
    NullsafeMethodCall {
        object: Box<Expr>,
        method: String,
        args: Vec<Arg>,
    },
    StaticAccess {
        class_name: String,
        member: String,
    },
    StaticCall {
        class_name: String,
        method: String,
        args: Vec<Arg>,
    },
    Isset(Vec<Expr>),
    Empty(Box<Expr>),
    // Phase 1 expressions
    NullCoalesce {
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Elvis {
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Ternary {
        condition: Box<Expr>,
        then_expr: Box<Expr>,
        else_expr: Box<Expr>,
    },
    Instanceof {
        object: Box<Expr>,
        class_name: String,
    },
    Cast {
        target_type: String,
        expr: Box<Expr>,
    },
    PreIncrement(Box<Expr>),
    PreDecrement(Box<Expr>),
    PostIncrement(Box<Expr>),
    PostDecrement(Box<Expr>),
    CompoundAssign {
        target: Box<Expr>,
        op: CompoundAssignOp,
        value: Box<Expr>,
    },
    ErrorSuppress(Box<Expr>),
}
