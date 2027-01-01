use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use crate::ast::{Expr, Param, Stmt, TypeHint};
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArrayKey {
    Int(i64),
    Str(String),
}

/// PHP cast semantics: leading numeric portion of a string, else `None`.
fn numeric_prefix(s: &str) -> Option<f64> {
    let t = s.trim_start();
    let mut end = t.len();
    let mut seen_digit = false;
    for (i, c) in t.char_indices() {
        match c {
            '+' | '-' if !seen_digit && i == 0 => {}
            '0'..='9' => seen_digit = true,
            '.' | 'e' | 'E' if seen_digit => {}
            _ => {
                end = i;
                break;
            }
        }
    }
    if !seen_digit {
        return None;
    }
    t[..end].parse::<f64>().ok()
}

#[derive(Debug, Clone, PartialEq)]
pub struct RadrObject {
    pub class_name: String,
    pub properties: HashMap<String, Value>,
}

impl fmt::Display for ArrayKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ArrayKey::Int(i) => write!(f, "{}", i),
            ArrayKey::Str(s) => write!(f, "{}", s),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RadrArray {
    pub entries: Vec<(ArrayKey, Value)>,
    pub next_index: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RadrEnumCase {
    pub enum_name: String,
    pub case_name: String,
    pub backed_value: Option<Box<Value>>,
}

impl RadrArray {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            next_index: 0,
        }
    }

    pub fn push(&mut self, value: Value) {
        let key = ArrayKey::Int(self.next_index);
        self.next_index += 1;
        self.entries.push((key, value));
    }

    pub fn set(&mut self, key: ArrayKey, value: Value) {
        if let ArrayKey::Int(i) = key
            && i >= self.next_index
        {
            self.next_index = i + 1;
        }
        if let Some((_, existing_val)) = self.entries.iter_mut().find(|(k, _)| k == &key) {
            *existing_val = value;
        } else {
            self.entries.push((key, value));
        }
    }

    pub fn get(&self, key: &ArrayKey) -> Option<&Value> {
        self.entries
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Int(i64),
    Float(f64),
    String(String),
    /// Binary-safe byte string (e.g. random_bytes). Distinct from UTF-8 text.
    Bytes(Vec<u8>),
    Bool(bool),
    Null,
    Array(RadrArray),
    DbConn(i64),
    UserFunction {
        params: Vec<Param>,
        body: Vec<Stmt>,
        return_type: Option<TypeHint>,
    },
    Closure {
        params: Vec<Param>,
        captured: Vec<(String, Value)>,
        body: Vec<Stmt>,
    },
    ArrowFn {
        params: Vec<Param>,
        body: Box<Expr>,
    },
    Object(Rc<RefCell<RadrObject>>),
    EnumCase(RadrEnumCase),
}

impl Value {
    /// Konversi nilai ke string untuk `echo` dan operator `.` (concatenation) ala PHP
    pub fn to_radr_string(&self) -> String {
        match self {
            Value::Int(i) => i.to_string(),
            Value::Float(f) => f.to_string(),
            Value::String(s) => s.clone(),
            Value::Bytes(b) => b.iter().map(|x| *x as char).collect(),
            Value::Bool(true) => "1".to_string(),
            Value::Bool(false) => "".to_string(),
            Value::Null => "".to_string(),
            Value::Array(_) => "Array".to_string(),
            Value::UserFunction { .. } | Value::ArrowFn { .. } | Value::Closure { .. } => {
                "Closure".to_string()
            }
            Value::DbConn(id) => format!("Resource(SQLite#{})", id),
            Value::Object(obj) => format!("Object({})", obj.borrow().class_name),
            Value::EnumCase(ec) => format!("{}::{}", ec.enum_name, ec.case_name),
        }
    }

    /// Evaluasi kebenaran (truthiness) ala PHP
    pub fn is_truthy(&self) -> bool {
        match self {
            Value::Bool(b) => *b,
            Value::Int(i) => *i != 0,
            Value::Float(f) => *f != 0.0,
            Value::String(s) => !s.is_empty() && s != "0",
            Value::Bytes(b) => !b.is_empty() && b.as_slice() != b"0",
            Value::Null => false,
            Value::Array(arr) => !arr.entries.is_empty(),
            Value::UserFunction { .. } | Value::ArrowFn { .. } | Value::Closure { .. } => true,
            Value::DbConn(_) => true,
            Value::Object(_) => true,
            Value::EnumCase(_) => true,
        }
    }

    pub fn to_array_key(&self) -> Result<ArrayKey, String> {
        match self {
            Value::Int(i) => Ok(ArrayKey::Int(*i)),
            Value::Float(f) => Ok(ArrayKey::Int(*f as i64)),
            Value::String(s) => {
                if let Ok(parsed_int) = s.parse::<i64>() {
                    Ok(ArrayKey::Int(parsed_int))
                } else {
                    Ok(ArrayKey::Str(s.clone()))
                }
            }
            Value::Bytes(b) => {
                let s: String = b.iter().map(|x| *x as char).collect();
                if let Ok(parsed_int) = s.parse::<i64>() {
                    Ok(ArrayKey::Int(parsed_int))
                } else {
                    Ok(ArrayKey::Str(s))
                }
            }
            Value::Bool(true) => Ok(ArrayKey::Int(1)),
            Value::Bool(false) => Ok(ArrayKey::Int(0)),
            Value::Null => Ok(ArrayKey::Str(String::new())),
            _ => Err("Tipe data tidak valid sebagai key array".to_string()),
        }
    }

    pub fn to_int(&self) -> Result<i64, String> {
        match self {
            Value::Int(i) => Ok(*i),
            Value::Float(f) => Ok(*f as i64),
            Value::String(s) => Ok(numeric_prefix(s).map_or(0, |n| n as i64)),
            Value::Bytes(b) => {
                let s: String = b.iter().map(|x| *x as char).collect();
                Ok(numeric_prefix(&s).map_or(0, |n| n as i64))
            }
            Value::Bool(true) => Ok(1),
            Value::Bool(false) => Ok(0),
            Value::Null => Ok(0),
            _ => Err("[Runtime Error] Tipe tidak bisa dikonversi ke int".to_string()),
        }
    }

    pub fn to_float(&self) -> Result<f64, String> {
        match self {
            Value::Int(i) => Ok(*i as f64),
            Value::Float(f) => Ok(*f),
            Value::String(s) => Ok(numeric_prefix(s).unwrap_or(0.0)),
            Value::Bytes(b) => {
                let s: String = b.iter().map(|x| *x as char).collect();
                Ok(numeric_prefix(&s).unwrap_or(0.0))
            }
            Value::Bool(true) => Ok(1.0),
            Value::Bool(false) => Ok(0.0),
            Value::Null => Ok(0.0),
            _ => Err("[Runtime Error] Tipe tidak bisa dikonversi ke float".to_string()),
        }
    }
}