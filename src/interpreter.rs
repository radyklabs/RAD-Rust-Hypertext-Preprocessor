use crate::ast::{
    Arg, BinaryOp, CompoundAssignOp, Expr, IncludeKind, Literal, MethodDecl, MethodSignature, Param,
    PropertyDecl, Stmt, TypeHint, UnaryOp, Visibility,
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
use digest::Digest;

enum ControlFlow {
    None,
    Return(Value),
    Throw(Value),
    Exit,
    Break(u32),
    Continue(u32),
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
struct ClassDef {
    _name: String,
    parent: Option<String>,
    interfaces: Vec<String>,
    is_abstract: bool,
    is_final: bool,
    is_readonly: bool,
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
    /// Stack kelas yang sedang dipanggil (untuk Late Static Binding `static::`).
    called_class_stack: Vec<String>,
    /// Mode ketat tipe dari `declare(strict_types=1)`.
    strict_types: bool,
    db_connections: HashMap<i64, Connection>,
    next_db_id: i64,
    current_file: Option<PathBuf>,
    included_files: HashSet<PathBuf>,
    pending_exception: Option<Value>,
    pub response_status: u16,
    pub response_headers: Vec<(String, String)>,
    pub output: String,
    /// Session data keyed by session id -> var map (ponytail: in-memory only; upgrade to file/db store).
    pub session_data: HashMap<String, HashMap<String, Value>>,
    pub session_id: Option<String>,
    pub session_started: bool,
    /// Set when session_destroy() dipanggil; server harus menghapus file sesi.
    pub session_destroyed: bool,
    // Phase 4: namespace resolution
    current_namespace: Option<String>,
    use_aliases: HashMap<String, String>,
    use_function_aliases: HashMap<String, String>,
    use_const_aliases: HashMap<String, String>,
    autoloaders: Vec<Value>,
    function_stack: Vec<String>,
    last_json_error: i64,
    last_json_error_msg: String,
    last_preg_error: i64,
}

fn plain_params(names: &[&str]) -> Vec<Param> {
    names
        .iter()
        .map(|n| Param {
            name: n.to_string(),
            type_hint: None,
            default: None,
            variadic: false,
            is_by_ref: false,
            visibility: None,
            is_readonly: false,
        })
        .collect()
}

/// sprintf width: digits before `.` (ignoring flags).
fn spec_width(spec: &str) -> usize {
    spec.split('.')
        .next()
        .unwrap_or("")
        .trim_start_matches(['-', '+', ' ', '#'])
        .trim_start_matches('0')
        .parse::<usize>()
        .unwrap_or(0)
}

/// sprintf precision: digits after `.`.
fn spec_precision(spec: &str) -> Option<usize> {
    spec.split_once('.').and_then(|(_, p)| p.parse::<usize>().ok())
}

/// PHP `urlencode()` byte rules: A-Za-z0-9-_. literal, space -> `+`, else %XX.
fn url_encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

/// PHP `urldecode()`: `+` -> space, %XX -> byte (lossy UTF-8 at the end).
fn url_decode_component(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hex = &s[i + 1..i + 3];
                match u8::from_str_radix(hex, 16) {
                    Ok(b) => {
                        out.push(b);
                        i += 3;
                    }
                    Err(_) => {
                        out.push(b'%');
                        i += 1;
                    }
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn base64_encode_bytes(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        out.push(T[((b0 >> 2) & 0x3f) as usize] as char);
        out.push(T[(((b0 << 4) | (b1 >> 4)) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 { T[(((b1 << 2) | (b2 >> 6)) & 0x3f) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[(b2 & 0x3f) as usize] as char } else { '=' });
    }
    out
}

fn base64_decode_bytes(s: &str) -> Option<Vec<u8>> {
    fn val(b: u8) -> Option<u8> {
        match b { b'A'..=b'Z' => Some(b-b'A'), b'a'..=b'z' => Some(b-b'a'+26), b'0'..=b'9' => Some(b-b'0'+52), b'+'=>Some(62), b'/'=>Some(63), _=>None }
    }
    let clean: Vec<u8> = s.bytes().filter(|b| !b" \n\r\t".contains(b)).collect();
    let mut out = Vec::with_capacity(clean.len()*3/4);
    let mut i=0;
    while i < clean.len() {
        if clean[i] == b'=' { break; }
        let a = val(clean[i])?;
        let b = val(*clean.get(i+1).unwrap_or(&b'='))?;
        out.push((a<<2) | (b>>4));
        let c = *clean.get(i+2).unwrap_or(&b'=');
        if c == b'=' { break; }
        let cv = val(c)?;
        out.push(((b&0x0f)<<4) | (cv>>2));
        let d = *clean.get(i+3).unwrap_or(&b'=');
        if d == b'=' { break; }
        let dv = val(d)?;
        out.push(((cv&0x03)<<6) | dv);
        i += 4;
    }
    Some(out)
}

fn php_date_format(fmt: &str, ts: i64, utc: bool) -> String {
    // ponytail: minimal PHP date tokens (Y m d H i s U l D M F y n j G g A a). Local=UTC offset 0 unless system tz; uses UTC math + local offset best-effort.
    let (sec, min, hour, day, month, year, wday) = unix_to_parts(ts, utc);
    let mut out = String::new();
    let mut chars = fmt.chars();
    while let Some(c) = chars.next() {
        let rep = match c {
            'Y' => format!("{:04}", year),
            'y' => format!("{:02}", (year % 100).abs()),
            'm' => format!("{:02}", month),
            'n' => format!("{}", month),
            'd' => format!("{:02}", day),
            'j' => format!("{}", day),
            'H' => format!("{:02}", hour),
            'G' => format!("{}", hour),
            'i' => format!("{:02}", min),
            's' => format!("{:02}", sec),
            'U' => format!("{}", ts),
            'g' => { let h = hour % 12; format!("{}", if h == 0 { 12 } else { h }) }
            'h' => { let h = hour % 12; format!("{:02}", if h == 0 { 12 } else { h }) }
            'A' => (if hour < 12 { "AM" } else { "PM" }).to_string(),
            'a' => (if hour < 12 { "am" } else { "pm" }).to_string(),
            'l' => ["Sunday","Monday","Tuesday","Wednesday","Thursday","Friday","Saturday"][wday as usize % 7].to_string(),
            'D' => ["Sun","Mon","Tue","Wed","Thu","Fri","Sat"][wday as usize % 7].to_string(),
            'M' => ["Jan","Feb","Mar","Apr","May","Jun","Jul","Aug","Sep","Oct","Nov","Dec"][(month as usize).saturating_sub(1)%12].to_string(),
            'F' => ["January","February","March","April","May","June","July","August","September","October","November","December"][(month as usize).saturating_sub(1)%12].to_string(),
            '\\' => { if let Some(n)=chars.next(){ out.push(n); continue; } else { "".to_string() } }
            _ => c.to_string(),
        };
        out.push_str(&rep);
    }
    out
}

fn unix_to_parts(ts: i64, utc: bool) -> (i64,i64,i64,i64,i64,i64,i64) {
    // Civil-from-days (Howard Hinnant). Local mode: apply system UTC offset.
    let t = ts;
    if !utc {
        // ponytail: local == UTC in this runtime; upgrade with chrono/time crate when tz needed.
        let _ = utc;
    }
    let days = t.div_euclid(86400);
    let sod = t.rem_euclid(86400);
    let hour = sod / 3600;
    let min = (sod % 3600) / 60;
    let sec = sod % 60;
    // civil_from_days
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe/1460 + doe/36524 - doe/146096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365*yoe + yoe/4 - yoe/100);
    let mp = (5*doy + 2)/153;
    let d = (doy - (153*mp+2)/5 + 1) as i64;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as i64;
    let year = y + if m <= 2 { 1 } else { 0 };
    let wday = (days + 4).rem_euclid(7); // 1970-01-01 was Thu
    (sec,min,hour,d,m,year,wday)
}

fn php_mktime(h:i64,mi:i64,s:i64,mo:i64,d:i64,y:i64) -> i64 {
    // Howard Hinnant civil_to_days
    let mut y2 = y + (mo - 1).div_euclid(12);
    let m2 = (mo - 1).rem_euclid(12) + 1;
    y2 -= if m2 <= 2 { 1 } else { 0 };
    let era = if y2 >= 0 { y2 } else { y2 - 399 } / 400;
    let yoe = (y2 - era * 400) as u64;
    let m2u = m2 as u64;
    let doy = (153 * (if m2u > 2 { m2u - 3 } else { m2u + 9 }) + 2) / 5 + (d as u64) - 1;
    let doe = yoe * 365 + yoe/4 - yoe/100 + doy;
    let days = era * 146097 + doe as i64 - 719468;
    days * 86400 + h*3600 + mi*60 + s
}

fn php_strtotime(s: &str, base: i64) -> Option<i64> {
    let t = s.trim().to_lowercase();
    if t == "now" { return Some(base); }
    if let Ok(n) = t.parse::<i64>() { return Some(n); }
    // relative: "+N unit" / "-N unit"
    let mut parts = t.split_whitespace();
    let first = parts.next()?;
    if let Some(sign) = first.chars().next() && matches!(sign, '+' | '-') {
        let num: i64 = first.parse().ok()?;
        let unit = parts.next().unwrap_or("seconds");
        let secs = match unit.trim_end_matches('s') {
            "second" => 1, "minute" => 60, "hour" => 3600, "day" => 86400, "week" => 604800,
            "month" => 2_592_000, "year" => 31_536_000, _ => return None,
        };
        return Some(base + num * secs);
    }
    // absolute: YYYY-MM-DD or YYYY-MM-DD HH:MM:SS
    let (date_part, time_part) = t.split_once([' ', 'T']).unwrap_or((t.as_str(), ""));
    let d: Vec<&str> = date_part.split('-').collect();
    if d.len()==3 {
        let y=d[0].parse().ok()?; let mo=d[1].parse().ok()?; let da=d[2].parse().ok()?;
        let (hh,mm,ss) = if time_part.is_empty() { (0,0,0) } else {
            let tp: Vec<&str> = time_part.split(':').collect();
            (tp.first().and_then(|x| x.parse().ok()).unwrap_or(0), tp.get(1).and_then(|x| x.parse().ok()).unwrap_or(0), tp.get(2).and_then(|x| x.parse().ok()).unwrap_or(0))
        };
        return Some(php_mktime(hh,mm,ss,mo,da,y));
    }
    None
}

fn glob_match(pat:&str, name:&str) -> bool {
    // simple * and ? matcher
    let (mut pi, mut ni) = (0usize, 0usize);
    let p: Vec<char>=pat.chars().collect();
    let n: Vec<char>=name.chars().collect();
    let (mut star_p, mut star_n) = (None, 0usize);
    while ni < n.len() {
        if pi < p.len() && (p[pi]=='?' || p[pi]==n[ni]) { pi+=1; ni+=1; }
        else if pi < p.len() && p[pi]=='*' { star_p=Some(pi); star_n=ni; pi+=1; }
        else if let Some(sp)=star_p { pi=sp+1; star_n+=1; ni=star_n; }
        else { return false; }
    }
    while pi < p.len() && p[pi]=='*' { pi+=1; }
    pi==p.len()
}

fn version_cmp(a: &str, b: &str) -> i32 {
    fn parts(s:&str)->Vec<i64>{ s.split(|c:char| !c.is_ascii_alphanumeric()).filter(|p|!p.is_empty()).map(|p| p.parse::<i64>().unwrap_or_else(|_| {
        match p.to_lowercase().as_str() { "dev"=> -4, "alpha"=> -3, "beta"=> -2, "rc"=> -1, "pl"|"patch"=> 1, _=> 0 }
    })).collect() }
    let pa=parts(a); let pb=parts(b);
    let n=pa.len().max(pb.len());
    for i in 0..n { let xa=pa.get(i).copied().unwrap_or(0); let xb=pb.get(i).copied().unwrap_or(0); if xa<xb {return -1;} else if xa>xb {return 1;} }
    0
}

fn php_var_dump(v: &Value, indent: usize) -> String {
    let pad = "  ".repeat(indent);
    match v {
        Value::Null => format!("{pad}NULL\n"),
        Value::Bool(b) => format!("{pad}bool({})\n", if *b {"true"} else {"false"}),
        Value::Int(i) => format!("{pad}int({})\n", i),
        Value::Float(f) => format!("{pad}float({})\n", f),
        Value::String(s) => format!("{pad}string({}) \"{}\"\n", s.len(), s),
        Value::Array(a) => {
            let mut o = format!("{pad}array({}) {{\n", a.entries.len());
            for (k,val) in &a.entries {
                let ks = match k { ArrayKey::Int(i)=>i.to_string(), ArrayKey::Str(s)=>format!("\"{}\"", s) };
                o.push_str(&format!("{pad}  [{}]=>\n{}", ks, php_var_dump(val, indent+1)));
            }
            o.push_str(&format!("{pad}}}\n"));
            o
        }
        Value::Object(obj) => {
            let b = obj.borrow();
            let mut o = format!("{pad}object({})#1 ({}) {{\n", b.class_name, b.properties.len());
            for (k,val) in &b.properties { o.push_str(&format!("{pad}  [\"{}\"]=>\n{}", k, php_var_dump(val, indent+1))); }
            o.push_str(&format!("{pad}}}\n")); o
        }
        _ => format!("{pad}{}\n", v.to_radr_string()),
    }
}
fn php_print_r(v:&Value, indent:usize)->String {
    let pad="    ".repeat(indent);
    match v {
        Value::Array(a) => {
            let mut o=format!("Array\n{pad}(\n");
            for (k,val) in &a.entries { let ks=match k{ArrayKey::Int(i)=>i.to_string(),ArrayKey::Str(s)=>s.clone()}; let vs=match val{Value::Array(_)=>php_print_r(val,indent+1), other=>other.to_radr_string()}; o.push_str(&format!("{pad}    [{}] => {}\n", ks, vs)); }
            o.push_str(&format!("{pad})\n")); o
        }
        other => other.to_radr_string(),
    }
}
fn php_var_export(v:&Value, indent:usize)->String {
    let pad="  ".repeat(indent);
    match v {
        Value::Null=>"NULL".to_string(),
        Value::Bool(b)=>if *b {"true".to_string()} else {"false".to_string()},
        Value::Int(i)=>i.to_string(),
        Value::Float(f)=>{ if f.fract()==0.0 { format!("{:.1}", f) } else { f.to_string() } },
        Value::String(s)=>format!("'{}'", s.replace('\\',"\\\\").replace('\'',"\\'")),
        Value::Array(a)=>{
            let mut o="array (\n".to_string();
            for (k,val) in &a.entries { let ks=match k{ArrayKey::Int(i)=>i.to_string(),ArrayKey::Str(s)=>format!("'{}'", s.replace('\\',"\\\\").replace('\'',"\\'"))}; o.push_str(&format!("{pad}  {} => {},\n", ks, php_var_export(val, indent+1))); }
            o.push_str(&format!("{pad})")); o
        }
        _=>v.to_radr_string(),
    }
}

impl Interpreter {
    fn php_regex(&mut self, pat: &str) -> Result<regex::Regex, String> {
        // ponytail: strip PCRE delimiters /.../flags; supports i,m,s flags only.
        let bytes = pat.as_bytes();
        let compiled = (|| {
            if bytes.len() >= 2 {
                let delim = bytes[0] as char;
                let is_delim = !delim.is_alphanumeric() && delim != '\\';
                if is_delim && let Some(last) = pat.rfind(delim) && last > 0 {
                    let body = &pat[1..last];
                    let flags = &pat[last+1..];
                    let mut prefix = String::new();
                    if flags.contains('i') { prefix.push_str("(?i)"); }
                    if flags.contains('m') { prefix.push_str("(?m)"); }
                    if flags.contains('s') { prefix.push_str("(?s)"); }
                    let final_pat = format!("{}{}", prefix, body);
                    return regex::Regex::new(&final_pat).map_err(|e| e.to_string());
                }
            }
            regex::Regex::new(pat).map_err(|e| e.to_string())
        })();
        match compiled {
            Ok(re) => { self.last_preg_error = 0; Ok(re) }
            Err(e) => { self.last_preg_error = 1; Err(format!("[Runtime Error] preg: regex tidak valid: {}", e)) }
        }
    }

    fn new_session_id() -> String {
        // Crypto-grade random bytes when available.
        let mut bytes = [0u8; 16];
        if getrandom::getrandom(&mut bytes).is_ok() {
            return bytes.iter().map(|b| format!("{:02x}", b)).collect();
        }
        // Fallback (non-crypto) keeps runtime usable.
        format!("{:016x}{:016x}", Self::rand_u64(), Self::rand_u64())
    }

    fn rand_u64() -> u64 {
        // ponytail: xorshift seeded from time+pid; not crypto-grade (random_int shares it)
        use std::time::{SystemTime, UNIX_EPOCH};
        static mut STATE: u64 = 0;
        unsafe {
            if STATE == 0 {
                let t = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
                STATE = t.as_nanos() as u64 ^ ((std::process::id() as u64) << 32) ^ 0x9e3779b97f4a7c15;
                if STATE == 0 { STATE = 1; }
            }
            STATE ^= STATE << 13;
            STATE ^= STATE >> 7;
            STATE ^= STATE << 17;
            STATE
        }
    }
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
            called_class_stack: Vec::new(),
            strict_types: false,
            db_connections: HashMap::new(),
            next_db_id: 1,
            current_file: None,
            included_files: HashSet::new(),
            pending_exception: None,
            response_status: 200,
            response_headers: Vec::new(),
            output: String::new(),
            session_data: HashMap::new(),
            session_id: None,
            session_started: false,
            session_destroyed: false,
            current_namespace: None,
            use_aliases: HashMap::new(),
            use_function_aliases: HashMap::new(),
            use_const_aliases: HashMap::new(),
            autoloaders: Vec::new(),
            function_stack: Vec::new(),
            last_json_error: 0,
            last_json_error_msg: "No error".to_string(),
            last_preg_error: 0,
        };
        // Predefined constants (values from php-src)
        interp.global_constants.insert("STR_PAD_LEFT".to_string(), Value::Int(0));
        interp.global_constants.insert("STR_PAD_RIGHT".to_string(), Value::Int(1));
        interp.global_constants.insert("STR_PAD_BOTH".to_string(), Value::Int(2));
        interp.global_constants.insert("FILE_APPEND".to_string(), Value::Int(8));
        interp.global_constants.insert("PATHINFO_DIRNAME".to_string(), Value::Int(1));
        interp.global_constants.insert("PATHINFO_BASENAME".to_string(), Value::Int(2));
        interp.global_constants.insert("PATHINFO_EXTENSION".to_string(), Value::Int(4));
        interp.global_constants.insert("PATHINFO_FILENAME".to_string(), Value::Int(8));
        // filter_var constants (minimal common set)
        interp.global_constants.insert("FILTER_VALIDATE_INT".to_string(), Value::Int(257));
        interp.global_constants.insert("FILTER_VALIDATE_BOOLEAN".to_string(), Value::Int(258));
        interp.global_constants.insert("FILTER_VALIDATE_BOOL".to_string(), Value::Int(258));
        interp.global_constants.insert("FILTER_VALIDATE_URL".to_string(), Value::Int(273));
        interp.global_constants.insert("FILTER_VALIDATE_EMAIL".to_string(), Value::Int(274));
        interp.global_constants.insert("FILTER_SANITIZE_EMAIL".to_string(), Value::Int(517));
        interp.global_constants.insert("FILTER_SANITIZE_NUMBER_INT".to_string(), Value::Int(519));
        interp.global_constants.insert("FILTER_DEFAULT".to_string(), Value::Int(516));
        interp.register_builtin_exceptions();
        interp
    }

    fn register_builtin_exceptions(&mut self) {
        let mut base_methods = HashMap::new();
        base_methods.insert(
            "__construct".to_string(),
            MethodDecl {
                name: "__construct".to_string(),
                visibility: Visibility::Public,
                is_static: false,
                is_abstract: false,
                is_final: false,
                is_readonly: false,
                type_hint: None,
                return_type: None,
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
                visibility: Visibility::Public,
                is_static: false,
                is_abstract: false,
                is_final: false,
                is_readonly: false,
                type_hint: None,
                return_type: None,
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
                visibility: Visibility::Public,
                is_static: false,
                is_abstract: false,
                is_final: false,
                is_readonly: false,
                type_hint: None,
                return_type: None,
                params: Vec::new(),
                body: vec![Stmt::Return(Some(Expr::MemberAccess {
                    object: Box::new(Expr::Variable("this".to_string())),
                    member: "code".to_string(),
                }))],
            },
        );

        // Throwable hierarchy (minimal PHP-8-compatible base)
        self.classes.insert(
            "Throwable".to_string(),
            ClassDef {
                _name: "Throwable".to_string(),
                parent: None,
                interfaces: Vec::new(),
                is_abstract: false,
                is_final: false,
                is_readonly: false,
                properties: Vec::new(),
                methods: HashMap::new(),
            },
        );
        self.classes.insert(
            "Error".to_string(),
            ClassDef {
                _name: "Error".to_string(),
                parent: Some("Throwable".to_string()),
                interfaces: Vec::new(),
                is_abstract: false,
                is_final: false,
                is_readonly: false,
                properties: vec![
                    PropertyDecl {
                        name: "message".to_string(),
                        visibility: Visibility::Public,
                        is_static: false,
                        is_readonly: false,
                        type_hint: None,
                        default: Some(Expr::Literal(Literal::String(String::new()))),
                    },
                    PropertyDecl {
                        name: "code".to_string(),
                        visibility: Visibility::Public,
                        is_static: false,
                        is_readonly: false,
                        type_hint: None,
                        default: Some(Expr::Literal(Literal::Int(0))),
                    },
                ],
                methods: base_methods.clone(),
            },
        );
        for sub in ["TypeError", "ArgumentCountError"] {
            self.classes.insert(
                sub.to_string(),
                ClassDef {
                    _name: sub.to_string(),
                    parent: Some("Error".to_string()),
                    is_abstract: false,
                    is_final: false,
                    is_readonly: false,
                    interfaces: Vec::new(),
                    properties: Vec::new(),
                    methods: HashMap::new(),
                },
            );
        }
        self.classes.insert(
            "Exception".to_string(),
            ClassDef {
                _name: "Exception".to_string(),
                parent: Some("Throwable".to_string()),
                interfaces: Vec::new(),
                is_abstract: false,
                is_final: false,
                is_readonly: false,
                properties: vec![
                    PropertyDecl {
                        name: "message".to_string(),
                        visibility: Visibility::Public,
                        is_static: false,
                        is_readonly: false,
                        type_hint: None,
                        default: Some(Expr::Literal(Literal::String(String::new()))),
                    },
                    PropertyDecl {
                        name: "code".to_string(),
                        visibility: Visibility::Public,
                        is_static: false,
                        is_readonly: false,
                        type_hint: None,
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
                    is_abstract: false,
                    is_final: false,
                    is_readonly: false,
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
            Stmt::DeclareStrict(enabled) => {
                self.strict_types = *enabled;
                Ok(ControlFlow::None)
            }
            Stmt::Namespace { name, body } => {
                let prev = self.current_namespace.clone();
                let new_ns = name.as_ref().map(|n| n.trim_start_matches('\\').to_string());
                self.current_namespace = new_ns;
                if let Some(stmts) = body {
                    let res = self.execute_block(stmts);
                    self.current_namespace = prev;
                    return res;
                }
                // statement form: namespace persists to EOF (file scope restored by include)
                Ok(ControlFlow::None)
            }
            Stmt::Use { imports } => {
                for imp in imports {
                    let full = imp.path.trim_start_matches('\\').to_string();
                    let alias = imp.alias.clone().unwrap_or_else(|| {
                        full.rsplit('\\').next().unwrap_or(&full).to_string()
                    });
                    self.use_aliases.insert(alias, full);
                }
                Ok(ControlFlow::None)
            }
            Stmt::UseFunction { imports } => {
                for imp in imports {
                    let full = imp.path.trim_start_matches('\\').to_string();
                    let alias = imp.alias.clone().unwrap_or_else(|| {
                        full.rsplit('\\').next().unwrap_or(&full).to_string()
                    });
                    self.use_function_aliases.insert(alias, full);
                }
                Ok(ControlFlow::None)
            }
            Stmt::UseConst { imports } => {
                for imp in imports {
                    let full = imp.path.trim_start_matches('\\').to_string();
                    let alias = imp.alias.clone().unwrap_or_else(|| {
                        full.rsplit('\\').next().unwrap_or(&full).to_string()
                    });
                    self.use_const_aliases.insert(alias, full);
                }
                Ok(ControlFlow::None)
            }
            Stmt::Echo(exprs) => {
                for expr in exprs {
                    match self.eval_expr(expr) {
                        Ok(val) => {
                            let s = self.value_to_string(&val)?;
                            self.output.push_str(&s);
                        }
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
                let name = self.qualify_decl_name(name);
                self.global_constants.insert(name, val);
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
            Stmt::Function { name, params, body, return_type } => {
                let name = self.qualify_decl_name(name);
                self.functions.insert(
                    name.clone(),
                    Value::UserFunction {
                        params: params.clone(),
                        body: body.clone(),
                        return_type: return_type.clone(),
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
                let name = self.qualify_decl_name(name);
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
                let name = self.qualify_decl_name(name);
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
                is_abstract,
                is_final,
                is_readonly,
                properties,
                constants,
                methods,
            } => {
                let name = self.qualify_decl_name(name);
                let parent = parent.as_ref().map(|p| self.resolve_class_name(p));
                let interfaces: Vec<String> = interfaces.iter().map(|i| self.resolve_class_name(i)).collect();
                let traits: Vec<String> = traits.iter().map(|t| self.resolve_class_name(t)).collect();
                let mut merged_props = Vec::new();
                let mut method_map = HashMap::new();

                for trait_name in traits {
                    let t_def = self.traits.get(trait_name.as_str()).cloned().ok_or_else(|| {
                        format!("[Fatal Error] Trait '{}' tidak ditemukan", trait_name)
                    })?;
                    merged_props.extend(t_def.properties);
                    for m in t_def.methods {
                        method_map.insert(m.name.clone(), m);
                    }
                }

                merged_props.extend(properties.clone());
                // final method override check (borrow methods before moving into map)
                #[allow(clippy::collapsible_if)]
                if let Some(parent_name) = &parent {
                    if let Some(pdef) = self.classes.get(parent_name) {
                        for m in methods.iter() {
                            if m.is_final {
                                continue;
                            }
                            if let Some(pm) = pdef.methods.get(&m.name) {
                                if pm.is_final {
                                    return Err(format!(
                                        "[Fatal Error] Tidak dapat override method final '{}::{}()'",
                                        parent_name, m.name
                                    ));
                                }
                            }
                        }
                    }
                }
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
                        is_abstract: *is_abstract,
                        is_final: *is_final,
                        is_readonly: *is_readonly,
                        properties: merged_props,
                        methods: method_map,
                    },
                );

                self.validate_interfaces(&name, &interfaces)?;
                // final class tidak boleh diturunkan
                #[allow(clippy::collapsible_if)]
                if let Some(parent_name) = &parent {
                    if let Some(pdef) = self.classes.get(parent_name) {
                        if pdef.is_final {
                            return Err(format!(
                                "[Fatal Error] Class '{}' tidak dapat diturunkan dari class final '{}'",
                                name, parent_name
                            ));
                        }
                    }
                }
                Ok(ControlFlow::None)
            }
            Stmt::EnumDecl {
                name,
                backed_type,
                interfaces,
                cases,
                methods,
            } => {
                let name = self.qualify_decl_name(name);
                let interfaces: Vec<String> = interfaces.iter().map(|i| self.resolve_class_name(i)).collect();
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
                for m in methods.iter() {
                    method_map.insert(m.name.clone(), m.clone());
                }

                for iface_name in interfaces {
                    let iface = self.interfaces.get(iface_name.as_str()).cloned().ok_or_else(|| {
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
                let eval_args = if Self::has_named_args(args) {
                    let params = match &callable {
                        Value::UserFunction { params, .. } | Value::Closure { params, .. } => params.clone(),
                        Value::ArrowFn { params, .. } => params.clone(),
                        _ => { return self.throw_runtime_error("Named arguments not supported for this callable"); }
                    };
                    self.resolve_call_args(&params, args)?
                } else {
                    let mut v = Vec::with_capacity(args.len());
                    for a in args { self.push_args(a, &mut v)?; }
                    v
                };
                self.invoke_callable(callable, eval_args)
            }
            Expr::Spread(inner) => self.eval_expr(inner),
            Expr::ConstantAccess(name) => {
                // Magic constants
                let magic = match name.as_str() {
                    "__NAMESPACE__" => Some(Value::String(self.current_namespace.clone().unwrap_or_default())),
                    "__FILE__" => Some(Value::String(self.current_file.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default())),
                    "__DIR__" => Some(Value::String(self.current_file.as_ref().and_then(|p| p.parent()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default())),
                    "__LINE__" => Some(Value::Int(0)), // ponytail: line not tracked in AST; upgrade to carry spans
                    "__FUNCTION__" => Some(Value::String(self.function_stack.last().cloned().unwrap_or_default())),
                    "__METHOD__" => Some(Value::String({
                        let f = self.function_stack.last().cloned().unwrap_or_default();
                        let c = self.class_stack.last().cloned().unwrap_or_default();
                        if !c.is_empty() && !f.is_empty() { format!("{}::{}", c, f) } else { f }
                    })),
                    "__CLASS__" => Some(Value::String(self.class_stack.last().cloned().unwrap_or_default())),
                    _ => None,
                };
                if let Some(v) = magic { return Ok(v); }
                let resolved = self.resolve_const_name(name);
                self
                    .global_constants
                    .get(&resolved)
                    .or_else(|| self.global_constants.get(name))
                    .cloned()
                    .ok_or_else(|| format!("[Runtime Error] Konstanta '{}' belum didefinisikan", name))
            }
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
                let class_name = self.resolve_class_name(class_name);
                let eval_args = if Self::has_named_args(args) {
                    let params = self.find_method_in_hierarchy(&class_name, "__construct")
                        .map(|(_,m)| m.params.clone())
                        .unwrap_or_default();
                    self.resolve_call_args(&params, args)?
                } else {
                    let mut v = Vec::with_capacity(args.len());
                    for a in args { self.push_args(a, &mut v)?; }
                    v
                };
                self.instantiate_class(&class_name, eval_args)
            }
            Expr::AnonymousClass { parent, interfaces, properties, methods } => {
                let mut props = HashMap::new();
                for prop in properties.iter() {
                    if !prop.is_static {
                        let val = match &prop.default {
                            Some(expr) => self.eval_expr(expr)?,
                            None => Value::Null,
                        };
                        props.insert(prop.name.clone(), val);
                    }
                }
                let mut method_map = HashMap::new();
                for m in methods {
                    method_map.insert(m.name.clone(), m.clone());
                }
                self.classes.insert(
                    "__anon__".to_string(),
                    ClassDef {
                        _name: "__anon__".to_string(),
                        parent: parent.clone(),
                        interfaces: interfaces.clone(),
                        is_abstract: false,
                        is_final: false,
                        is_readonly: false,
                        properties: properties.clone(),
                        methods: method_map,
                    },
                );
                let obj_rc = Rc::new(RefCell::new(RadrObject {
                    class_name: "__anon__".to_string(),
                    properties: props,
                }));
                let obj_val = Value::Object(obj_rc);

                #[allow(clippy::collapsible_if)]
                if let Some(parent_name) = parent {
                    if let Some(pdef) = self.classes.get(parent_name.as_str()) {
                        if pdef.is_final {
                            return Err(format!(
                                "[Fatal Error] Class anonim tidak dapat diturunkan dari class final '{}'",
                                parent_name
                            ));
                        }
                    }
                }

                if self.find_method_in_hierarchy("__anon__", "__construct").is_some() {
                    self.call_instance_method(obj_val.clone(), "__construct", Vec::new())?;
                }

                Ok(obj_val)
            }
            Expr::Clone(inner) => {
                let val = self.eval_expr(inner)?;
                match val {
                    Value::Object(obj_rc) => {
                        let (class_name, props) = {
                            let borrowed = obj_rc.borrow();
                            (borrowed.class_name.clone(), borrowed.properties.clone())
                        };
                        let new_val = Value::Object(Rc::new(RefCell::new(RadrObject {
                            class_name: class_name.clone(),
                            properties: props,
                        })));
                        if self.find_method_in_hierarchy(&class_name, "__clone").is_some() {
                            self.call_instance_method(new_val.clone(), "__clone", Vec::new())?;
                        }
                        Ok(new_val)
                    }
                    _ => Err("[Runtime Error] 'clone' hanya bisa dipakai pada object".to_string()),
                }
            }
            Expr::MemberAccess { object, member } => {
                let obj_val = self.eval_expr(object)?;
                self.eval_member_access(obj_val, member)
            }
            Expr::NullsafeMemberAccess { object, member } => {
                let obj_val = self.eval_expr(object)?;
                if matches!(obj_val, Value::Null) { return Ok(Value::Null); }
                self.eval_member_access(obj_val, member)
            }
            Expr::MethodCall {
                object,
                method,
                args,
            } => {
                let obj_val = self.eval_expr(object)?;
                let eval_args = if Self::has_named_args(args) {
                    // resolve named args against method signature
                    let class_name = match &obj_val { Value::Object(o)=>o.borrow().class_name.clone(), Value::EnumCase(ec)=>ec.enum_name.clone(), _=>"".to_string() };
                    let params = self.find_method_in_hierarchy(&class_name, method)
                        .map(|(_,m)| m.params.clone())
                        .unwrap_or_default();
                    self.resolve_call_args(&params, args)?
                } else {
                    let mut v = Vec::with_capacity(args.len());
                    for a in args { self.push_args(a, &mut v)?; }
                    v
                };
                if let Value::EnumCase(ref ec) = obj_val {
                    return self.call_enum_instance_method(ec, method, eval_args);
                }
                self.call_instance_method(obj_val, method, eval_args)
            }
            Expr::NullsafeMethodCall {
                object,
                method,
                args,
            } => {
                let obj_val = self.eval_expr(object)?;
                if matches!(obj_val, Value::Null) { return Ok(Value::Null); }
                let eval_args = if Self::has_named_args(args) {
                    let class_name = match &obj_val { Value::Object(o)=>o.borrow().class_name.clone(), Value::EnumCase(ec)=>ec.enum_name.clone(), _=>"".to_string() };
                    let params = self.find_method_in_hierarchy(&class_name, method)
                        .map(|(_,m)| m.params.clone())
                        .unwrap_or_default();
                    self.resolve_call_args(&params, args)?
                } else {
                    let mut v = Vec::with_capacity(args.len());
                    for a in args { self.push_args(a, &mut v)?; }
                    v
                };
                if let Value::EnumCase(ref ec) = obj_val {
                    return self.call_enum_instance_method(ec, method, eval_args);
                }
                self.call_instance_method(obj_val, method, eval_args)
            }
            Expr::Throw(inner) => {
                let exc = self.eval_expr(inner)?;
                self.pending_exception = Some(exc);
                Err("__RADR_THROW__".to_string())
            }
            Expr::ClosureFromFunction(name) => {
                let resolved = self.resolve_function_name(name);
                let real = if self.functions.contains_key(&resolved) { resolved }
                    else if self.functions.contains_key(name) { name.clone() }
                    else { resolved };
                // builtin or user function: represent as string callable (same as PHP)
                Ok(Value::String(real))
            }
            Expr::ClosureFromMethod { object, method } => {
                let obj = self.eval_expr(object)?;
                Ok(Value::Array({
                    let mut a = RadrArray::new();
                    a.push(obj);
                    a.push(Value::String(method.clone()));
                    a
                }))
            }
            Expr::ClosureFromStatic { class_name, method } => {
                let class_name = self.resolve_class_keyword(class_name)?;
                Ok(Value::Array({
                    let mut a = RadrArray::new();
                    a.push(Value::String(class_name));
                    a.push(Value::String(method.clone()));
                    a
                }))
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
                let eval_args = if Self::has_named_args(args) {
                    let params = self.find_method_in_hierarchy(&target_class, method)
                        .map(|(_,m)| m.params.clone())
                        .unwrap_or_default();
                    self.resolve_call_args(&params, args)?
                } else {
                    let mut v = Vec::with_capacity(args.len());
                    for a in args { self.push_args(a, &mut v)?; }
                    v
                };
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
                    // __isset magic: properti object tak terdefinisi
                    if let Expr::MemberAccess { object, member } = arg
                        && let Ok(Value::Object(obj_rc)) = self.eval_expr(object)
                    {
                        let (declared, has_isset) = {
                            let b = obj_rc.borrow();
                            let declared = self
                                .classes
                                .get(&b.class_name)
                                .map(|d| d.properties.iter().any(|p| p.name == *member))
                                .unwrap_or(false);
                            let has_isset = self
                                .find_method_in_hierarchy(&b.class_name, "__isset")
                                .is_some();
                            (declared, has_isset)
                        };
                        if !declared && has_isset {
                            let res = self.call_instance_method(
                                Value::Object(obj_rc),
                                "__isset",
                                vec![Value::String(member.clone())],
                            )?;
                            if !res.is_truthy() {
                                return Ok(Value::Bool(false));
                            }
                            continue;
                        }
                    }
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
                    "string" => Ok(Value::String(self.value_to_string(&val)?)),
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
        self.include_path(raw_path, kind, false)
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
            BinaryOp::Concat => {
                let ls = self.value_to_string(&l)?;
                let rs = self.value_to_string(&r)?;
                Ok(Value::String(format!("{}{}", ls, rs)))
            }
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
    fn push_args(&mut self, arg: &Arg, out: &mut Vec<Value>) -> Result<(), String> {
        if arg.name.is_some() {
            // named args are resolved in bind_params/eval_call_named; should not reach here
            return self.throw_runtime_error("[Runtime Error] Named argument tidak didukung di konteks ini");
        }
        if let Expr::Spread(inner) = &arg.value {
            let val = self.eval_expr(inner)?;
            match val {
                Value::Array(arr) => out.extend(arr.entries.into_iter().map(|(_, v)| v)),
                other => out.push(other),
            }
            return Ok(());
        }
        out.push(self.eval_expr(&arg.value)?);
        Ok(())
    }

    fn eval_arg_value(&mut self, arg: &Arg) -> Result<Value, String> {
        if let Expr::Spread(_) = &arg.value {
            return Err("[Runtime Error] Spread tidak valid di posisi ini".to_string());
        }
        self.eval_expr(&arg.value)
    }

    fn has_named_args(args: &[Arg]) -> bool {
        args.iter().any(|a| a.name.is_some())
    }

    fn eval_call(&mut self, callee: &str, arg_exprs: &[Arg]) -> Result<Value, String> {
        if Self::has_named_args(arg_exprs) {
            let resolved = self.resolve_function_name(callee);
            // builtin with named args not supported
            let func_val_opt = self.functions.get(&resolved).cloned().or_else(|| self.functions.get(callee).cloned());
            if let Some(func_val) = func_val_opt {
                let params = match &func_val {
                    Value::UserFunction { params, .. } => params.clone(),
                    Value::Closure { params, .. } => params.clone(),
                    Value::ArrowFn { params, .. } => params.clone(),
                    _ => return self.throw_runtime_error(&format!("Named arguments not supported for callable '{}'", callee)),
                };
                let args = self.resolve_call_args(&params, arg_exprs)?;
                self.function_stack.push(resolved.clone());
                let r = self.invoke_callable(func_val, args);
                self.function_stack.pop();
                return r;
            }
            // could be variable callable
            if let Ok(v) = self.get_var(callee) {
                let params = match &v {
                    Value::UserFunction { params, .. } => params.clone(),
                    Value::Closure { params, .. } => params.clone(),
                    Value::ArrowFn { params, .. } => params.clone(),
                    _ => return self.throw_runtime_error(&format!("Named arguments not supported for callable '{}'", callee)),
                };
                let args = self.resolve_call_args(&params, arg_exprs)?;
                self.function_stack.push(callee.to_string());
                let r = self.invoke_callable(v, args);
                self.function_stack.pop();
                return r;
            }
            return self.throw_runtime_error(&format!("Named arguments not supported for builtin/function '{}'", callee));
        }
        let mut args = Vec::with_capacity(arg_exprs.len());
        for arg_expr in arg_exprs {
            self.push_args(arg_expr, &mut args)?;
        }

        if let Some(res) = self.call_builtin(callee, &mut args)? {
            // by-ref write-back: parse_str($str, $arr) writes the result array
            if callee == "parse_str"
                && let Some(Arg { name: None, value: Expr::Variable(vname) }) = arg_exprs.get(1)
            {
                self.set_var(vname, res.clone());
            }
            // by-ref write-back: mutating array builtins write args[0] back
            else if matches!(
                callee,
                "array_push" | "array_pop" | "array_shift" | "array_unshift"
                    | "sort" | "rsort" | "asort" | "ksort" | "usort"
                    | "array_splice"
            ) && let Some(Arg { name: None, value: Expr::Variable(vname) }) = arg_exprs.first()
            {
                self.set_var(vname, args[0].clone());
            }
            // by-ref write-back: preg_match / preg_match_all matches arg
            if matches!(callee, "preg_match" | "preg_match_all")
                && let Some(Arg { name: None, value: Expr::Variable(vname) }) = arg_exprs.get(2)
            {
                self.set_var(vname, args[2].clone());
            }
            return Ok(res);
        }

        let resolved = self.resolve_function_name(callee);
        let (func_val, fname) = if let Some(f) = self.functions.get(&resolved).cloned() {
            (f, resolved.clone())
        } else if let Some(f) = self.functions.get(callee).cloned() {
            (f, callee.to_string())
        } else if let Ok(v) = self.get_var(callee) {
            (v, callee.to_string())
        } else {
            return Err(format!(
                "[Runtime Error] Fungsi '{}' tidak ditemukan",
                callee
            ));
        };

        self.function_stack.push(fname);
        let r = self.invoke_callable(func_val, args);
        self.function_stack.pop();
        r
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

    fn invoke_callable(&mut self, callable: Value, mut args: Vec<Value>) -> Result<Value, String> {
        match callable {
            Value::ArrowFn { .. } | Value::UserFunction { .. } | Value::Closure { .. } => {
                self.call_user_callable(callable, args)
            }
            Value::String(target) => {
                if let Some((cls, method)) = target.split_once("::") {
                    self.call_static_method(cls, method, args)
                } else if let Some(func_val) = self.functions.get(&target).cloned() {
                    self.call_user_callable(func_val, args)
                } else if let Some(res) = self.call_builtin(&target, &mut args)? {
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
            Value::Object(obj_rc) => {
                // __invoke magic: objek dipanggil sebagai fungsi
                let class_name = obj_rc.borrow().class_name.clone();
                if self.find_method_in_hierarchy(&class_name, "__invoke").is_some() {
                    return self.call_instance_method(
                        Value::Object(obj_rc),
                        "__invoke",
                        args,
                    );
                }
                Err("[Runtime Error] Objek tidak memiliki method __invoke".to_string())
            }
            _ => Err("[Runtime Error] Argumen bukan callable yang valid".to_string()),
        }
    }

    fn call_builtin(&mut self, name: &str, args: &mut [Value]) -> Result<Option<Value>, String> {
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
                match serde_json::to_string(&json_val) {
                    Ok(out) => { self.last_json_error = 0; self.last_json_error_msg = "No error".to_string(); Ok(Some(Value::String(out))) }
                    Err(e) => { self.last_json_error = 5; self.last_json_error_msg = e.to_string(); Ok(Some(Value::Bool(false))) }
                }
            }
            "json_decode" => {
                let raw = args
                    .first()
                    .ok_or("[Runtime Error] json_decode() butuh minimal 1 argumen")?
                    .to_radr_string();
                match serde_json::from_str::<serde_json::Value>(&raw) {
                    Ok(parsed) => { self.last_json_error = 0; self.last_json_error_msg = "No error".to_string(); Ok(Some(Self::json_to_radr(parsed))) }
                    Err(e) => { self.last_json_error = 4; self.last_json_error_msg = e.to_string(); Ok(Some(Value::Null)) }
                }
            }
            "json_validate" => {
                let raw = args
                    .first()
                    .ok_or("[Runtime Error] json_validate() butuh 1 argumen")?
                    .to_radr_string();
                match serde_json::from_str::<serde_json::Value>(&raw) {
                    Ok(_) => { self.last_json_error = 0; self.last_json_error_msg = "No error".to_string(); Ok(Some(Value::Bool(true))) }
                    Err(e) => { self.last_json_error = 4; self.last_json_error_msg = e.to_string(); Ok(Some(Value::Bool(false))) }
                }
            }
            "json_last_error" => Ok(Some(Value::Int(self.last_json_error))),
            "json_last_error_msg" => Ok(Some(Value::String(self.last_json_error_msg.clone()))),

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
            "array_key_first" => {
                let arr = args.first().ok_or("[Runtime Error] array_key_first() butuh 1 argumen")?;
                match arr {
                    Value::Array(a) => Ok(Some(match a.entries.first() {
                        Some((ArrayKey::Int(i), _)) => Value::Int(*i),
                        Some((ArrayKey::Str(s), _)) => Value::String(s.clone()),
                        None => Value::Null,
                    })),
                    _ => Err("[Runtime Error] array_key_first() hanya menerima array".to_string()),
                }
            }
            "array_key_last" => {
                let arr = args.first().ok_or("[Runtime Error] array_key_last() butuh 1 argumen")?;
                match arr {
                    Value::Array(a) => Ok(Some(match a.entries.last() {
                        Some((ArrayKey::Int(i), _)) => Value::Int(*i),
                        Some((ArrayKey::Str(s), _)) => Value::String(s.clone()),
                        None => Value::Null,
                    })),
                    _ => Err("[Runtime Error] array_key_last() hanya menerima array".to_string()),
                }
            }
            "array_walk" => {
                if args.len() < 2 { return Err("[Runtime Error] array_walk() butuh 2 argumen ($array, $callback)".to_string()); }
                let arr = match &args[0] { Value::Array(a)=>a.clone(), _=>return Err("[Runtime Error] Argumen ke-1 array_walk() harus array".to_string()) };
                let cb = args[1].clone();
                let userdata = args.get(2).cloned();
                for (k, v) in arr.entries {
                    let key_val = match k { ArrayKey::Int(i)=>Value::Int(i), ArrayKey::Str(s)=>Value::String(s) };
                    let mut call_args = vec![v, key_val];
                    if let Some(ref u) = userdata { call_args.push(u.clone()); }
                    self.invoke_callable(cb.clone(), call_args)?;
                }
                Ok(Some(Value::Bool(true)))
            }
            "array_replace" => {
                if args.is_empty() { return Err("[Runtime Error] array_replace() butuh minimal 1 argumen".to_string()); }
                let mut base = match &args[0] { Value::Array(a)=>a.clone(), _=>return Err("[Runtime Error] Argumen ke-1 array_replace() harus array".to_string()) };
                for arg in args.iter().skip(1) {
                    match arg {
                        Value::Array(a) => { for (k,v) in &a.entries { base.set(k.clone(), v.clone()); } }
                        _ => return Err("[Runtime Error] array_replace() argumen harus array".to_string()),
                    }
                }
                Ok(Some(Value::Array(base)))
            }
            "range" => {
                if args.len() < 2 { return Err("[Runtime Error] range() butuh 2 argumen ($start, $end)".to_string()); }
                let step = args.get(2).and_then(|v| v.to_radr_string().parse::<i64>().ok()).unwrap_or(1).abs();
                if step == 0 { return Err("[Runtime Error] range(): step must not be 0".to_string()); }
                // char range
                let char_mode = matches!((&args[0], &args[1]), (Value::String(a), Value::String(b)) if a.chars().count()==1 && b.chars().count()==1 && a.chars().next().unwrap().is_ascii_alphabetic() && b.chars().next().unwrap().is_ascii_alphabetic());
                let mut out = RadrArray::new();
                if char_mode {
                    let s = args[0].to_radr_string().chars().next().unwrap() as i64;
                    let e = args[1].to_radr_string().chars().next().unwrap() as i64;
                    if s <= e { let mut i=s; while i<=e { out.push(Value::String(((i as u8) as char).to_string())); i+=step; } }
                    else { let mut i=s; while i>=e { out.push(Value::String(((i as u8) as char).to_string())); i-=step; } }
                } else {
                    let start = args[0].to_radr_string().parse::<i64>().unwrap_or(0);
                    let end = args[1].to_radr_string().parse::<i64>().unwrap_or(0);
                    if start <= end { let mut i=start; while i<=end { out.push(Value::Int(i)); i+=step; } }
                    else { let mut i=start; while i>=end { out.push(Value::Int(i)); i-=step; } }
                }
                Ok(Some(Value::Array(out)))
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
                let v = args.first().ok_or("[Runtime Error] strlen() butuh 1 argumen")?;
                let n = match v { Value::Bytes(b) => b.len(), other => other.to_radr_string().chars().count() };
                Ok(Some(Value::Int(n as i64)))
            }
            "strtoupper" => {
                let val = args.first().ok_or("[Runtime Error] strtoupper() butuh 1 argumen")?;
                Ok(Some(Value::String(val.to_radr_string().to_uppercase())))
            }
            "strtolower" => {
                let val = args.first().ok_or("[Runtime Error] strtolower() butuh 1 argumen")?;
                Ok(Some(Value::String(val.to_radr_string().to_lowercase())))
            }
            "ucfirst" => {
                let s = args.first().ok_or("[Runtime Error] ucfirst() butuh 1 argumen")?.to_radr_string();
                let mut chars = s.chars();
                let out = match chars.next() { Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(), None => String::new() };
                Ok(Some(Value::String(out)))
            }
            "lcfirst" => {
                let s = args.first().ok_or("[Runtime Error] lcfirst() butuh 1 argumen")?.to_radr_string();
                let mut chars = s.chars();
                let out = match chars.next() { Some(c) => c.to_lowercase().collect::<String>() + chars.as_str(), None => String::new() };
                Ok(Some(Value::String(out)))
            }
            "ucwords" => {
                let s = args.first().ok_or("[Runtime Error] ucwords() butuh 1 argumen")?.to_radr_string();
                let mut out = String::with_capacity(s.len());
                let mut cap = true;
                for c in s.chars() {
                    if c.is_whitespace() { cap = true; out.push(c); }
                    else if cap { out.extend(c.to_uppercase()); cap = false; }
                    else { out.push(c); }
                }
                Ok(Some(Value::String(out)))
            }
            "strrev" => {
                let s = args.first().ok_or("[Runtime Error] strrev() butuh 1 argumen")?.to_radr_string();
                Ok(Some(Value::String(s.chars().rev().collect())))
            }
            "str_split" => {
                let s = args.first().ok_or("[Runtime Error] str_split() butuh 1 argumen")?.to_radr_string();
                let len = args.get(1).and_then(|v| match v { Value::Int(i)=>Some(*i), _=>None }).unwrap_or(1);
                if len < 1 { return Err("[Runtime Error] str_split() panjang harus >= 1".to_string()); }
                let chars: Vec<char> = s.chars().collect();
                let mut out = RadrArray::new();
                for chunk in chars.chunks(len as usize) {
                    out.push(Value::String(chunk.iter().collect()));
                }
                Ok(Some(Value::Array(out)))
            }
            "str_shuffle" => {
                let s = args.first().ok_or("[Runtime Error] str_shuffle() butuh 1 argumen")?.to_radr_string();
                let mut chars: Vec<char> = s.chars().collect();
                // Fisher-Yates with simple LCG seeded from time
                let mut seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos() as u64;
                let mut i = chars.len();
                while i > 1 {
                    i -= 1;
                    seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                    let j = ((seed >> 33) as usize) % (i + 1);
                    chars.swap(i, j);
                }
                Ok(Some(Value::String(chars.into_iter().collect())))
            }
            "chunk_split" => {
                let s = args.first().ok_or("[Runtime Error] chunk_split() butuh 1 argumen")?.to_radr_string();
                let len = args.get(1).and_then(|v| match v { Value::Int(i)=>Some(*i as usize), _=>None }).unwrap_or(76).max(1);
                let end = args.get(2).map(|v| v.to_radr_string()).unwrap_or_else(|| "\r\n".to_string());
                let chars: Vec<char> = s.chars().collect();
                let mut out = String::new();
                for (i, c) in chars.iter().enumerate() {
                    out.push(*c);
                    if (i + 1) % len == 0 { out.push_str(&end); }
                }
                if !chars.is_empty() && !chars.len().is_multiple_of(len) { out.push_str(&end); }
                if chars.is_empty() { /* PHP returns "" */ }
                Ok(Some(Value::String(out)))
            }
            "wordwrap" => {
                let s = args.first().ok_or("[Runtime Error] wordwrap() butuh 1 argumen")?.to_radr_string();
                let width = args.get(1).and_then(|v| match v { Value::Int(i)=>Some(*i as usize), _=>None }).unwrap_or(75).max(1);
                let brk = args.get(2).map(|v| v.to_radr_string()).unwrap_or_else(|| "\n".to_string());
                let cut = args.get(3).map(|v| v.is_truthy()).unwrap_or(false);
                let mut out = String::new();
                let mut line_len = 0usize;
                for word in s.split(' ') {
                    let wlen = word.chars().count();
                    if line_len == 0 {
                        if cut && wlen > width {
                            let chars: Vec<char> = word.chars().collect();
                            let mut i = 0;
                            while i < chars.len() {
                                let end = (i + width).min(chars.len());
                                out.extend(&chars[i..end]);
                                i = end;
                                if i < chars.len() { out.push_str(&brk); }
                            }
                            line_len = wlen % width;
                            if line_len == 0 && wlen > 0 { line_len = width; }
                        } else {
                            out.push_str(word);
                            line_len = wlen;
                        }
                    } else if line_len + 1 + wlen > width {
                        out.push_str(&brk);
                        if cut && wlen > width {
                            let chars: Vec<char> = word.chars().collect();
                            let mut i = 0;
                            while i < chars.len() {
                                let end = (i + width).min(chars.len());
                                out.extend(&chars[i..end]);
                                i = end;
                                if i < chars.len() { out.push_str(&brk); }
                            }
                            line_len = wlen % width;
                            if line_len == 0 && wlen > 0 { line_len = width; }
                        } else {
                            out.push_str(word);
                            line_len = wlen;
                        }
                    } else {
                        out.push(' ');
                        out.push_str(word);
                        line_len += 1 + wlen;
                    }
                }
                Ok(Some(Value::String(out)))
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

            // --- Phase 2: String replace/clean ---
            "str_replace" => {
                if args.len() < 3 {
                    return Err("[Runtime Error] str_replace() butuh 3 argumen ($search, $replace, $subject)".to_string());
                }
                let search = args[0].to_radr_string();
                let replace = args[1].to_radr_string();
                let subject = args[2].to_radr_string();
                if search.is_empty() {
                    return Ok(Some(Value::String(subject)));
                }
                Ok(Some(Value::String(subject.replace(&search, &replace))))
            }
            "str_ireplace" => {
                if args.len() < 3 {
                    return Err("[Runtime Error] str_ireplace() butuh 3 argumen ($search, $replace, $subject)".to_string());
                }
                let search = args[0].to_radr_string().to_lowercase();
                let replace = args[1].to_radr_string();
                let subject = args[2].to_radr_string();
                if search.is_empty() {
                    return Ok(Some(Value::String(subject)));
                }
                // ponytail: assumes lowercasing keeps byte length (true for ASCII); multi-byte
                // case-folding mismatches possible — upgrade to char-window search if needed.
                let lower = subject.to_lowercase();
                let mut out = String::new();
                let mut i = 0;
                while i < lower.len() {
                    if lower[i..].starts_with(&search) {
                        out.push_str(&replace);
                        i += search.len();
                    } else {
                        let ch = lower[i..].chars().next().unwrap_or('\0');
                        // splice from original subject to preserve its casing
                        let orig_ch = subject[i..].chars().next().unwrap_or(ch);
                        out.push(orig_ch);
                        i += ch.len_utf8();
                    }
                }
                Ok(Some(Value::String(out)))
            }
            "ltrim" => {
                let s = args.first().ok_or("[Runtime Error] ltrim() butuh 1 argumen")?.to_radr_string();
                let mask = args.get(1).map(|v| v.to_radr_string());
                let out: String = match mask {
                    Some(m) => s.trim_start_matches(|c: char| m.contains(c)).to_string(),
                    None => s.trim_start_matches(|c: char| c.is_whitespace() || c == '\0').to_string(),
                };
                Ok(Some(Value::String(out)))
            }
            "rtrim" => {
                let s = args.first().ok_or("[Runtime Error] rtrim() butuh 1 argumen")?.to_radr_string();
                let mask = args.get(1).map(|v| v.to_radr_string());
                let out: String = match mask {
                    Some(m) => s.trim_end_matches(|c: char| m.contains(c)).to_string(),
                    None => s.trim_end_matches(|c: char| c.is_whitespace() || c == '\0').to_string(),
                };
                Ok(Some(Value::String(out)))
            }
            "str_pad" => {
                if args.len() < 2 {
                    return Err("[Runtime Error] str_pad() butuh 2 argumen ($string, $length)".to_string());
                }
                let s = args[0].to_radr_string();
                let len = args[1].to_radr_string().parse::<i64>().unwrap_or(0);
                let pad = args.get(2).map(|v| v.to_radr_string()).unwrap_or_else(|| " ".to_string());
                let kind = args.get(3).and_then(|v| v.to_radr_string().parse::<i64>().ok()).unwrap_or(1);
                let cur = s.chars().count() as i64;
                if len <= cur {
                    return Ok(Some(Value::String(s)));
                }
                if pad.is_empty() {
                    return Err("[Runtime Error] str_pad(): pad_string tidak boleh kosong".to_string());
                }
                let need = (len - cur) as usize;
                let cycle = |total: usize| -> String { pad.chars().cycle().take(total).collect() };
                let out = match kind {
                    0 => cycle(need) + &s,               // STR_PAD_LEFT
                    2 => {                               // STR_PAD_BOTH, extra on right
                        let left = need / 2;
                        cycle(left) + &s + &cycle(need - left)
                    }
                    _ => s + &cycle(need),               // STR_PAD_RIGHT
                };
                Ok(Some(Value::String(out)))
            }
            "str_repeat" => {
                if args.len() < 2 {
                    return Err("[Runtime Error] str_repeat() butuh 2 argumen ($string, $times)".to_string());
                }
                let s = args[0].to_radr_string();
                let n = args[1].to_radr_string().parse::<i64>().unwrap_or(0);
                if n < 0 {
                    return Err("[Runtime Error] str_repeat(): times tidak boleh negatif".to_string());
                }
                Ok(Some(Value::String(s.repeat(n as usize))))
            }
            "nl2br" => {
                let s = args.first().ok_or("[Runtime Error] nl2br() butuh 1 argumen")?.to_radr_string();
                // single pass so CRLF is not double-converted
                let mut out = String::with_capacity(s.len());
                let mut it = s.chars().peekable();
                while let Some(c) = it.next() {
                    if c == '\r' && it.peek() == Some(&'\n') {
                        out.push_str("<br />\r\n");
                        it.next();
                    } else if c == '\n' {
                        out.push_str("<br />\n");
                    } else {
                        out.push(c);
                    }
                }
                Ok(Some(Value::String(out)))
            }
            "htmlspecialchars_decode" => {
                let s = args.first().ok_or("[Runtime Error] htmlspecialchars_decode() butuh 1 argumen")?.to_radr_string();
                // single pass so "&amp;lt;" decodes to "&lt;" (matches PHP)
                let entities = [("&quot;", "\""), ("&#039;", "'"), ("&lt;", "<"), ("&gt;", ">"), ("&amp;", "&")];
                let mut out = String::new();
                let mut i = 0;
                while i < s.len() {
                    let rest = &s[i..];
                    let mut matched = false;
                    for (ent, dec) in entities {
                        if rest.starts_with(ent) {
                            out.push_str(dec);
                            i += ent.len();
                            matched = true;
                            break;
                        }
                    }
                    if !matched {
                        let ch = rest.chars().next().unwrap_or('\0');
                        out.push(ch);
                        i += ch.len_utf8();
                    }
                }
                Ok(Some(Value::String(out)))
            }

            // --- Phase 2: String format ---
            "sprintf" => {
                let fmt = args.first().ok_or("[Runtime Error] sprintf() butuh minimal 1 argumen (format)")?.to_radr_string();
                let mut out = String::new();
                let mut arg_idx = 1;
                let mut chars = fmt.chars().peekable();
                while let Some(c) = chars.next() {
                    if c != '%' {
                        out.push(c);
                        continue;
                    }
                    if chars.peek() == Some(&'%') {
                        chars.next();
                        out.push('%');
                        continue;
                    }
                    // flags/width/precision
                    let mut spec = String::new();
                    while let Some(&sc) = chars.peek() {
                        if sc.is_ascii_digit() || sc == '.' || sc == '-' || sc == '+' || sc == ' ' || sc == '#' || sc == '0' {
                            spec.push(sc);
                            chars.next();
                        } else {
                            break;
                        }
                    }
                    let conv = chars.next().unwrap_or('s');
                    let a = args.get(arg_idx);
                    arg_idx += 1;
                    let rendered = match conv {
                        'd' | 'u' => {
                            let n = a.map(|v| v.to_radr_string().parse::<i64>().unwrap_or(0)).unwrap_or(0);
                            let w = spec_width(&spec);
                            if spec.split('.').next().unwrap_or("").contains('0') {
                                format!("{:0width$}", n, width = w)
                            } else {
                                format!("{:width$}", n, width = w)
                            }
                        }
                        'f' | 'F' => {
                            let n = a.map(|v| v.to_radr_string().parse::<f64>().unwrap_or(0.0)).unwrap_or(0.0);
                            let prec = spec_precision(&spec);
                            match prec {
                                Some(p) => format!("{:.*}", p, n),
                                None => format!("{:.6}", n),
                            }
                        }
                        'x' | 'X' | 'o' | 'b' => {
                            let n = a.map(|v| v.to_radr_string().parse::<i64>().unwrap_or(0)).unwrap_or(0).unsigned_abs();
                            let s = match conv {
                                'x' => format!("{:x}", n),
                                'X' => format!("{:X}", n),
                                'o' => format!("{:o}", n),
                                _ => format!("{:b}", n),
                            };
                            format!("{:>width$}", s, width = spec_width(&spec))
                        }
                        'c' => {
                            let n = a.map(|v| v.to_radr_string().parse::<u32>().unwrap_or(0)).unwrap_or(0);
                            char::from_u32(n).map(|c| c.to_string()).unwrap_or_default()
                        }
                        _ => {
                            // %s and unknown conversions: stringify, honor width
                            let s = a.map(|v| v.to_radr_string()).unwrap_or_default();
                            let w = spec_width(&spec);
                            if spec.starts_with('-') {
                                format!("{:<width$}", s, width = w)
                            } else {
                                format!("{:>width$}", s, width = w)
                            }
                        }
                    };
                    out.push_str(&rendered);
                }
                Ok(Some(Value::String(out)))
            }
            "printf" => {
                // validates format presence; rendering done by sprintf
                let _fmt = args.first().ok_or("[Runtime Error] printf() butuh minimal 1 argumen (format)")?.to_radr_string();
                let rendered = self.call_builtin("sprintf", &mut args.to_vec())?.unwrap_or(Value::Null);
                let s = rendered.to_radr_string();
                self.output.push_str(&s);
                Ok(Some(Value::Int(s.chars().count() as i64)))
            }
            "number_format" => {
                let num = args.first().ok_or("[Runtime Error] number_format() butuh 1 argumen")?
                    .to_radr_string().parse::<f64>().unwrap_or(0.0);
                let decimals = args.get(1).and_then(|v| v.to_radr_string().parse::<usize>().ok()).unwrap_or(0);
                let dec_point = args.get(2).map(|v| v.to_radr_string()).unwrap_or_else(|| ".".to_string());
                let thousands = args.get(3).map(|v| v.to_radr_string()).unwrap_or_else(|| ",".to_string());
                let rounded = format!("{:.*}", decimals, num);
                let (int_part, frac_part) = rounded.split_once('.').unwrap_or((&rounded, ""));
                let neg = int_part.starts_with('-');
                let digits: Vec<char> = int_part.trim_start_matches('-').chars().collect();
                let mut grouped = String::new();
                for (i, d) in digits.iter().enumerate() {
                    if i > 0 && (digits.len() - i).is_multiple_of(3) {
                        grouped.push_str(&thousands);
                    }
                    grouped.push(*d);
                }
                let mut out = String::new();
                if neg { out.push('-'); }
                out.push_str(&grouped);
                if decimals > 0 {
                    out.push_str(&dec_point);
                    out.push_str(frac_part);
                }
                Ok(Some(Value::String(out)))
            }
            "parse_str" => {
                if args.len() < 2 {
                    return Err("[Runtime Error] parse_str() butuh 2 argumen ($string, &$result)".to_string());
                }
                let raw = args[0].to_radr_string();
                let mut out = RadrArray::new();
                for pair in raw.split('&') {
                    if pair.is_empty() { continue; }
                    let (k, v) = match pair.split_once('=') {
                        Some((k, v)) => (k, v),
                        None => (pair, ""),
                    };
                    // PHP: spaces and dots in top-level keys become underscores
                    let key = k.replace([' ', '.'], "_");
                    let val = Value::String(url_decode_component(v));
                    if let Some((base, idx)) = key.split_once('[')
                        && let Some(idx) = idx.strip_suffix(']')
                    {
                        // ponytail: only flat [n] nesting, no deep chains
                        let base = base.to_string();
                        let idx_val = if idx.is_empty() {
                            out.entries.len() as i64
                        } else {
                            idx.parse::<i64>().unwrap_or(0)
                        };
                        match out.entries.iter_mut().find(|(ek, _)| *ek == ArrayKey::Str(base.clone())) {
                            Some((_, Value::Array(sub))) => sub.set(ArrayKey::Int(idx_val), val),
                            _ => {
                                let mut sub = RadrArray::new();
                                sub.set(ArrayKey::Int(idx_val), val);
                                out.entries.push((ArrayKey::Str(base), Value::Array(sub)));
                            }
                        }
                    } else {
                        out.entries.push((ArrayKey::Str(key), val));
                    }
                }
                // write-back to the by-ref variable happens in eval_call
                Ok(Some(Value::Array(out)))
            }
            "http_build_query" => {
                let arr = args.first().ok_or("[Runtime Error] http_build_query() butuh 1 argumen")?;
                match arr {
                    Value::Array(a) => {
                        let parts: Vec<String> = a.entries.iter().map(|(k, v)| {
                            let key = match k {
                                ArrayKey::Int(i) => i.to_string(),
                                ArrayKey::Str(s) => s.clone(),
                            };
                            format!("{}={}", url_encode_component(&key), url_encode_component(&v.to_radr_string()))
                        }).collect();
                        Ok(Some(Value::String(parts.join("&"))))
                    }
                    _ => Err("[Runtime Error] http_build_query() hanya menerima array".to_string()),
                }
            }

            // --- Phase 2: Array mutation (in-place; eval_call writes args[0] back) ---
            "array_push" => {
                if args.len() < 2 {
                    return Err("[Runtime Error] array_push() butuh minimal 2 argumen".to_string());
                }
                let extra: Vec<Value> = args[1..].to_vec();
                match &mut args[0] {
                    Value::Array(a) => {
                        for v in extra {
                            a.push(v);
                        }
                        Ok(Some(Value::Int(a.entries.len() as i64)))
                    }
                    _ => Err("[Runtime Error] array_push() argumen pertama harus array".to_string()),
                }
            }
            "array_pop" => {
                match &mut args[0] {
                    Value::Array(a) => {
                        let popped = a.entries.pop();
                        // php-src: decrement next free index when popped key was the tail
                        if let Some((ArrayKey::Int(i), _)) = &popped
                            && *i == a.next_index - 1
                        {
                            a.next_index -= 1;
                        }
                        Ok(Some(popped.map(|(_, v)| v).unwrap_or(Value::Null)))
                    }
                    _ => Err("[Runtime Error] array_pop() argumen harus array".to_string()),
                }
            }
            "array_shift" => {
                match &mut args[0] {
                    Value::Array(a) => {
                        if a.entries.is_empty() {
                            return Ok(Some(Value::Null));
                        }
                        let (_, first) = a.entries.remove(0);
                        // php-src: renumber numeric keys in order, keep string keys
                        let mut k: i64 = 0;
                        for entry in a.entries.iter_mut() {
                            if matches!(entry.0, ArrayKey::Int(_)) {
                                entry.0 = ArrayKey::Int(k);
                                k += 1;
                            }
                        }
                        a.next_index = k;
                        Ok(Some(first))
                    }
                    _ => Err("[Runtime Error] array_shift() argumen harus array".to_string()),
                }
            }
            "array_unshift" => {
                if args.len() < 2 {
                    return Err("[Runtime Error] array_unshift() butuh minimal 2 argumen".to_string());
                }
                let extra: Vec<Value> = args[1..].to_vec();
                match &mut args[0] {
                    Value::Array(a) => {
                        let old = std::mem::take(&mut a.entries);
                        let mut new = RadrArray::new();
                        for v in extra {
                            new.push(v);
                        }
                        for (k, v) in old {
                            match k {
                                ArrayKey::Str(_) => new.entries.push((k, v)),
                                ArrayKey::Int(_) => new.push(v),
                            }
                        }
                        new.next_index = new
                            .entries
                            .iter()
                            .filter(|(k, _)| matches!(k, ArrayKey::Int(_)))
                            .count() as i64;
                        *a = new;
                        Ok(Some(Value::Int(a.entries.len() as i64)))
                    }
                    _ => Err("[Runtime Error] array_unshift() argumen pertama harus array".to_string()),
                }
            }
            "sort" | "rsort" => {
                match &mut args[0] {
                    Value::Array(a) => {
                        let mut vals: Vec<Value> = a.entries.drain(..).map(|(_, v)| v).collect();
                        let desc = name == "rsort";
                        vals.sort_by(|x, y| {
                            let c = self.compare_values(x, y).unwrap_or(0).cmp(&0);
                            if desc { c.reverse() } else { c }
                        });
                        let n = vals.len();
                        a.entries = vals
                            .into_iter()
                            .enumerate()
                            .map(|(i, v)| (ArrayKey::Int(i as i64), v))
                            .collect();
                        a.next_index = n as i64;
                        Ok(Some(Value::Bool(true)))
                    }
                    _ => Err(format!("[Runtime Error] {}() argumen harus array", name)),
                }
            }
            "asort" => {
                match &mut args[0] {
                    Value::Array(a) => {
                        a.entries.sort_by(|(_, x), (_, y)| {
                            self.compare_values(x, y).unwrap_or(0).cmp(&0)
                        });
                        Ok(Some(Value::Bool(true)))
                    }
                    _ => Err("[Runtime Error] asort() argumen harus array".to_string()),
                }
            }
            "ksort" => {
                match &mut args[0] {
                    Value::Array(a) => {
                        a.entries.sort_by(|(k1, _), (k2, _)| match (k1, k2) {
                            (ArrayKey::Int(x), ArrayKey::Int(y)) => x.cmp(y),
                            (ArrayKey::Str(x), ArrayKey::Str(y)) => x.cmp(y),
                            (ArrayKey::Int(_), ArrayKey::Str(_)) => std::cmp::Ordering::Less,
                            (ArrayKey::Str(_), ArrayKey::Int(_)) => std::cmp::Ordering::Greater,
                        });
                        Ok(Some(Value::Bool(true)))
                    }
                    _ => Err("[Runtime Error] ksort() argumen harus array".to_string()),
                }
            }
            "usort" => {
                if args.len() < 2 {
                    return Err("[Runtime Error] usort() butuh 2 argumen ($array, $callback)".to_string());
                }
                let cb = args[1].clone();
                match &mut args[0] {
                    Value::Array(a) => {
                        let mut vals: Vec<Value> = a.entries.drain(..).map(|(_, v)| v).collect();
                        let mut cb_err: Option<String> = None;
                        vals.sort_by(|x, y| {
                            if cb_err.is_some() {
                                return std::cmp::Ordering::Equal;
                            }
                            match self.invoke_callable(cb.clone(), vec![x.clone(), y.clone()]) {
                                Ok(r) => {
                                    let n = match r {
                                        Value::Int(i) => i,
                                        Value::Float(f) => f as i64,
                                        Value::Bool(b) => i64::from(b),
                                        Value::String(s) => s.parse::<i64>().unwrap_or(0),
                                        _ => 0,
                                    };
                                    n.cmp(&0)
                                }
                                Err(e) => {
                                    cb_err = Some(e);
                                    std::cmp::Ordering::Equal
                                }
                            }
                        });
                        if let Some(e) = cb_err {
                            return Err(e);
                        }
                        let n = vals.len();
                        a.entries = vals
                            .into_iter()
                            .enumerate()
                            .map(|(i, v)| (ArrayKey::Int(i as i64), v))
                            .collect();
                        a.next_index = n as i64;
                        Ok(Some(Value::Bool(true)))
                    }
                    _ => Err("[Runtime Error] usort() argumen pertama harus array".to_string()),
                }
            }

            // --- Phase 2: Array merge/slice/search ---
            "array_merge" => {
                let mut out = RadrArray::new();
                for arg in args.iter() {
                    match arg {
                        Value::Array(a) => {
                            for (k, v) in &a.entries {
                                match k {
                                    ArrayKey::Int(_) => out.push(v.clone()),
                                    ArrayKey::Str(s) => out.set(ArrayKey::Str(s.clone()), v.clone()),
                                }
                            }
                        }
                        _ => return Err("[Runtime Error] array_merge() hanya menerima array".to_string()),
                    }
                }
                Ok(Some(Value::Array(out)))
            }
            "array_merge_recursive" => {
                fn merge_rec(a: &mut RadrArray, b: &RadrArray) {
                    for (k, v) in &b.entries {
                        match k {
                            ArrayKey::Int(_) => a.push(v.clone()),
                            ArrayKey::Str(s) => {
                                let pos = a.entries.iter().position(|(ek, _)| ek == &ArrayKey::Str(s.clone()));
                                if let Some(i) = pos {
                                    let mergeable = matches!(&a.entries[i].1, Value::Array(_))
                                        && matches!(v, Value::Array(_));
                                    if mergeable {
                                        let mut left = match a.entries[i].1.clone() {
                                            Value::Array(x) => x,
                                            _ => RadrArray::new(),
                                        };
                                        let right = match v {
                                            Value::Array(x) => x,
                                            _ => continue,
                                        };
                                        merge_rec(&mut left, right);
                                        a.entries[i].1 = Value::Array(left);
                                    } else {
                                        a.entries[i].1 = v.clone();
                                    }
                                } else {
                                    a.entries.push((ArrayKey::Str(s.clone()), v.clone()));
                                }
                            }
                        }
                    }
                }
                let mut out = RadrArray::new();
                for arg in args.iter() {
                    match arg {
                        Value::Array(a) => merge_rec(&mut out, a),
                        _ => return Err("[Runtime Error] array_merge_recursive() hanya menerima array".to_string()),
                    }
                }
                Ok(Some(Value::Array(out)))
            }
            "array_combine" => {
                let keys = match args.first() { Some(Value::Array(a)) => a, _ => return Err("[Runtime Error] array_combine() butuh 2 array".to_string()) };
                let vals = match args.get(1) { Some(Value::Array(a)) => a, _ => return Err("[Runtime Error] array_combine() butuh 2 array".to_string()) };
                if keys.entries.len() != vals.entries.len() {
                    return Err("[Runtime Error] array_combine(): jumlah keys dan values harus sama".to_string());
                }
                let mut out = RadrArray::new();
                for ((_, k), (_, v)) in keys.entries.iter().zip(vals.entries.iter()) {
                    let ak = match k {
                        Value::Int(i) => ArrayKey::Int(*i),
                        other => ArrayKey::Str(other.to_radr_string()),
                    };
                    out.set(ak, v.clone());
                }
                Ok(Some(Value::Array(out)))
            }
            "array_slice" => {
                let arr = match args.first() { Some(Value::Array(a)) => a, _ => return Err("[Runtime Error] array_slice() argumen pertama harus array".to_string()) };
                let offset = args.get(1).and_then(|v| v.to_radr_string().parse::<i64>().ok()).unwrap_or(0);
                let len_arg = args.get(2).and_then(|v| v.to_radr_string().parse::<i64>().ok());
                let preserve = args.get(3).map(|v| v.is_truthy()).unwrap_or(false);
                let n = arr.entries.len() as i64;
                let start = if offset < 0 { (n + offset).max(0) } else { offset.min(n) } as usize;
                let end = match len_arg {
                    Some(l) if l >= 0 => ((start as i64) + l).min(n) as usize,
                    Some(l) => (n + l).max(start as i64) as usize,
                    None => n as usize,
                };
                let mut out = RadrArray::new();
                for (i, (k, v)) in arr.entries.iter().enumerate() {
                    if i < start || i >= end { continue; }
                    if preserve {
                        out.set(k.clone(), v.clone());
                    } else {
                        match k {
                            ArrayKey::Str(s) => out.set(ArrayKey::Str(s.clone()), v.clone()),
                            ArrayKey::Int(_) => out.push(v.clone()),
                        }
                    }
                }
                Ok(Some(Value::Array(out)))
            }
            "array_splice" => {
                // Mutation: splice(array, offset, length?, replacement?)
                if args.is_empty() { return Err("[Runtime Error] array_splice() butuh argumen array".to_string()); }
                let offset = args.get(1).and_then(|v| v.to_radr_string().parse::<i64>().ok()).unwrap_or(0);
                let arr_len = match &args[0] { Value::Array(a) => a.entries.len() as i64, _ => return Err("[Runtime Error] array_splice() argumen pertama harus array".to_string()) };
                let length = args.get(2).and_then(|v| v.to_radr_string().parse::<i64>().ok()).unwrap_or(arr_len - offset);
                let repl: Vec<(ArrayKey, Value)> = match args.get(3) {
                    Some(Value::Array(a)) => a.entries.iter().map(|(_, v)| (ArrayKey::Int(0), v.clone())).collect(),
                    Some(v) => vec![(ArrayKey::Int(0), v.clone())],
                    None => Vec::new(),
                };
                let start = if offset < 0 { (arr_len + offset).max(0) } else { offset.min(arr_len) } as usize;
                let end = ((start as i64) + length).clamp(start as i64, arr_len) as usize;
                match &mut args[0] {
                    Value::Array(a) => {
                        let removed: Vec<(ArrayKey, Value)> = a.entries.drain(start..end).collect();
                        let mut new_entries = a.entries[..start].to_vec();
                        for (_, v) in &repl { new_entries.push((ArrayKey::Int(0), v.clone())); }
                        new_entries.extend_from_slice(&a.entries[start..]);
                        // renumber numeric keys sequentially
                        let mut k: i64 = 0;
                        for (ek, _) in new_entries.iter_mut() {
                            if matches!(ek, ArrayKey::Int(_)) { *ek = ArrayKey::Int(k); k += 1; }
                        }
                        a.entries = new_entries;
                        a.next_index = k;
                        let mut out = RadrArray::new();
                        for (ek, v) in removed {
                            match ek { ArrayKey::Int(_) => out.push(v), ArrayKey::Str(s) => out.set(ArrayKey::Str(s), v) }
                        }
                        Ok(Some(Value::Array(out)))
                    }
                    _ => Err("[Runtime Error] array_splice() argumen pertama harus array".to_string()),
                }
            }
            "array_chunk" => {
                let arr = match args.first() { Some(Value::Array(a)) => a, _ => return Err("[Runtime Error] array_chunk() argumen pertama harus array".to_string()) };
                let size = args.get(1).and_then(|v| v.to_radr_string().parse::<usize>().ok()).unwrap_or(0);
                if size == 0 { return Err("[Runtime Error] array_chunk() size harus > 0".to_string()); }
                let preserve = args.get(2).map(|v| v.is_truthy()).unwrap_or(false);
                let mut outer = RadrArray::new();
                let mut chunk = RadrArray::new();
                for (i, (k, v)) in arr.entries.iter().enumerate() {
                    if preserve { chunk.set(k.clone(), v.clone()); }
                    else { match k { ArrayKey::Str(s) => chunk.set(ArrayKey::Str(s.clone()), v.clone()), ArrayKey::Int(_) => chunk.push(v.clone()) } }
                    if chunk.entries.len() == size || i == arr.entries.len() - 1 {
                        outer.push(Value::Array(chunk));
                        chunk = RadrArray::new();
                    }
                }
                Ok(Some(Value::Array(outer)))
            }
            "array_column" => {
                let arr = match args.first() { Some(Value::Array(a)) => a, _ => return Err("[Runtime Error] array_column() argumen pertama harus array".to_string()) };
                let col = args.get(1).map(|v| v.to_radr_string()).unwrap_or_default();
                let index_key = args.get(2).map(|v| v.to_radr_string());
                let mut out = RadrArray::new();
                for (_, row_v) in &arr.entries {
                    if let Value::Array(row) = row_v {
                        let found = row.entries.iter().find(|(k, _)| match k { ArrayKey::Str(s) => s == &col, ArrayKey::Int(i) => i.to_string() == col });
                        if let Some((_, v)) = found {
                            if let Some(ref ik) = index_key {
                                let idx = row.entries.iter().find(|(k, _)| match k { ArrayKey::Str(s) => s == ik, ArrayKey::Int(i) => &i.to_string() == ik }).map(|(_, v)| match v { Value::Int(i) => ArrayKey::Int(*i), other => ArrayKey::Str(other.to_radr_string()) });
                                if let Some(ik2) = idx { out.set(ik2, v.clone()); } else { out.push(v.clone()); }
                            } else {
                                out.push(v.clone());
                            }
                        }
                    }
                }
                Ok(Some(Value::Array(out)))
            }
            "array_unique" => {
                let arr = match args.first() { Some(Value::Array(a)) => a, _ => return Err("[Runtime Error] array_unique() argumen pertama harus array".to_string()) };
                let mut out = RadrArray::new();
                let mut seen: Vec<Value> = Vec::new();
                for (k, v) in &arr.entries {
                    if !seen.iter().any(|s| self.is_loose_equal(s, v)) {
                        seen.push(v.clone());
                        out.set(k.clone(), v.clone());
                    }
                }
                Ok(Some(Value::Array(out)))
            }
            "array_reverse" => {
                let arr = match args.first() { Some(Value::Array(a)) => a, _ => return Err("[Runtime Error] array_reverse() argumen pertama harus array".to_string()) };
                let preserve = args.get(1).map(|v| v.is_truthy()).unwrap_or(false);
                let mut out = RadrArray::new();
                let mut rev: Vec<_> = arr.entries.clone();
                rev.reverse();
                for (k, v) in rev {
                    if preserve { out.set(k, v); }
                    else { match k { ArrayKey::Str(s) => out.set(ArrayKey::Str(s), v), ArrayKey::Int(_) => out.push(v) } }
                }
                Ok(Some(Value::Array(out)))
            }
            "array_flip" => {
                let arr = match args.first() { Some(Value::Array(a)) => a, _ => return Err("[Runtime Error] array_flip() argumen pertama harus array".to_string()) };
                let mut out = RadrArray::new();
                for (k, v) in &arr.entries {
                    let new_key = match v { Value::Int(i) => ArrayKey::Int(*i), other => ArrayKey::Str(other.to_radr_string()) };
                    let new_val = match k { ArrayKey::Int(i) => Value::Int(*i), ArrayKey::Str(s) => Value::String(s.clone()) };
                    out.set(new_key, new_val);
                }
                Ok(Some(Value::Array(out)))
            }
            "array_diff" => {
                let base = match args.first() { Some(Value::Array(a)) => a.clone(), _ => return Err("[Runtime Error] array_diff() argumen pertama harus array".to_string()) };
                let mut others: Vec<Value> = Vec::new();
                for arg in args.iter().skip(1) {
                    if let Value::Array(a) = arg { for (_, v) in &a.entries { others.push(v.clone()); } }
                }
                let mut out = RadrArray::new();
                for (k, v) in &base.entries {
                    if !others.iter().any(|o| self.is_loose_equal(o, v)) { out.set(k.clone(), v.clone()); }
                }
                Ok(Some(Value::Array(out)))
            }
            "array_intersect" => {
                let base = match args.first() { Some(Value::Array(a)) => a.clone(), _ => return Err("[Runtime Error] array_intersect() argumen pertama harus array".to_string()) };
                let mut others: Vec<&RadrArray> = Vec::new();
                for arg in args.iter().skip(1) { if let Value::Array(a) = arg { others.push(a); } }
                let mut out = RadrArray::new();
                for (k, v) in &base.entries {
                    let in_all = others.iter().all(|o| o.entries.iter().any(|(_, ov)| self.is_loose_equal(ov, v)));
                    if in_all { out.set(k.clone(), v.clone()); }
                }
                Ok(Some(Value::Array(out)))
            }
            "array_key_exists" => {
                let key = args.first().map(|v| match v { Value::Int(i) => ArrayKey::Int(*i), other => ArrayKey::Str(other.to_radr_string()) }).ok_or("[Runtime Error] array_key_exists() butuh 2 argumen")?;
                let arr = match args.get(1) { Some(Value::Array(a)) => a, _ => return Err("[Runtime Error] array_key_exists() argumen ke-2 harus array".to_string()) };
                Ok(Some(Value::Bool(arr.entries.iter().any(|(k, _)| k == &key))))
            }
            "array_search" => {
                let needle = args.first().ok_or("[Runtime Error] array_search() butuh 2 argumen")?;
                let arr = match args.get(1) { Some(Value::Array(a)) => a, _ => return Err("[Runtime Error] array_search() argumen ke-2 harus array".to_string()) };
                let strict = args.get(2).map(|v| v.is_truthy()).unwrap_or(false);
                for (k, v) in &arr.entries {
                    let ok = if strict { self.is_strict_equal(v, needle) } else { self.is_loose_equal(v, needle) };
                    if ok { return Ok(Some(match k { ArrayKey::Int(i) => Value::Int(*i), ArrayKey::Str(s) => Value::String(s.clone()) })); }
                }
                Ok(Some(Value::Bool(false)))
            }
            "array_reduce" => {
                let arr = match args.first() { Some(Value::Array(a)) => a.clone(), _ => return Err("[Runtime Error] array_reduce() argumen pertama harus array".to_string()) };
                let cb = args.get(1).cloned().ok_or("[Runtime Error] array_reduce() butuh callback")?;
                let mut carry = args.get(2).cloned().unwrap_or(Value::Null);
                for (_, v) in &arr.entries {
                    carry = self.invoke_callable(cb.clone(), vec![carry, v.clone()])?;
                }
                Ok(Some(carry))
            }
            "extract" => {
                let arr = match args.first() { Some(Value::Array(a)) => a.clone(), _ => return Err("[Runtime Error] extract() butuh array".to_string()) };
                let mut n: i64 = 0;
                for (k, v) in &arr.entries {
                    if let ArrayKey::Str(s) = k {
                        self.set_var(s, v.clone());
                        n += 1;
                    }
                }
                Ok(Some(Value::Int(n)))
            }
            "compact" => {
                let mut out = RadrArray::new();
                for arg in args.iter() {
                    let name = arg.to_radr_string();
                    if let Ok(val) = self.get_var(&name) {
                        out.set(ArrayKey::Str(name), val);
                    }
                }
                Ok(Some(Value::Array(out)))
            }

            // --- Phase 2: Date/Time ---
            "time" => { Ok(Some(Value::Int(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs() as i64))) }
            "microtime" => {
                let as_float = args.first().map(|v| v.is_truthy()).unwrap_or(false);
                let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
                let sec = d.as_secs() as f64;
                let usec = d.subsec_micros() as f64 / 1_000_000.0;
                if as_float { Ok(Some(Value::Float(sec + usec))) }
                else { Ok(Some(Value::String(format!("{:.8} {}", usec, d.as_secs())))) }
            }
            "date" => {
                let fmt = args.first().ok_or("[Runtime Error] date() butuh minimal 1 argumen")?.to_radr_string();
                let ts = args.get(1).and_then(|v| v.to_radr_string().parse::<i64>().ok())
                    .unwrap_or_else(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs() as i64);
                Ok(Some(Value::String(php_date_format(&fmt, ts, false))))
            }
            "gmdate" => {
                let fmt = args.first().ok_or("[Runtime Error] gmdate() butuh minimal 1 argumen")?.to_radr_string();
                let ts = args.get(2-1).and_then(|v| v.to_radr_string().parse::<i64>().ok())
                    .unwrap_or_else(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs() as i64);
                Ok(Some(Value::String(php_date_format(&fmt, ts, true))))
            }
            "mktime" => {
                let h = args.first().and_then(|v| v.to_radr_string().parse::<i64>().ok()).unwrap_or(0);
                let m = args.get(1).and_then(|v| v.to_radr_string().parse::<i64>().ok()).unwrap_or(0);
                let s = args.get(2).and_then(|v| v.to_radr_string().parse::<i64>().ok()).unwrap_or(0);
                let mo = args.get(3).and_then(|v| v.to_radr_string().parse::<i64>().ok()).unwrap_or(1);
                let d = args.get(4).and_then(|v| v.to_radr_string().parse::<i64>().ok()).unwrap_or(1);
                let y = args.get(5).and_then(|v| v.to_radr_string().parse::<i64>().ok()).unwrap_or(1970);
                Ok(Some(Value::Int(php_mktime(h,m,s,mo,d,y))))
            }
            "strtotime" => {
                let s = args.first().ok_or("[Runtime Error] strtotime() butuh 1 argumen")?.to_radr_string();
                let base = args.get(1).and_then(|v| v.to_radr_string().parse::<i64>().ok())
                    .unwrap_or_else(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs() as i64);
                match php_strtotime(&s, base) { Some(ts)=>Ok(Some(Value::Int(ts))), None=>Ok(Some(Value::Bool(false))) }
            }

            // --- Phase 2: Session ---
            "session_start" => {
                if self.session_started { return Ok(Some(Value::Bool(true))); }
                if self.session_id.is_none() {
                    self.session_id = Some(Self::new_session_id());
                }
                self.session_started = true;
                self.session_destroyed = false;
                Ok(Some(Value::Bool(true)))
            }
            "session_destroy" => {
                if let Some(ref id) = self.session_id { self.session_data.remove(id); }
                self.session_started = false;
                self.session_destroyed = true;
                self.set_var("_SESSION", Value::Array(RadrArray::new()));
                // session_id tetap diisi agar server bisa hapus file cookie-id ini.
                Ok(Some(Value::Bool(true)))
            }
            "session_id" => {
                if args.is_empty() {
                    Ok(Some(self.session_id.clone().map(Value::String).unwrap_or(Value::Null)))
                } else {
                    let new_id = args[0].to_radr_string();
                    if let Some(old) = self.session_id.take() && let Some(data) = self.session_data.remove(&old) {
                        self.session_data.insert(new_id.clone(), data);
                    }
                    self.session_id = Some(new_id.clone());
                    Ok(Some(Value::String(new_id)))
                }
            }
            "session_regenerate_id" => {
                let delete_old = args.first().map(|v| v.is_truthy()).unwrap_or(false);
                let old = self.session_id.clone();
                let new_id = Self::new_session_id();
                if delete_old {
                    if let Some(ref old_id) = old {
                        self.session_data.remove(old_id);
                    }
                } else if let Some(old_id) = old.clone()
                    && let Some(data) = self.session_data.remove(&old_id) {
                        self.session_data.insert(new_id.clone(), data);
                    }
                self.session_id = Some(new_id);
                self.session_started = true;
                self.session_destroyed = false;
                // tell server to rotate cookie/file; carried via response header marker
                self.response_headers.push(("X-RSHP-Session-Regenerate".to_string(), if delete_old { "1".to_string() } else { "0".to_string() }));
                Ok(Some(Value::Bool(true)))
            }
            "setcookie" => {
                // Minimal options support: name, value, expires, path, domain, secure, httponly, samesite.
                let name = args.first().ok_or("[Runtime Error] setcookie() butuh nama cookie")?.to_radr_string();
                let val = args.get(1).map(|v| v.to_radr_string()).unwrap_or_default();
                let mut cookie = format!("{}={}", name, val);
                if let Some(expires) = args.get(2).and_then(|v| match v { Value::Int(i)=>Some(*i), _=>None })
                    && expires > 0 {
                    let max_age = (expires - std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs() as i64).max(0);
                    cookie.push_str(&format!("; Max-Age={}", max_age));
                }
                if let Some(path) = args.get(3).map(|v| v.to_radr_string())
                    && !path.is_empty() { cookie.push_str(&format!("; Path={}", path)); }
                if let Some(domain) = args.get(4).map(|v| v.to_radr_string())
                    && !domain.is_empty() { cookie.push_str(&format!("; Domain={}", domain)); }
                if args.get(5).map(|v| v.is_truthy()).unwrap_or(false) { cookie.push_str("; Secure"); }
                if args.get(6).map(|v| v.is_truthy()).unwrap_or(false) { cookie.push_str("; HttpOnly"); }
                if let Some(ss) = args.get(7).map(|v| v.to_radr_string())
                    && !ss.is_empty() { cookie.push_str(&format!("; SameSite={}", ss)); }
                self.response_headers.push(("Set-Cookie".to_string(), cookie));
                Ok(Some(Value::Bool(true)))
            }

            // --- Phase 2: URL/Env/System/Debug ---
            // --- Phase 2: Hash/Crypto ---
            "md5" => { let v=args.first().ok_or("[Runtime Error] md5() butuh 1 argumen")?; let bytes = match v { Value::Bytes(b)=>b.clone(), other=>other.to_radr_string().into_bytes() }; Ok(Some(Value::String(format!("{:x}", md5::compute(bytes))))) }
            "sha1" => { let v=args.first().ok_or("[Runtime Error] sha1() butuh 1 argumen")?; let bytes = match v { Value::Bytes(b)=>b.clone(), other=>other.to_radr_string().into_bytes() }; Ok(Some(Value::String(format!("{:x}", sha1::Sha1::digest(bytes))))) }
            "hash" => {
                let algo=args.first().ok_or("[Runtime Error] hash() butuh 2 argumen")?.to_radr_string();
                let data_bytes = match args.get(1).ok_or("[Runtime Error] hash() butuh 2 argumen")? { Value::Bytes(b)=>b.clone(), other=>other.to_radr_string().into_bytes() };
                let hex = match algo.as_str() {
                    "md5" => format!("{:x}", md5::compute(&data_bytes)),
                    "sha1" => format!("{:x}", sha1::Sha1::digest(&data_bytes)),
                    "sha256" => format!("{:x}", sha2::Sha256::digest(&data_bytes)),
                    "sha512" => format!("{:x}", sha2::Sha512::digest(&data_bytes)),
                    _ => return Err(format!("[Runtime Error] hash(): algoritma '{}' tidak didukung", algo)),
                };
                Ok(Some(Value::String(hex)))
            }
            "password_hash" => {
                let pass=args.first().ok_or("[Runtime Error] password_hash() butuh 2 argumen")?.to_radr_string();
                let algo=args.get(1).map(|v| v.to_radr_string()).unwrap_or_else(|| "default".to_string());
                let cost = args.get(2).and_then(|v| v.to_radr_string().parse::<u32>().ok()).unwrap_or(10);
                let hash = match algo.as_str() {
                    "default"|"2y" => bcrypt::hash(pass, cost).map_err(|e| format!("[Runtime Error] password_hash: {}", e))?,
                    _ => return Err(format!("[Runtime Error] password_hash(): algoritma '{}' tidak didukung", algo)),
                };
                Ok(Some(Value::String(hash)))
            }
            "password_verify" => {
                let pass=args.first().ok_or("[Runtime Error] password_verify() butuh 2 argumen")?.to_radr_string();
                let hash=args.get(1).ok_or("[Runtime Error] password_verify() butuh 2 argumen")?.to_radr_string();
                Ok(Some(Value::Bool(bcrypt::verify(pass, &hash).unwrap_or(false))))
            }

            // --- Phase 2: Regex (PCRE-ish subset via regex crate) ---
            "preg_match" => {
                let pat = args.first().ok_or("[Runtime Error] preg_match() butuh pattern")?.to_radr_string();
                let subject = args.get(1).ok_or("[Runtime Error] preg_match() butuh subject")?.to_radr_string();
                let re = self.php_regex(&pat)?;
                let found = re.captures(&subject);
                if let Some(ref caps) = found && args.len() >= 3 {
                    let mut arr = RadrArray::new();
                    for i in 0..caps.len() {
                        if let Some(m) = caps.get(i) { arr.push(Value::String(m.as_str().to_string())); }
                        else { arr.push(Value::String(String::new())); }
                    }
                }
                // matches writeback
                if args.len() >= 3 {
                    let mut arr = RadrArray::new();
                    if let Some(caps) = found.as_ref() {
                        for i in 0..caps.len() {
                            if let Some(m)=caps.get(i) { arr.push(Value::String(m.as_str().to_string())); } else { arr.push(Value::String(String::new())); }
                        }
                    }
                    args[2] = Value::Array(arr);
                }
                Ok(Some(Value::Int(if found.is_some(){1}else{0})))
            }
            "preg_match_all" => {
                let pat = args.first().ok_or("[Runtime Error] preg_match_all() butuh pattern")?.to_radr_string();
                let subject = args.get(1).ok_or("[Runtime Error] preg_match_all() butuh subject")?.to_radr_string();
                let re = self.php_regex(&pat)?;
                let mut full = RadrArray::new();
                let mut count: i64 = 0;
                for caps in re.captures_iter(&subject) {
                    if let Some(m)=caps.get(0) { full.push(Value::String(m.as_str().to_string())); }
                    count += 1;
                }
                if args.len() >= 3 { args[2] = Value::Array(full.clone()); }
                Ok(Some(Value::Int(count)))
            }
            "preg_replace" => {
                let pat = args.first().ok_or("[Runtime Error] preg_replace() butuh 3 argumen")?.to_radr_string();
                let repl = args.get(1).ok_or("[Runtime Error] preg_replace() butuh 3 argumen")?.to_radr_string();
                let subject = args.get(2).ok_or("[Runtime Error] preg_replace() butuh 3 argumen")?.to_radr_string();
                let re = self.php_regex(&pat)?;
                // ponytail: $1/$0 backrefs not translated; literal replacement
                let out = re.replace_all(&subject, repl.as_str()).into_owned();
                Ok(Some(Value::String(out)))
            }
            "preg_split" => {
                let pat = args.first().ok_or("[Runtime Error] preg_split() butuh 2 argumen")?.to_radr_string();
                let subject = args.get(1).ok_or("[Runtime Error] preg_split() butuh 2 argumen")?.to_radr_string();
                let re = self.php_regex(&pat)?;
                let mut out = RadrArray::new();
                for part in re.split(&subject) { out.push(Value::String(part.to_string())); }
                Ok(Some(Value::Array(out)))
            }
            "preg_quote" => {
                let s = args.first().ok_or("[Runtime Error] preg_quote() butuh 1 argumen")?.to_radr_string();
                let delim = args.get(1).map(|v| v.to_radr_string()).unwrap_or_default();
                let mut out = String::with_capacity(s.len());
                for c in s.chars() {
                    if matches!(c, '.'|'\\'|'+'|'*'|'?'|'['|'^'|']'|'$'|'('|')'|'{'|'}'|'='|'!'|'<'|'>'|'|'|':'|'-'|'#') || (!delim.is_empty() && delim.starts_with(c)) {
                        out.push('\\');
                    }
                    out.push(c);
                }
                Ok(Some(Value::String(out)))
            }
            "preg_last_error" => Ok(Some(Value::Int(self.last_preg_error))),

            // --- Phase 2: Filesystem/Path/IO ---
            "file_get_contents" => {
                let p=args.first().ok_or("[Runtime Error] file_get_contents() butuh 1 argumen")?.to_radr_string();
                let rp=self.resolve_relative_path(&p);
                let data=std::fs::read_to_string(&rp).map_err(|e| format!("[Runtime Error] file_get_contents({}): {}", rp.display(), e))?;
                Ok(Some(Value::String(data)))
            }
            "file_put_contents" => {
                let p=args.first().ok_or("[Runtime Error] file_put_contents() butuh 2 argumen")?.to_radr_string();
                let data=args.get(1).map(|v| v.to_radr_string()).unwrap_or_default();
                let flags=args.get(2).and_then(|v| v.to_radr_string().parse::<i64>().ok()).unwrap_or(0);
                let rp=self.resolve_relative_path(&p);
                if let Some(parent)=rp.parent() { let _=std::fs::create_dir_all(parent); }
                let n = if flags & 8 != 0 { // FILE_APPEND
                    use std::io::Write;
                    let mut f=std::fs::OpenOptions::new().create(true).append(true).open(&rp).map_err(|e| format!("[Runtime Error] file_put_contents({}): {}", rp.display(), e))?;
                    f.write_all(data.as_bytes()).map_err(|e| format!("[Runtime Error] file_put_contents: {}", e))?;
                    data.len()
                } else {
                    std::fs::write(&rp, data.as_bytes()).map_err(|e| format!("[Runtime Error] file_put_contents({}): {}", rp.display(), e))?;
                    data.len()
                };
                Ok(Some(Value::Int(n as i64)))
            }
            "unlink" => { let p=args.first().ok_or("[Runtime Error] unlink() butuh 1 argumen")?.to_radr_string(); let rp=self.resolve_relative_path(&p); Ok(Some(Value::Bool(std::fs::remove_file(&rp).is_ok()))) }
            "rename" => { let a=args.first().ok_or("[Runtime Error] rename() butuh 2 argumen")?.to_radr_string(); let b=args.get(1).ok_or("[Runtime Error] rename() butuh 2 argumen")?.to_radr_string(); let ra=self.resolve_relative_path(&a); let rb=self.resolve_relative_path(&b); Ok(Some(Value::Bool(std::fs::rename(&ra,&rb).is_ok()))) }
            "copy" => { let a=args.first().ok_or("[Runtime Error] copy() butuh 2 argumen")?.to_radr_string(); let b=args.get(1).ok_or("[Runtime Error] copy() butuh 2 argumen")?.to_radr_string(); let ra=self.resolve_relative_path(&a); let rb=self.resolve_relative_path(&b); Ok(Some(Value::Bool(std::fs::copy(&ra,&rb).is_ok()))) }
            "mkdir" => { let p=args.first().ok_or("[Runtime Error] mkdir() butuh 1 argumen")?.to_radr_string(); let recursive=args.get(2).map(|v| v.is_truthy()).unwrap_or(false); let rp=self.resolve_relative_path(&p); let r= if recursive { std::fs::create_dir_all(&rp) } else { std::fs::create_dir(&rp) }; Ok(Some(Value::Bool(r.is_ok()))) }
            "rmdir" => { let p=args.first().ok_or("[Runtime Error] rmdir() butuh 1 argumen")?.to_radr_string(); let rp=self.resolve_relative_path(&p); Ok(Some(Value::Bool(std::fs::remove_dir(&rp).is_ok()))) }
            "scandir" => {
                let p=args.first().ok_or("[Runtime Error] scandir() butuh 1 argumen")?.to_radr_string();
                let rp=self.resolve_relative_path(&p);
                let rd=std::fs::read_dir(&rp).map_err(|e| format!("[Runtime Error] scandir({}): {}", rp.display(), e))?;
                let mut names: Vec<String> = vec![".".to_string(), "..".to_string()];
                for e in rd.flatten() { names.push(e.file_name().to_string_lossy().into_owned()); }
                names.sort();
                let mut out=RadrArray::new(); for n in names { out.push(Value::String(n)); }
                Ok(Some(Value::Array(out)))
            }
            "glob" => {
                let pattern=args.first().ok_or("[Runtime Error] glob() butuh 1 argumen")?.to_radr_string();
                // ponytail: only `*` and `?` in final path segment, no **; upgrade to glob crate if needed.
                let p=std::path::PathBuf::from(&pattern);
                let (dir, pat) = match (p.parent(), p.file_name()) {
                    (Some(d), Some(f)) => (if d.as_os_str().is_empty(){ std::path::PathBuf::from(".") } else { d.to_path_buf() }, f.to_string_lossy().into_owned()),
                    _ => (std::path::PathBuf::from("."), pattern.clone()),
                };
                let mut out=RadrArray::new();
                if let Ok(rd)=std::fs::read_dir(&dir) {
                    let mut matches: Vec<String> = Vec::new();
                    for e in rd.flatten() {
                        let name=e.file_name().to_string_lossy().into_owned();
                        if glob_match(&pat, &name) {
                            let full = dir.join(&name).to_string_lossy().into_owned();
                            matches.push(full);
                        }
                    }
                    matches.sort();
                    for m in matches { out.push(Value::String(m)); }
                }
                Ok(Some(Value::Array(out)))
            }
            "is_readable" => { let p=args.first().map(|v| v.to_radr_string()).unwrap_or_default(); let rp=self.resolve_relative_path(&p); Ok(Some(Value::Bool(std::fs::metadata(&rp).map(|m| !m.permissions().readonly()).unwrap_or(false)))) }
            "is_writable" | "is_writeable" => { let p=args.first().map(|v| v.to_radr_string()).unwrap_or_default(); let rp=self.resolve_relative_path(&p); Ok(Some(Value::Bool(std::fs::metadata(&rp).map(|m| !m.permissions().readonly()).unwrap_or(false)))) }
            "realpath" => { let p=args.first().map(|v| v.to_radr_string()).unwrap_or_default(); let rp=self.resolve_relative_path(&p); match std::fs::canonicalize(&rp) { Ok(c)=>Ok(Some(Value::String(c.to_string_lossy().into_owned()))), Err(_)=>Ok(Some(Value::Bool(false))) } }
            "dirname" => { let p=args.first().map(|v| v.to_radr_string()).unwrap_or_default(); let pb=std::path::PathBuf::from(&p); Ok(Some(Value::String(pb.parent().map(|x| x.to_string_lossy().into_owned()).unwrap_or_else(|| ".".into())))) }
            "basename" => { let p=args.first().map(|v| v.to_radr_string()).unwrap_or_default(); let suf=args.get(1).map(|v| v.to_radr_string()); let name=std::path::Path::new(&p).file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default(); let out=match suf { Some(s) if name.ends_with(&s)=>name[..name.len()-s.len()].to_string(), _=>name }; Ok(Some(Value::String(out))) }
            "pathinfo" => {
                let p=args.first().map(|v| v.to_radr_string()).unwrap_or_default();
                let flags=args.get(1).and_then(|v| v.to_radr_string().parse::<i64>().ok());
                let pb=std::path::PathBuf::from(&p);
                let dirname=pb.parent().map(|x| x.to_string_lossy().into_owned()).unwrap_or_else(|| ".".into());
                let basename=pb.file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
                let extension=pb.extension().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
                let filename=pb.file_stem().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
                match flags {
                    Some(1) => Ok(Some(Value::String(dirname))),
                    Some(2) => Ok(Some(Value::String(basename))),
                    Some(4) => Ok(Some(Value::String(extension))),
                    Some(8) => Ok(Some(Value::String(filename))),
                    _ => { let mut arr=RadrArray::new();
                        arr.set(ArrayKey::Str("dirname".into()), Value::String(dirname));
                        arr.set(ArrayKey::Str("basename".into()), Value::String(basename));
                        arr.set(ArrayKey::Str("extension".into()), Value::String(extension));
                        arr.set(ArrayKey::Str("filename".into()), Value::String(filename));
                        Ok(Some(Value::Array(arr))) }
                }
            }

            "parse_url" => {
                let u = args.first().ok_or("[Runtime Error] parse_url() butuh 1 argumen")?.to_radr_string();
                let comp = args.get(1).and_then(|v| v.to_radr_string().parse::<i64>().ok());
                let mut out = RadrArray::new();
                // ponytail: minimal parser (scheme://host:port/path?query#fragment, user:pass@)
                let mut rest = u.clone();
                if let Some((scheme, r)) = rest.split_once("://") { out.set(ArrayKey::Str("scheme".into()), Value::String(scheme.into())); rest = r.to_string(); }
                let frag_split: Vec<&str> = rest.splitn(2,'#').collect();
                if frag_split.len()==2 { out.set(ArrayKey::Str("fragment".into()), Value::String(frag_split[1].into())); rest = frag_split[0].to_string(); }
                let q_split: Vec<&str> = rest.splitn(2,'?').collect();
                if q_split.len()==2 { out.set(ArrayKey::Str("query".into()), Value::String(q_split[1].into())); rest = q_split[0].to_string(); }
                let slash = rest.find('/');
                let (authority, path) = if let Some(i)=slash { (&rest[..i], Some(&rest[i..])) } else { (rest.as_str(), None) };
                if !authority.is_empty() {
                    let (auth, hostport) = if let Some((a,h)) = authority.rsplit_once('@') {
                        if let Some((user,pass)) = a.split_once(':') { out.set(ArrayKey::Str("user".into()), Value::String(user.into())); out.set(ArrayKey::Str("pass".into()), Value::String(pass.into())); }
                        else { out.set(ArrayKey::Str("user".into()), Value::String(a.into())); }
                        (Some(a), h)
                    } else { (None, authority) };
                    let _ = auth;
                    if let Some((h,p)) = hostport.rsplit_once(':') {
                        if let Ok(port)=p.parse::<i64>() { out.set(ArrayKey::Str("host".into()), Value::String(h.into())); out.set(ArrayKey::Str("port".into()), Value::Int(port)); }
                        else { out.set(ArrayKey::Str("host".into()), Value::String(hostport.into())); }
                    } else if !hostport.is_empty() { out.set(ArrayKey::Str("host".into()), Value::String(hostport.into())); }
                }
                if let Some(p)=path { out.set(ArrayKey::Str("path".into()), Value::String(p.into())); }
                if let Some(c)=comp {
                    let key = match c { 0=>"scheme",1=>"host",2=>"port",3=>"user",4=>"pass",5=>"path",6=>"query",7=>"fragment", _=>"" };
                    if key.is_empty() { return Ok(Some(Value::Null)); }
                    return Ok(Some(out.entries.iter().find(|(k,_)| matches!(k, ArrayKey::Str(s) if s==key)).map(|(_,v)| v.clone()).unwrap_or(Value::Null)));
                }
                Ok(Some(Value::Array(out)))
            }
            "filter_var" => {
                let v = args.first().map(|v| v.to_radr_string()).unwrap_or_default();
                let filter = args.get(1).and_then(|v| match v { Value::Int(i)=>Some(*i), Value::String(s)=>s.parse().ok(), _=>None }).unwrap_or(0);
                // PHP filter IDs (common): 258=VALIDATE_INT, 274=VALIDATE_EMAIL, 273=VALIDATE_URL, 258? actually 257=INT, 274=EMAIL, 277=URL, 258=BOOLEAN
                let ok = match filter {
                    257 => v.trim().parse::<i64>().is_ok(), // FILTER_VALIDATE_INT
                    258 => matches!(v.trim().to_lowercase().as_str(), "1"|"true"|"yes"|"on"|"0"|"false"|"no"|"off"|""), // FILTER_VALIDATE_BOOL (loose)
                    274 => { // FILTER_VALIDATE_EMAIL (simple)
                        let parts: Vec<&str> = v.split('@').collect();
                        parts.len()==2 && !parts[0].is_empty() && parts[1].contains('.') && !parts[1].starts_with('.') && !parts[1].ends_with('.')
                    }
                    273 => v.starts_with("http://") || v.starts_with("https://") || v.contains("://"), // FILTER_VALIDATE_URL (simple)
                    513 => { // FILTER_SANITIZE_EMAIL
                        let s: String = v.chars().filter(|c| c.is_ascii_alphanumeric() || "@._-+!#$%&'*+/=?^`{|}~".contains(*c)).collect();
                        return Ok(Some(Value::String(s)));
                    }
                    515 => { // FILTER_SANITIZE_NUMBER_INT
                        let s: String = v.chars().filter(|c| c.is_ascii_digit() || *c=='+' || *c=='-').collect();
                        return Ok(Some(Value::String(s)));
                    }
                    516 | 0 => return Ok(Some(Value::String(v))), // default / sanitize string-ish
                    _ => return Ok(Some(Value::String(v))),
                };
                if ok {
                    // for validate_int return int
                    if filter == 257 { return Ok(Some(Value::Int(v.trim().parse::<i64>().unwrap_or(0)))); }
                    if filter == 258 { return Ok(Some(Value::Bool(matches!(v.trim().to_lowercase().as_str(), "1"|"true"|"yes"|"on")))); }
                    Ok(Some(Value::String(v)))
                } else {
                    Ok(Some(Value::Bool(false)))
                }
            }
            "parse_ini_string" => {
                let ini = args.first().ok_or("[Runtime Error] parse_ini_string() butuh 1 argumen")?.to_radr_string();
                let mut arr = RadrArray::new();
                let mut section: Option<String> = None;
                for raw in ini.lines() {
                    let mut line = raw.trim();
                    if line.is_empty() || line.starts_with(';') || line.starts_with('#') { continue; }
                    // strip inline comment when unquoted
                    if !line.starts_with('[') {
                        let mut in_q = false;
                        let mut qch = '"';
                        let mut cut = line.len();
                        for (i,c) in line.char_indices() {
                            if (c == '"' || c == '\'') && (!in_q || c == qch) { in_q = !in_q; qch = c; }
                            if !in_q && (c == ';' || c == '#') { cut = i; break; }
                        }
                        line = line[..cut].trim();
                    }
                    if line.is_empty() { continue; }
                    if line.starts_with('[') && line.ends_with(']') {
                        section = Some(line[1..line.len()-1].trim().to_string());
                        arr.set(ArrayKey::Str(section.clone().unwrap()), Value::Array(RadrArray::new()));
                        continue;
                    }
                    if let Some((k,v)) = line.split_once('=') {
                        let key_raw = k.trim().to_string();
                        let val_raw = v.trim();
                        let val = if (val_raw.starts_with('"') && val_raw.ends_with('"')) || (val_raw.starts_with('\'') && val_raw.ends_with('\'')) {
                            val_raw[1..val_raw.len()-1].to_string()
                        } else { val_raw.to_string() };
                        let value = if val.eq_ignore_ascii_case("true") { Value::Bool(true) } else if val.eq_ignore_ascii_case("false") { Value::Bool(false) } else if let Ok(i)=val.parse::<i64>() { Value::Int(i) } else { Value::String(val) };
                        let is_array = key_raw.ends_with("[]");
                        let key = if is_array { key_raw[..key_raw.len()-2].to_string() } else { key_raw };
                        let target: &mut RadrArray = if let Some(sec) = &section {
                            if let Some((_, Value::Array(sec_arr))) = arr.entries.iter_mut().find(|(kk,_)| matches!(kk, ArrayKey::Str(s) if s==sec)) { sec_arr } else { &mut arr }
                        } else { &mut arr };
                        if is_array {
                            // append
                            let mut existing = match target.get(&ArrayKey::Str(key.clone())) { Some(Value::Array(a)) => a.clone(), _ => RadrArray::new() };
                            existing.push(value);
                            target.set(ArrayKey::Str(key), Value::Array(existing));
                        } else {
                            target.set(ArrayKey::Str(key), value);
                        }
                    }
                }
                Ok(Some(Value::Array(arr)))
            }
            "getenv" => {
                let name = args.first().map(|v| v.to_radr_string());
                match name {
                    None => {
                        let mut arr = RadrArray::new();
                        for (k,v) in std::env::vars() { arr.set(ArrayKey::Str(k), Value::String(v)); }
                        Ok(Some(Value::Array(arr)))
                    }
                    Some(n) => Ok(Some(std::env::var(&n).map(Value::String).unwrap_or(Value::Bool(false)))),
                }
            }
            "putenv" => {
                let assignment = args.first().ok_or("[Runtime Error] putenv() butuh 1 argumen")?.to_radr_string();
                if let Some((k,_v)) = assignment.split_once('=') {
                    // SAFETY: single-threaded runtime; PHP putenv is process-global too.
                    unsafe { std::env::set_var(k, _v); }
                }
                Ok(Some(Value::Bool(true)))
            }
            "error_reporting" => { Ok(Some(Value::Int(0))) } // ponytail: no error-level mask engine
            "version_compare" => {
                let a=args.first().map(|v| v.to_radr_string()).unwrap_or_default();
                let b=args.get(1).map(|v| v.to_radr_string()).unwrap_or_default();
                let op=args.get(2).map(|v| v.to_radr_string());
                let ord = version_cmp(&a,&b);
                Ok(Some(match op.as_deref() {
                    Some("<")|Some("lt") => Value::Bool(ord < 0),
                    Some("<=")|Some("le") => Value::Bool(ord <= 0),
                    Some(">")|Some("gt") => Value::Bool(ord > 0),
                    Some(">=")|Some("ge") => Value::Bool(ord >= 0),
                    Some("==")|Some("=")|Some("eq") => Value::Bool(ord == 0),
                    Some("!=")|Some("<>")|Some("ne") => Value::Bool(ord != 0),
                    _ => Value::Int(ord as i64),
                }))
            }
            "phpversion" => { Ok(Some(Value::String("8.1.0-rshp".to_string()))) }
            "var_dump" => {
                for (i,arg) in args.iter().enumerate() { if i>0 { self.output.push(' '); } self.output.push_str(&php_var_dump(arg,0)); }
                Ok(Some(Value::Null))
            }
            "print_r" => {
                let v = args.first().cloned().unwrap_or(Value::Null);
                let ret = args.get(1).map(|v| v.is_truthy()).unwrap_or(false);
                let s = php_print_r(&v,0);
                if ret { Ok(Some(Value::String(s))) } else { self.output.push_str(&s); Ok(Some(Value::Bool(true))) }
            }
            "var_export" => {
                let v = args.first().cloned().unwrap_or(Value::Null);
                let ret = args.get(1).map(|v| v.is_truthy()).unwrap_or(false);
                let s = php_var_export(&v,0);
                if ret { Ok(Some(Value::String(s))) } else { self.output.push_str(&s); Ok(Some(Value::Null)) }
            }

            // --- Phase 2: Math ---
            "abs" => { let v=args.first().ok_or("[Runtime Error] abs() butuh 1 argumen")?; Ok(Some(match v { Value::Int(i)=>Value::Int(i.abs()), Value::Float(f)=>Value::Float(f.abs()), other=>Value::Float(other.to_radr_string().parse::<f64>().unwrap_or(0.0).abs()) })) }
            "ceil" => { let v=args.first().ok_or("[Runtime Error] ceil() butuh 1 argumen")?.to_radr_string().parse::<f64>().unwrap_or(0.0); Ok(Some(Value::Float(v.ceil()))) }
            "floor" => { let v=args.first().ok_or("[Runtime Error] floor() butuh 1 argumen")?.to_radr_string().parse::<f64>().unwrap_or(0.0); Ok(Some(Value::Float(v.floor()))) }
            "round" => {
                let v=args.first().ok_or("[Runtime Error] round() butuh 1 argumen")?.to_radr_string().parse::<f64>().unwrap_or(0.0);
                let prec=args.get(1).and_then(|p| p.to_radr_string().parse::<i32>().ok()).unwrap_or(0);
                let factor=10f64.powi(prec);
                let shifted=v*factor;
                // PHP_ROUND_HALF_UP
                let r=if shifted>=0.0 {(shifted+0.5).floor()} else {(shifted-0.5).ceil()};
                Ok(Some(Value::Float(r/factor)))
            }
            "min" => {
                if args.is_empty() { return Err("[Runtime Error] min() butuh minimal 1 argumen".to_string()); }
                let vals: Vec<Value> = if args.len()==1 { if let Value::Array(a)=&args[0] { a.entries.iter().map(|(_,v)| v.clone()).collect() } else { args.to_vec() } } else { args.to_vec() };
                let mut best=vals.first().cloned().ok_or("[Runtime Error] min() array kosong")?;
                for v in vals.iter().skip(1) { if self.compare_values(v,&best).unwrap_or(0) < 0 { best=v.clone(); } }
                Ok(Some(best))
            }
            "max" => {
                if args.is_empty() { return Err("[Runtime Error] max() butuh minimal 1 argumen".to_string()); }
                let vals: Vec<Value> = if args.len()==1 { if let Value::Array(a)=&args[0] { a.entries.iter().map(|(_,v)| v.clone()).collect() } else { args.to_vec() } } else { args.to_vec() };
                let mut best=vals.first().cloned().ok_or("[Runtime Error] max() array kosong")?;
                for v in vals.iter().skip(1) { if self.compare_values(v,&best).unwrap_or(0) > 0 { best=v.clone(); } }
                Ok(Some(best))
            }
            "rand" | "mt_rand" => {
                let (minv,maxv) = match (args.first(), args.get(1)) {
                    (Some(a), Some(b)) => (a.to_radr_string().parse::<i64>().unwrap_or(0), b.to_radr_string().parse::<i64>().unwrap_or(i64::MAX)),
                    _ => (0i64, 2_147_483_647i64),
                };
                let (lo,hi) = if minv<=maxv {(minv,maxv)} else {(maxv,minv)};
                let span = (hi as u64).wrapping_sub(lo as u64).wrapping_add(1);
                let n = if span==0 { lo } else { lo + (Self::rand_u64() % span) as i64 };
                Ok(Some(Value::Int(n)))
            }
            "random_int" => {
                let minv=args.first().ok_or("[Runtime Error] random_int() butuh 2 argumen")?.to_radr_string().parse::<i64>().unwrap_or(0);
                let maxv=args.get(1).ok_or("[Runtime Error] random_int() butuh 2 argumen")?.to_radr_string().parse::<i64>().unwrap_or(0);
                if minv>maxv { return Err("[Runtime Error] random_int(): min > max".to_string()); }
                let span=(maxv as u64).wrapping_sub(minv as u64).wrapping_add(1);
                let n = if span==0 { minv } else { minv + (Self::rand_u64() % span) as i64 };
                Ok(Some(Value::Int(n)))
            }
            "pow" => {
                let base=args.first().ok_or("[Runtime Error] pow() butuh 2 argumen")?.to_radr_string().parse::<f64>().unwrap_or(0.0);
                let exp=args.get(1).ok_or("[Runtime Error] pow() butuh 2 argumen")?.to_radr_string().parse::<f64>().unwrap_or(0.0);
                let r=base.powf(exp);
                if r.fract()==0.0 && r>= (i64::MIN as f64) && r <= (i64::MAX as f64) { Ok(Some(Value::Int(r as i64))) } else { Ok(Some(Value::Float(r))) }
            }
            "sqrt" => { let v=args.first().ok_or("[Runtime Error] sqrt() butuh 1 argumen")?.to_radr_string().parse::<f64>().unwrap_or(0.0); Ok(Some(Value::Float(v.sqrt()))) }

            // --- Phase 2: Encoding ---
            "base64_encode" => { let v=args.first().ok_or("[Runtime Error] base64_encode() butuh 1 argumen")?; let bytes = match v { Value::Bytes(b)=>b.clone(), other=>other.to_radr_string().into_bytes() }; Ok(Some(Value::String(base64_encode_bytes(&bytes)))) }
            "base64_decode" => { let s=args.first().ok_or("[Runtime Error] base64_decode() butuh 1 argumen")?.to_radr_string(); match base64_decode_bytes(&s) { Some(b)=>Ok(Some(Value::Bytes(b))), None=>Ok(Some(Value::Bool(false))) } }
            "urlencode" => { let s=args.first().ok_or("[Runtime Error] urlencode() butuh 1 argumen")?.to_radr_string(); Ok(Some(Value::String(url_encode_component(&s)))) }
            "urldecode" => { let s=args.first().ok_or("[Runtime Error] urldecode() butuh 1 argumen")?.to_radr_string(); Ok(Some(Value::String(url_decode_component(&s)))) }
            "bin2hex" => { let v=args.first().ok_or("[Runtime Error] bin2hex() butuh 1 argumen")?; let bytes = match v { Value::Bytes(b)=>b.clone(), other=>other.to_radr_string().into_bytes() }; let mut o=String::new(); for b in bytes { o.push_str(&format!("{:02x}", b)); } Ok(Some(Value::String(o))) }
            "uniqid" => {
                let prefix=args.first().map(|v| v.to_radr_string()).unwrap_or_default();
                let now=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
                let hex=format!("{:08x}{:05x}", now.as_secs() as u32, now.subsec_micros() & 0xfffff);
                Ok(Some(Value::String(format!("{}{}", prefix, hex))))
            }
            "random_bytes" => {
                let len=args.first().ok_or("[Runtime Error] random_bytes() butuh 1 argumen")?.to_radr_string().parse::<usize>().unwrap_or(0);
                let mut bytes=vec![0u8; len];
                if getrandom::getrandom(&mut bytes).is_err() {
                    let mut seed=Self::rand_u64();
                    for b in bytes.iter_mut() { seed ^= seed<<13; seed ^= seed>>7; seed ^= seed<<17; *b = (seed & 0xff) as u8; }
                }
                // Return binary-safe bytes.
                Ok(Some(Value::Bytes(bytes)))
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
            "is_uploaded_file" => {
                let p = args.first().map(|v| v.to_radr_string()).unwrap_or_default();
                let rp = std::path::PathBuf::from(&p);
                let name_ok = rp.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("rshp_upload_"));
                let dir_ok = rp.parent().is_some_and(|d| d == std::env::temp_dir());
                Ok(Some(Value::Bool(rp.is_file() && name_ok && dir_ok)))
            }
            "move_uploaded_file" => {
                let from = args.first().map(|v| v.to_radr_string()).unwrap_or_default();
                let to = args.get(1).map(|v| v.to_radr_string()).unwrap_or_default();
                let from_p = std::path::PathBuf::from(&from);
                let name_ok = from_p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("rshp_upload_"));
                let dir_ok = from_p.parent().is_some_and(|d| d == std::env::temp_dir());
                if !from_p.is_file() || !name_ok || !dir_ok { return Ok(Some(Value::Bool(false))); }
                let rp_to = self.resolve_relative_path(&to);
                if let Some(parent) = rp_to.parent() { let _ = std::fs::create_dir_all(parent); }
                match std::fs::rename(&from_p, &rp_to).or_else(|_| { std::fs::copy(&from_p, &rp_to).map(|_| { let _ = std::fs::remove_file(&from_p); }) }) {
                    Ok(_) => Ok(Some(Value::Bool(true))),
                    Err(_) => Ok(Some(Value::Bool(false))),
                }
            }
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
            "is_string" => Ok(Some(Value::Bool(matches!(args.first(), Some(Value::String(_) | Value::Bytes(_)))))),
            "is_array" => Ok(Some(Value::Bool(matches!(args.first(), Some(Value::Array(_)))))),
            "is_object" => Ok(Some(Value::Bool(matches!(args.first(), Some(Value::Object(_)))))),
            "gettype" => {
                let t = match args.first().unwrap_or(&Value::Null) {
                    Value::Int(_) => "integer",
                    Value::Float(_) => "double",
                    Value::String(_) | Value::Bytes(_) => "string",
                    Value::Bool(_) => "boolean",
                    Value::Array(_) => "array",
                    Value::Object(_) => "object",
                    Value::Null => "NULL",
                    Value::UserFunction{..} | Value::Closure{..} | Value::ArrowFn{..} => "object",
                    Value::EnumCase(_) => "object",
                    Value::DbConn(_) => "resource",
                };
                Ok(Some(Value::String(t.to_string())))
            }
            "intval" => {
                let v = args.first().unwrap_or(&Value::Null);
                let base = args.get(1).and_then(|x| match x { Value::Int(i)=>Some(*i as i32), _=>None }).unwrap_or(10);
                let n = match v {
                    Value::Int(i) => *i,
                    Value::Float(f) => *f as i64,
                    Value::Bool(b) => if *b { 1 } else { 0 },
                    Value::String(s) => {
                        let t = s.trim();
                        if base == 10 {
                            // PHP-like: parse leading numeric portion
                            let mut end = 0usize;
                            let mut seen_digit = false;
                            for (i,c) in t.char_indices() {
                                if (c == '+' || c == '-') && i == 0 { end = i+1; continue; }
                                if c.is_ascii_digit() { seen_digit = true; end = i+1; continue; }
                                break;
                            }
                            if !seen_digit { 0 } else { t[..end].parse::<i64>().unwrap_or(0) }
                        } else {
                            i64::from_str_radix(t.trim_start_matches(['+', '-']), base as u32).unwrap_or(0)
                                * if t.starts_with('-') { -1 } else { 1 }
                        }
                    }
                    Value::Array(a) => if a.entries.is_empty() { 0 } else { 1 },
                    Value::Null => 0,
                    _ => 1,
                };
                Ok(Some(Value::Int(n)))
            }
            "floatval" | "doubleval" => {
                let v = args.first().unwrap_or(&Value::Null);
                let n = match v {
                    Value::Float(f) => *f,
                    Value::Int(i) => *i as f64,
                    Value::Bool(b) => if *b { 1.0 } else { 0.0 },
                    Value::String(s) => s.trim().parse::<f64>().unwrap_or(0.0),
                    _ => 0.0,
                };
                Ok(Some(Value::Float(n)))
            }
            "strval" => {
                let v = args.first().unwrap_or(&Value::Null);
                Ok(Some(Value::String(v.to_radr_string())))
            }
            "boolval" => {
                let v = args.first().unwrap_or(&Value::Null);
                Ok(Some(Value::Bool(v.is_truthy())))
            }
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
            "get_called_class" => {
                let called = self
                    .called_class_stack
                    .last()
                    .cloned()
                    .ok_or_else(|| {
                        "[Runtime Error] get_called_class() dipanggil di luar konteks class"
                            .to_string()
                    })?;
                Ok(Some(Value::String(called)))
            }

            // --- Reflection / Existence Checks ---
            "function_exists" => {
                let fn_name = args.first().map(|v| v.to_radr_string()).unwrap_or_default();
                let builtins = [
                    "strlen", "str_replace", "str_ireplace", "strtolower", "strtoupper", "trim", "ltrim", "rtrim",
                    "explode", "implode", "substr", "str_contains", "str_starts_with", "str_ends_with",
                    "strpos", "strrpos", "stripos", "htmlspecialchars", "htmlspecialchars_decode", "strip_tags",
                    "str_pad", "str_repeat", "nl2br", "sprintf", "printf", "number_format", "parse_str", "http_build_query",
                    "count", "array_push", "array_pop", "array_shift", "array_unshift",
                    "array_merge", "array_merge_recursive", "array_combine", "array_slice", "array_splice",
                    "array_chunk", "array_column", "array_unique", "array_reverse", "array_flip",
                    "array_diff", "array_intersect", "array_key_exists", "array_search", "array_reduce",
                    "array_keys", "array_values", "array_first", "array_last", "array_is_list", "array_map", "array_filter", "array_find", "array_all", "array_any",
                    "sort", "rsort", "asort", "ksort", "usort", "extract", "compact", "in_array",
                    "file_get_contents", "file_put_contents", "unlink", "rename", "copy",
                    "mkdir", "rmdir", "scandir", "glob", "is_readable", "is_writable", "is_writeable",
                    "realpath", "dirname", "basename", "pathinfo",
                    "time", "microtime", "date", "strtotime", "mktime", "gmdate",
                    "abs", "ceil", "floor", "round", "min", "max", "rand", "mt_rand", "random_int", "pow", "sqrt",
                    "base64_encode", "base64_decode", "urlencode", "urldecode", "md5", "sha1", "hash",
                    "password_hash", "password_verify", "uniqid", "random_bytes", "bin2hex",
                    "parse_url", "getenv", "putenv", "error_reporting", "version_compare", "phpversion",
                    "print_r", "var_dump", "var_export",
                    "preg_match", "preg_match_all", "preg_replace", "preg_split",
                    "session_start", "session_destroy", "session_id", "session_regenerate_id", "setcookie",
                    "json_encode", "json_decode", "json_validate",
                    "header", "http_response_code", "db_connect", "db_exec", "db_query", "db_last_insert_id",
                    "file_exists", "is_file", "is_dir", "readfile",
                    "is_null", "is_bool", "is_int", "is_float", "is_numeric", "is_string", "is_array", "is_object", "is_callable",
                    "get_class", "function_exists", "class_exists", "method_exists", "property_exists",
                    "call_user_func", "call_user_func_array", "define", "constant",
                ];
                let exists = self.functions.contains_key(&fn_name) || builtins.contains(&fn_name.as_str());
                Ok(Some(Value::Bool(exists)))
            }
            "spl_autoload_register" => {
                let cb = args.first().cloned().unwrap_or(Value::Null);
                self.autoloaders.push(cb);
                Ok(Some(Value::Bool(true)))
            }
            "class_exists" => {
                let cls_name = args.first().map(|v| v.to_radr_string()).unwrap_or_default();
                let resolved = self.resolve_class_name(&cls_name);
                let mut exists = self.classes.contains_key(&resolved) || self.classes.contains_key(&cls_name);
                if !exists {
                    // ponytail: always autoloads (PHP default true); upgrade $autoload param
                    let _ = self.try_autoload(&resolved);
                    exists = self.classes.contains_key(&resolved) || self.classes.contains_key(&cls_name);
                }
                Ok(Some(Value::Bool(exists)))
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

    fn resolve_name(&self, name: &str, aliases: &HashMap<String, String>) -> String {
        if name.starts_with('\\') {
            return name.trim_start_matches('\\').to_string();
        }
        // qualified: Foo\Bar -> check first segment alias
        if let Some((first, rest)) = name.split_once('\\') {
            if let Some(mapped) = aliases.get(first) {
                let base = mapped.trim_start_matches('\\');
                return format!("{}\\{}", base, rest);
            }
            return match &self.current_namespace {
                Some(ns) if !ns.is_empty() => format!("{}\\{}", ns, name),
                _ => name.to_string(),
            };
        }
        // unqualified
        if let Some(mapped) = aliases.get(name) {
            return mapped.trim_start_matches('\\').to_string();
        }
        match &self.current_namespace {
            Some(ns) if !ns.is_empty() => format!("{}\\{}", ns, name),
            _ => name.to_string(),
        }
    }

    fn resolve_class_name(&self, name: &str) -> String {
        self.resolve_name(name, &self.use_aliases)
    }

    fn try_autoload(&mut self, class_name: &str) -> Result<bool, String> {
        let loaders = self.autoloaders.clone();
        for loader in loaders {
            if matches!(loader, Value::Null) {
                // ponytail: default PSR-4-ish loader — relative/absolute .rshp by FQN path
                let rel = class_name.replace('\\', "/") + ".rshp";
                let resolved = self.resolve_relative_path(&rel);
                if resolved.exists() {
                    let _ = self.include_path(&rel, IncludeKind::IncludeOnce, true);
                    if self.class_known(class_name) { return Ok(true); }
                }
            } else {
                self.invoke_callable(loader, vec![Value::String(class_name.to_string())])?;
                if self.class_known(class_name) { return Ok(true); }
            }
        }
        Ok(false)
    }

    fn class_known(&self, class_name: &str) -> bool {
        self.classes.contains_key(class_name)
            || self.interfaces.contains_key(class_name)
            || self.traits.contains_key(class_name)
            || self.enums.contains_key(class_name)
    }

    /// Include/require logic shared by eval_include and autoloader.
    fn include_path(&mut self, raw_path: &str, kind: IncludeKind, is_autoload: bool) -> Result<Value, String> {
        let candidate = Path::new(raw_path);
        let resolved = if candidate.is_absolute() {
            candidate.to_path_buf()
        } else if let Some(ref cur) = self.current_file {
            if let Some(parent) = cur.parent() { parent.join(candidate) } else { candidate.to_path_buf() }
        } else {
            candidate.to_path_buf()
        };

        let is_required = matches!(kind, IncludeKind::Require | IncludeKind::RequireOnce);
        let is_once = matches!(kind, IncludeKind::IncludeOnce | IncludeKind::RequireOnce);

        let canon = match fs::canonicalize(&resolved) {
            Ok(p) => p,
            Err(_) => {
                if is_autoload { return Ok(Value::Bool(false)); }
                if is_required {
                    return Err(format!("[Fatal Error] require(): Gagal membuka file '{}'", resolved.display()));
                } else {
                    eprintln!("[Warning] include(): Gagal membuka file '{}'", resolved.display());
                    return Ok(Value::Bool(false));
                }
            }
        };

        if is_once && self.included_files.contains(&canon) {
            return Ok(Value::Bool(true));
        }

        let source = fs::read_to_string(&canon).map_err(|e| {
            format!("[Runtime Error] Gagal membaca '{}': {}", canon.display(), e)
        })?;

        self.included_files.insert(canon.clone());
        let mut lexer = Lexer::new(&source);
        let tokens = lexer.tokenize()?;
        let mut parser = Parser::new(tokens);
        let stmts = parser.parse()?;

        let prev_file = self.current_file.replace(canon);
        let prev_ns = self.current_namespace.clone();
        let prev_use = self.use_aliases.clone();
        let prev_use_fn = self.use_function_aliases.clone();
        let prev_use_const = self.use_const_aliases.clone();
        self.current_namespace = None;
        self.use_aliases.clear();
        self.use_function_aliases.clear();
        self.use_const_aliases.clear();
        let exec_res = self.execute_block(&stmts);
        self.current_file = prev_file;
        self.current_namespace = prev_ns;
        self.use_aliases = prev_use;
        self.use_function_aliases = prev_use_fn;
        self.use_const_aliases = prev_use_const;

        match exec_res? {
            ControlFlow::Return(val) => Ok(val),
            ControlFlow::None => Ok(Value::Int(1)),
            ControlFlow::Throw(exc) => { self.pending_exception = Some(exc); Err("__RADR_THROW__".to_string()) }
            ControlFlow::Exit => Err("__RADR_EXIT__".to_string()),
            ControlFlow::Break(_) | ControlFlow::Continue(_) => Err("[Runtime Error] 'break'/'continue' di luar loop".to_string()),
        }
    }

    fn qualify_decl_name(&self, name: &str) -> String {
        if name.starts_with('\\') {
            return name.trim_start_matches('\\').to_string();
        }
        match &self.current_namespace {
            Some(ns) if !ns.is_empty() => format!("{}\\{}", ns, name),
            _ => name.to_string(),
        }
    }

    fn resolve_function_name(&self, name: &str) -> String {
        if name.starts_with('\\') {
            return name.trim_start_matches('\\').to_string();
        }
        if let Some((first, rest)) = name.split_once('\\') {
            if let Some(mapped) = self.use_function_aliases.get(first) {
                return format!("{}\\{}", mapped.trim_start_matches('\\'), rest);
            }
            return match &self.current_namespace {
                Some(ns) if !ns.is_empty() => format!("{}\\{}", ns, name),
                _ => name.to_string(),
            };
        }
        if let Some(mapped) = self.use_function_aliases.get(name) {
            return mapped.trim_start_matches('\\').to_string();
        }
        // Unqualified: prefer current-ns function, else global name.
        if let Some(ns) = &self.current_namespace
            && !ns.is_empty()
        {
            let fq = format!("{}\\{}", ns, name);
            if self.functions.contains_key(&fq) {
                return fq;
            }
        }
        name.to_string()
    }

    fn resolve_const_name(&self, name: &str) -> String {
        if name.starts_with('\\') {
            return name.trim_start_matches('\\').to_string();
        }
        if let Some((first, rest)) = name.split_once('\\') {
            if let Some(mapped) = self.use_const_aliases.get(first) {
                return format!("{}\\{}", mapped.trim_start_matches('\\'), rest);
            }
            return match &self.current_namespace {
                Some(ns) if !ns.is_empty() => format!("{}\\{}", ns, name),
                _ => name.to_string(),
            };
        }
        if let Some(mapped) = self.use_const_aliases.get(name) {
            return mapped.trim_start_matches('\\').to_string();
        }
        // Unqualified: prefer current-ns constant, else global name.
        if let Some(ns) = &self.current_namespace
            && !ns.is_empty()
        {
            let fq = format!("{}\\{}", ns, name);
            if self.global_constants.contains_key(&fq) {
                return fq;
            }
        }
        name.to_string()
    }

    fn eval_member_access(&mut self, obj_val: Value, member: &str) -> Result<Value, String> {
        match obj_val {
            Value::Object(obj_rc) => {
                // __get magic: properti tak terdefinisi
                let (declared, has_get) = {
                    let b = obj_rc.borrow();
                    let declared = self
                        .classes
                        .get(&b.class_name)
                        .map(|d| d.properties.iter().any(|p| p.name == *member))
                        .unwrap_or(false);
                    let has_get = self
                        .find_method_in_hierarchy(&b.class_name, "__get")
                        .is_some();
                    (declared, has_get)
                };
                if !declared && has_get {
                    return self.call_instance_method(
                        Value::Object(obj_rc),
                        "__get",
                        vec![Value::String(member.to_string())],
                    );
                }
                let borrowed = obj_rc.borrow();
                let prop = borrowed
                    .properties
                    .get(member)
                    .cloned()
                    .unwrap_or(Value::Null);
                // stdClass (hasil cast `(object)`) tidak terdaftar sebagai class —
                // object-nya hidup, jadi baca properti tetap sah; cek visibilitas
                // hanya bila deklarasinya memang ada.
                if let Some(def) = self.classes.get(&borrowed.class_name)
                    && let Some(pdecl) = def.properties.iter().find(|p| p.name == *member)
                {
                    self.check_visibility(&borrowed.class_name, &pdecl.visibility)?;
                }
                Ok(prop)
            }
            Value::EnumCase(ec) => match member {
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

    fn resolve_class_keyword(&self, name: &str) -> Result<String, String> {
        match name {
            "static" => self
                .called_class_stack
                .last()
                .cloned()
                .ok_or_else(|| {
                    "[Runtime Error] 'static' digunakan di luar konteks pemanggilan method"
                        .to_string()
                }),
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
            other => Ok(self.resolve_class_name(other)),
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

    /// Cek visibilitas method/property terhadap class_stack saat ini.
    fn check_visibility(&self, owner_class: &str, visibility: &Visibility) -> Result<(), String> {
        let current = self.class_stack.last().map(|s| s.as_str());
        match visibility {
            Visibility::Public => Ok(()),
            Visibility::Private => {
                if current == Some(owner_class) {
                    Ok(())
                } else {
                    Err(format!(
                        "[Runtime Error] Tidak dapat mengakses private member dari class '{}'",
                        owner_class
                    ))
                }
            }
            Visibility::Protected => {
                if let Some(cur) = current {
                    if cur == owner_class {
                        return Ok(());
                    }
                    let mut cursor = Some(cur.to_string());
                    while let Some(cls) = cursor {
                        if cls == owner_class {
                            return Ok(());
                        }
                        let Some(def) = self.classes.get(&cls) else { break; };
                        cursor = def.parent.clone();
                    }
                    Err(format!(
                        "[Runtime Error] Tidak dapat mengakses protected member dari class '{}'",
                        owner_class
                    ))
                } else {
                    Err("[Runtime Error] Tidak dapat mengakses protected member di luar class".to_string())
                }
            }
        }
    }

    fn instantiate_class(&mut self, class_name: &str, args: Vec<Value>) -> Result<Value, String> {
        if !self.classes.contains_key(class_name) {
            self.try_autoload(class_name)?;
        }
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

        let found = self.find_method_in_hierarchy(&class_name, method_name);
        let (owner_class, method) = match found {
            Some(x) => x,
            None => {
                // __call magic: method tak ditemukan → teruskan ke __call($name, $args)
                if self.find_method_in_hierarchy(&class_name, "__call").is_some() {
                    let mut arr = RadrArray::new();
                    for a in &args {
                        arr.push(a.clone());
                    }
                    let call_args = vec![
                        Value::String(method_name.to_string()),
                        Value::Array(arr),
                    ];
                    return self.call_instance_method(obj_val, "__call", call_args);
                }
                return Err(format!(
                    "[Runtime Error] Method '{}::{}()' tidak ditemukan",
                    class_name, method_name
                ));
            }
        };

        if method.is_abstract {
            return Err(format!(
                "[Fatal Error] Tidak dapat memanggil method abstract '{}::{}()'",
                class_name, method_name
            ));
        }
        self.check_visibility(&owner_class, &method.visibility)?;

        let mut local_scope = HashMap::new();
        local_scope.insert("this".to_string(), obj_val);
        self.bind_params(&method.params, &args, &mut local_scope)?;

        self.scopes.push(local_scope);
        self.class_stack.push(owner_class);
        self.called_class_stack.push(class_name.clone());
        self.function_stack.push(method.name.clone());
        let exec_res = self.execute_block(&method.body);
        self.function_stack.pop();
        self.called_class_stack.pop();
        self.class_stack.pop();
        self.scopes.pop();

        match exec_res? {
            ControlFlow::Return(v) => {
                if let Some(rt) = &method.return_type {
                    self.validate_return_type(method_name, rt, &v)?;
                }
                Ok(v)
            }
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
        if !self.classes.contains_key(class_name) {
            self.try_autoload(class_name)?;
        }
        let found = self.find_method_in_hierarchy(class_name, method_name);
        let (owner_class, method) = match found {
            Some(x) => x,
            None => {
                // __callStatic magic
                if self.find_method_in_hierarchy(class_name, "__callStatic").is_some() {
                    let mut arr = RadrArray::new();
                    for a in &args {
                        arr.push(a.clone());
                    }
                    let call_args = vec![
                        Value::String(method_name.to_string()),
                        Value::Array(arr),
                    ];
                    return self.call_static_method(class_name, "__callStatic", call_args);
                }
                return Err(format!(
                    "[Runtime Error] Static method '{}::{}()' tidak ditemukan",
                    class_name, method_name
                ));
            }
        };

        if method.is_abstract {
            return Err(format!(
                "[Fatal Error] Tidak dapat memanggil static method abstract '{}::{}()'",
                class_name, method_name
            ));
        }
        self.check_visibility(&owner_class, &method.visibility)?;

        let mut local_scope = HashMap::new();
        if let Ok(this_val) = self.get_var("this") {
            local_scope.insert("this".to_string(), this_val);
        }
        self.bind_params(&method.params, &args, &mut local_scope)?;

        self.scopes.push(local_scope);
        self.class_stack.push(owner_class);
        self.called_class_stack.push(class_name.to_string());
        self.function_stack.push(method.name.clone());
        let exec_res = self.execute_block(&method.body);
        self.function_stack.pop();
        self.called_class_stack.pop();
        self.class_stack.pop();
        self.scopes.pop();

        match exec_res? {
            ControlFlow::Return(v) => {
                if let Some(rt) = &method.return_type {
                    self.validate_return_type(method_name, rt, &v)?;
                }
                Ok(v)
            }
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
            ControlFlow::Return(v) => {
                if let Some(rt) = &method.return_type {
                    self.validate_return_type(method_name, rt, &v)?;
                }
                Ok(v)
            }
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
        let resolved_expected: Vec<String> = expected_types.iter().map(|t| self.resolve_class_name(t)).collect();
        let mut cursor = Some(actual_class);
        while let Some(curr) = cursor {
            if expected_types.iter().any(|t| t == &curr) || resolved_expected.iter().any(|t| t == &curr) {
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
            Value::Bytes(b) => serde_json::Value::String(b.iter().map(|x| *x as char).collect()),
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

    pub fn get_var(&self, name: &str) -> Result<Value, String> {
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
                        // __unset magic: properti tak terdefinisi
                        let (declared, has_unset) = {
                            let b = obj_rc.borrow();
                            let declared = self
                                .classes
                                .get(&b.class_name)
                                .map(|d| d.properties.iter().any(|p| p.name == *member))
                                .unwrap_or(false);
                            let has_unset = self
                                .find_method_in_hierarchy(&b.class_name, "__unset")
                                .is_some();
                            (declared, has_unset)
                        };
                        if !declared && has_unset {
                            self.call_instance_method(
                                Value::Object(obj_rc),
                                "__unset",
                                vec![Value::String(member.clone())],
                            )?;
                            return Ok(());
                        }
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

                let mut root_val = self.get_var(&root_name).unwrap_or(Value::Null);
                if matches!(root_val, Value::Null) && self.get_var(&root_name).is_err() {
                    return Ok(());
                }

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
                        // __set magic: properti tak terdefinisi
                        let (declared, has_set) = {
                            let b = obj_rc.borrow();
                            let declared = self
                                .classes
                                .get(&b.class_name)
                                .map(|d| d.properties.iter().any(|p| p.name == *member))
                                .unwrap_or(false);
                            let has_set = self
                                .find_method_in_hierarchy(&b.class_name, "__set")
                                .is_some();
                            (declared, has_set)
                        };
                        if !declared && has_set {
                            self.call_instance_method(
                                Value::Object(obj_rc),
                                "__set",
                                vec![Value::String(member.clone()), value],
                            )?;
                            return Ok(());
                        }
                        let borrowed = obj_rc.borrow();
                        // stdClass (hasil cast `(object)`) tidak terdaftar sebagai class —
                        // tulis properti tetap sah; aturan readonly/visibilitas hanya
                        // berlaku bila deklarasinya memang ada.
                        if let Some(def) = self.classes.get(&borrowed.class_name)
                            && let Some(pdecl) = def.properties.iter().find(|p| p.name == *member)
                        {
                            if pdecl.is_readonly || def.is_readonly {
                                // ponytail: izinkan inisialisasi pertama bila nilai masih null
                                // (promoted/readonly class); upgrade ke bitmap per-objek untuk
                                // semantik PHP persis (null-default tak boleh ditulis ulang).
                                let current = borrowed
                                    .properties
                                    .get(member)
                                    .cloned()
                                    .unwrap_or(Value::Null);
                                if !matches!(current, Value::Null) {
                                    return Err(format!(
                                        "[Runtime Error] Tidak dapat menginisialisasi properti readonly '{}::${}'",
                                        borrowed.class_name, member
                                    ));
                                }
                            }
                            self.check_visibility(&borrowed.class_name, &pdecl.visibility)?;
                        }
                        drop(borrowed);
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

                let root = current;
                match root {
                    Expr::Variable(name) => {
                        let mut root_val = self
                            .get_var(name)
                            .unwrap_or_else(|_| Value::Array(RadrArray::new()));

                        Self::write_nested_index(&mut root_val, &indices, value)?;
                        self.set_var(name, root_val);
                        Ok(())
                    }
                    Expr::MemberAccess { object, member } => {
                        let obj_val = self.eval_expr(object)?;
                        let Value::Object(obj_rc) = obj_val else {
                            return Err(
                                "[Runtime Error] Tidak bisa mengisi indeks pada tipe bukan object"
                                    .to_string(),
                            );
                        };
                        {
                            let b = obj_rc.borrow();
                            if let Some(def) = self.classes.get(&b.class_name)
                                && let Some(pdecl) = def.properties.iter().find(|p| p.name == *member)
                            {
                                self.check_visibility(&b.class_name, &pdecl.visibility)?;
                            }
                        }
                        let mut root_val = obj_rc
                            .borrow()
                            .properties
                            .get(member)
                            .cloned()
                            .unwrap_or_else(|| Value::Array(RadrArray::new()));
                        Self::write_nested_index(&mut root_val, &indices, value)?;
                        obj_rc.borrow_mut().properties.insert(member.clone(), root_val);
                        Ok(())
                    }
                    _ => Err("[Runtime Error] Target assignment array tidak valid".to_string()),
                }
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
            (Value::Bytes(a), Value::Bytes(b)) => a == b,
            (Value::String(a), Value::Bytes(b)) | (Value::Bytes(b), Value::String(a)) => a.as_bytes() == b.as_slice(),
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
            (Value::Null, Value::Bytes(b)) | (Value::Bytes(b), Value::Null) => b.is_empty(),
            (Value::Int(a), Value::Bytes(b)) | (Value::Bytes(b), Value::Int(a)) => {
                let s: String = b.iter().map(|x| *x as char).collect();
                s.parse::<i64>().map(|parsed| parsed == *a).unwrap_or(false)
            }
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
    fn resolve_call_args(&mut self, params: &[Param], args: &[Arg]) -> Result<Vec<Value>, String> {
        let mut out: Vec<Option<Value>> = vec![None; params.len()];
        let mut positional_idx = 0usize;
        let mut saw_named = false;
        for arg in args {
            if let Some(name) = &arg.name {
                saw_named = true;
                let mut found = None;
                for (i, p) in params.iter().enumerate() {
                    if &p.name == name {
                        found = Some(i);
                        break;
                    }
                }
                let Some(i) = found else {
                    return self.throw_runtime_error(&format!("Unknown named parameter ${}", name));
                };
                if out[i].is_some() {
                    return self.throw_runtime_error(&format!("Named parameter ${} overwrites previous argument", name));
                }
                out[i] = Some(self.eval_arg_value(arg)?);
            } else {
                if saw_named {
                    return self.throw_runtime_error("Cannot use positional argument after named argument");
                }
                // spread handled separately by caller for simple cases; here treat as positional
                if let Expr::Spread(inner) = &arg.value {
                    let val = self.eval_expr(inner)?;
                    match val {
                        Value::Array(arr) => {
                            for (_, v) in arr.entries {
                                if positional_idx >= out.len() {
                                    // extra args for variadic handled by caller
                                    out.push(Some(v));
                                } else {
                                    out[positional_idx] = Some(v);
                                }
                                positional_idx += 1;
                            }
                        }
                        other => {
                            if positional_idx >= out.len() { out.push(Some(other)); } else { out[positional_idx] = Some(other); }
                            positional_idx += 1;
                        }
                    }
                } else {
                    if positional_idx < out.len() {
                        out[positional_idx] = Some(self.eval_arg_value(arg)?);
                    } else {
                        out.push(Some(self.eval_arg_value(arg)?));
                    }
                    positional_idx += 1;
                }
            }
        }
        // fill defaults / missing-required validation
        let mut final_args: Vec<Value> = Vec::with_capacity(out.len());
        for (i, v) in out.into_iter().enumerate() {
            if let Some(val) = v { final_args.push(val); }
            else if let Some(p) = params.get(i) {
                if let Some(def) = &p.default { final_args.push(self.eval_expr(def)?); }
                else {
                    let msg = format!("Too few arguments: parameter '${}' is required", p.name);
                    let exc = self.make_exception("ArgumentCountError", &msg);
                    self.pending_exception = Some(exc);
                    return Err("__RADR_THROW__".to_string());
                }
            } else {
                final_args.push(Value::Null);
            }
        }
        Ok(final_args)
    }

    fn throw_runtime_error<T>(&mut self, msg: &str) -> Result<T, String> {
        let exc = self.make_exception("Error", msg);
        self.pending_exception = Some(exc);
        Err("__RADR_THROW__".to_string())
    }

    fn make_exception(&mut self, class: &str, message: &str) -> Value {
        if !self.classes.contains_key(class) {
            self.try_autoload(class).ok();
        }
        if self.classes.contains_key(class)
            && let Ok(v) = self.instantiate_class(class, vec![Value::String(message.to_string())]) {
                return v;
            }
        // fallback to Exception
        if let Ok(v) = self.instantiate_class("Exception", vec![Value::String(message.to_string())]) {
            return v;
        }
        let mut props = HashMap::new();
        props.insert("message".to_string(), Value::String(message.to_string()));
        props.insert("code".to_string(), Value::Int(0));
        Value::Object(Rc::new(RefCell::new(RadrObject { class_name: class.to_string(), properties: props })))
    }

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
            self.validate_param_type(p, &val)?;
            scope.insert(p.name.clone(), val);
            idx += 1;
        }
        Ok(())
    }

    /// Validasi tipe argumen terhadap TypeHint (mode coercive default).
    fn validate_param_type(&self, p: &Param, val: &Value) -> Result<(), String> {
        let Some(hint) = &p.type_hint else { return Ok(()) };
        if matches!(hint, TypeHint::Mixed) { return Ok(()); }
        if matches!(val, Value::Null) && matches!(hint, TypeHint::Nullable(_)) { return Ok(()); }
        let ok = match hint {
            TypeHint::Int => matches!(val, Value::Int(_)),
            TypeHint::Float => {
                if self.strict_types {
                    matches!(val, Value::Float(_))
                } else {
                    matches!(val, Value::Int(_) | Value::Float(_))
                }
            }
            TypeHint::String => matches!(val, Value::String(_)),
            TypeHint::Bool => matches!(val, Value::Bool(_)),
            TypeHint::Array => matches!(val, Value::Array(_)),
            TypeHint::Object => matches!(val, Value::Object(_)),
            TypeHint::Callable => matches!(val, Value::UserFunction{..} | Value::Closure{..} | Value::ArrowFn{..} | Value::String(_)),
            TypeHint::Void => false,
            TypeHint::Never => false,
            TypeHint::Self_ => false,
            TypeHint::Static => false,
            TypeHint::Class(c) => match val {
                Value::Object(o) => o.borrow().class_name == *c,
                _ => false,
            },
            TypeHint::Nullable(inner) => match val {
                Value::Null => true,
                _ => self.validate_param_type_ok(inner, val).is_ok(),
            },
            TypeHint::Union(parts) => parts.iter().any(|pt| self.validate_param_type_ok(pt, val).is_ok()),
            TypeHint::Mixed => true,
        };
        if ok { Ok(()) } else {
            Err(format!(
                "[Runtime Error] Argumen '{}' harus bertipe {}, ditemukan {}",
                p.name, Self::hint_to_radr_string(hint), Self::val_type_name(val)
            ))
        }
    }

    fn validate_param_type_ok(&self, hint: &TypeHint, val: &Value) -> Result<(), String> {
        let ok = match hint {
            TypeHint::Int => matches!(val, Value::Int(_)),
            TypeHint::Float => {
                if self.strict_types {
                    matches!(val, Value::Float(_))
                } else {
                    matches!(val, Value::Int(_) | Value::Float(_))
                }
            }
            TypeHint::String => matches!(val, Value::String(_)),
            TypeHint::Bool => matches!(val, Value::Bool(_)),
            TypeHint::Array => matches!(val, Value::Array(_)),
            TypeHint::Object => matches!(val, Value::Object(_)),
            TypeHint::Callable => matches!(val, Value::UserFunction{..} | Value::Closure{..} | Value::ArrowFn{..} | Value::String(_)),
            TypeHint::Void | TypeHint::Never | TypeHint::Self_ | TypeHint::Static => false,
            TypeHint::Class(c) => match val {
                Value::Object(o) => o.borrow().class_name == *c,
                _ => false,
            },
            TypeHint::Nullable(_) => false,
            TypeHint::Union(parts) => parts.iter().any(|pt| self.validate_param_type_ok(pt, val).is_ok()),
            TypeHint::Mixed => true,
        };
        if ok { Ok(()) } else { Err("type mismatch".to_string()) }
    }

    fn validate_return_type(&self, method_name: &str, return_type: &TypeHint, val: &Value) -> Result<(), String> {
        if matches!(return_type, TypeHint::Mixed) { return Ok(()); }
        if matches!(val, Value::Null) && matches!(return_type, TypeHint::Nullable(_)) { return Ok(()); }
        let ok = match return_type {
            TypeHint::Int => matches!(val, Value::Int(_)),
            TypeHint::Float => {
                if self.strict_types {
                    matches!(val, Value::Float(_))
                } else {
                    matches!(val, Value::Int(_) | Value::Float(_))
                }
            }
            TypeHint::String => matches!(val, Value::String(_)),
            TypeHint::Bool => matches!(val, Value::Bool(_)),
            TypeHint::Array => matches!(val, Value::Array(_)),
            TypeHint::Object => matches!(val, Value::Object(_)),
            TypeHint::Callable => matches!(val, Value::UserFunction{..} | Value::Closure{..} | Value::ArrowFn{..} | Value::String(_)),
            TypeHint::Void => matches!(val, Value::Null),
            TypeHint::Never => false,
            TypeHint::Self_ | TypeHint::Static => false,
            TypeHint::Class(c) => match val {
                Value::Object(o) => o.borrow().class_name == *c,
                _ => false,
            },
            TypeHint::Nullable(inner) => match val {
                Value::Null => true,
                _ => self.validate_param_type_ok(inner, val).is_ok(),
            },
            TypeHint::Union(parts) => parts.iter().any(|pt| self.validate_param_type_ok(pt, val).is_ok()),
            TypeHint::Mixed => true,
        };
        if ok { Ok(()) } else {
            Err(format!(
                "[Runtime Error] Method '{}()' harus mengembalikan {}, ditemukan {}",
                method_name, Self::hint_to_radr_string(return_type), Self::val_type_name(val)
            ))
        }
    }

    fn hint_to_radr_string(h: &TypeHint) -> String {
        match h {
            TypeHint::Int => "int".to_string(),
            TypeHint::Float => "float".to_string(),
            TypeHint::String => "string".to_string(),
            TypeHint::Bool => "bool".to_string(),
            TypeHint::Array => "array".to_string(),
            TypeHint::Object => "object".to_string(),
            TypeHint::Callable => "callable".to_string(),
            TypeHint::Mixed => "mixed".to_string(),
            TypeHint::Void => "void".to_string(),
            TypeHint::Never => "never".to_string(),
            TypeHint::Self_ => "self".to_string(),
            TypeHint::Static => "static".to_string(),
            TypeHint::Class(c) => c.clone(),
            TypeHint::Nullable(inner) => format!("?{}", Self::hint_to_radr_string(inner)),
            TypeHint::Union(parts) => {
                let v: Vec<String> = parts.iter().map(Self::hint_to_radr_string).collect();
                v.join("|")
            }
        }
    }

    /// Konversi nilai ke string; objek dengan `__toString` memanggil method itu.
    fn value_to_string(&mut self, val: &Value) -> Result<String, String> {
        if let Value::Object(obj_rc) = val {
            let class_name = obj_rc.borrow().class_name.clone();
            if self.find_method_in_hierarchy(&class_name, "__toString").is_some() {
                let res = self.call_instance_method(val.clone(), "__toString", Vec::new())?;
                return Ok(res.to_radr_string());
            }
        }
        Ok(val.to_radr_string())
    }

    fn val_type_name(v: &Value) -> String {
        match v {
            Value::Int(_) => "int".to_string(),
            Value::Float(_) => "float".to_string(),
            Value::String(_) | Value::Bytes(_) => "string".to_string(),
            Value::Bool(_) => "bool".to_string(),
            Value::Null => "null".to_string(),
            Value::Array(_) => "array".to_string(),
            Value::Object(_) => "object".to_string(),
            Value::UserFunction{..} => "function".to_string(),
            Value::Closure{..} => "closure".to_string(),
            Value::ArrowFn{..} => "arrow function".to_string(),
            Value::EnumCase(_) => "enum".to_string(),
            Value::DbConn(_) => "resource".to_string(),
        }
    }

    fn call_user_callable(&mut self, func_val: Value, args: Vec<Value>) -> Result<Value, String> {
        match func_val {
            Value::UserFunction { params, body, return_type } => {
                let mut local_scope = HashMap::new();
                self.bind_params(&params, &args, &mut local_scope)?;
                self.scopes.push(local_scope);
                self.global_bindings.push(HashSet::new());
                let exec_res = self.execute_block(&body);
                self.global_bindings.pop();
                self.scopes.pop();

                match exec_res? {
                    ControlFlow::Return(v) => {
                        if let Some(rt) = &return_type {
                            self.validate_return_type("function", rt, &v)?;
                        }
                        Ok(v)
                    }
                    ControlFlow::None => Ok(Value::Null),
                    ControlFlow::Exit => Err("__RADR_EXIT__".to_string()),
                    ControlFlow::Throw(err_val) => {
                        self.pending_exception = Some(err_val);
                        Err("__RADR_THROW__".to_string())
                    }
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
                    ControlFlow::Throw(err_val) => {
                        self.pending_exception = Some(err_val);
                        Err("__RADR_THROW__".to_string())
                    }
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

