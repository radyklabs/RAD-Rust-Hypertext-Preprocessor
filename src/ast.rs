#[derive(Debug, Clone, PartialEq)]
pub enum Stmt {
    RawHtml(String),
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
        params: Vec<String>,
        body: Vec<Stmt>,
    },
    Return(Option<Expr>),
    ClassDecl {
        name: String,
        parent: Option<String>,
        interfaces: Vec<String>,
        traits: Vec<String>,
        properties: Vec<PropertyDecl>,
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
pub struct PropertyDecl {
    pub name: String,
    pub is_static: bool,
    pub default: Option<Expr>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MethodDecl {
    pub name: String,
    pub is_static: bool,
    pub params: Vec<String>,
    pub body: Vec<Stmt>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MethodSignature {
    pub name: String,
    pub is_static: bool,
    pub params: Vec<String>,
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
        args: Vec<Expr>,
    },
    /// `"..."` dengan interpolasi: `"Halo $name"` → `[Lit("Halo "), Variable("name")]`.
    InterpolatedString(Vec<Expr>),
    Array(Vec<ArrayEntry>),
    IndexAccess {
        target: Box<Expr>,
        index: Option<Box<Expr>>, // None untuk syntax append: $arr[] = 10
    },
    Match {
        subject: Box<Expr>,
        arms: Vec<MatchArm>,
    },
    ArrowFn {
        params: Vec<String>,
        body: Box<Expr>,
    },
    Include {
        kind: IncludeKind,
        path: Box<Expr>,
    },
    Die(Option<Box<Expr>>),
    New {
        class_name: String,
        args: Vec<Expr>,
    },
    MemberAccess {
        object: Box<Expr>,
        member: String,
    },
    MethodCall {
        object: Box<Expr>,
        method: String,
        args: Vec<Expr>,
    },
    StaticAccess {
        class_name: String,
        member: String,
    },
    StaticCall {
        class_name: String,
        method: String,
        args: Vec<Expr>,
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
