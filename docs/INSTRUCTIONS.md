# INSTRUCTIONS.md — Radr Project Rules & Patterns

## Project Context
`radr` is a Rust-built PHP 8.1+ flavored runtime distributed as a single binary (`radr.exe`). It supports `cli`, `serve` (HTTP server), and `desktop` (`tao` + `wry` native WebView) modes. Configuration comes from `settings.json` in the current working directory or beside `radr.exe`, and can be overridden by CLI flags.

### Source Map
- `src/main.rs`: CLI parser and mode router.
- `src/config.rs`: `RadrConfig`, `ServerConfig`, `DesktopConfig` (`serde` JSON).
- `src/lexer.rs`: HTML-first tokenizer; code blocks use `<?radr ... ?>`.
- `src/ast.rs`: AST definitions (`Stmt`, `Expr`, `Literal`, `BinaryOp`, `UnaryOp`).
- `src/parser.rs`: Recursive-descent parser with precedence climbing.
- `src/value.rs`: Runtime `Value`, `RadrArray` (`entries`, `next_index`), `RadrObject`, `RadrEnumCase`.
- `src/interpreter.rs`: Tree-walk evaluator, scopes, OOP engine, SQLite (`rusqlite`), standard library (`call_builtin`).
- `src/server.rs`: Blocking `TcpListener` HTTP server and superglobals (`$_GET`, `$_POST`, `$_SERVER`).
- `src/desktop.rs`: `tao` event loop, `wry` WebView, background HTTP server, JS IPC.

### Runtime Data Structures
- `Value::Array(RadrArray)` is not `Rc<RefCell<...>>`; access `arr.entries` directly. Never use `arr.items` or `arr.borrow()`.
- `Value::Object(Rc<RefCell<RadrObject>>)` uses `.borrow()` / `.borrow_mut()`. Fields: `class_name`, `properties`.
- `Value::ArrowFn { params, body }` has no `captured` field.
- `ControlFlow` variants: `None`, `Return(Value)`, `Throw(Value)`, `Exit`; handle all four in matches.

## VS Code Language Mode
Register the Radr language mode by running this PowerShell command from the project root:

```powershell
Copy-Item -Path .\.vscode-radr -Destination "$env:USERPROFILE\.vscode\extensions\radr-language-0.1.0" -Recurse -Force
```

Associate `.radr` files with the Radr language mode in `.vscode/settings.json`:

```json
"files.associations": {
    "*.radr": "Radr"
}
```

## 1. Adding New Operators / Statements
Follow exact 4-step pipeline:
1. **`src/lexer.rs`:** Add variant to `TokenKind`. Match symbol in `read_code_token()` or keyword in `read_identifier_or_keyword()`. Check multi-char tokens longest-first (e.g., `===` before `==` before `=`, `??=` before `??`, `<=>` before `<=` before `<`).
2. **`src/ast.rs`:** Add variant to `Expr` or `Stmt`. Keep `#[derive(Debug, Clone, PartialEq)]`.
3. **`src/parser.rs`:** Insert at exact PHP precedence level:
   - Lowest -> Highest: `assignment` (`=`, `+=`, `??=`) -> `ternary` (`?:`) -> `null_coalesce` (`??`) -> `or` (`||`) -> `and` (`&&`) -> `equality` (`==`, `===`, `!=`, `!==`, `<=>`) -> `comparison` (`<`, `>`, `<=`, `>=`, `instanceof`) -> `term` (`+`, `-`, `.`) -> `factor` (`*`, `/`, `%`) -> `power` (`**`, right-associative) -> `unary` (`!`, `-`, `@`, `++`, `--`, `(cast)`) -> `postfix` (`[]`, `->`, `::`, `()`, `++`, `--`) -> `primary`.
4. **`src/interpreter.rs`:** Handle new `Stmt` in `execute_stmt()` (always propagate `ControlFlow::Return`, `ControlFlow::Throw`, `ControlFlow::Exit`, and `"__RADR_THROW__"`). Handle new `Expr` in `eval_expr()`.

## 2. Scope & Variable Rules
- `self.scopes` is `Vec<HashMap<String, Value>>`. Index `0` = global scope. `self.scopes.last()` = active local scope.
- Inside functions/methods, variables default to local scope unless declared with `global $var;` (which syncs with `self.scopes[0]`).
- Safe lookups (`isset`, `empty`, `??`) MUST use `eval_safe_lookup()` so missing variables or missing array keys return `None` / `Value::Null` instead of `Err("[Runtime Error] Variabel belum didefinisikan")`.

## 3. Array Mutation Pattern (In-Place)
`Value::Array(RadrArray)` is cloned on `get_var()`. For mutating stdlib (`array_push($a, $v)`, `array_pop($a)`, `array_shift($a)`, `sort($a)`):
```rust
// Intercept in eval_call() before evaluating args by value:
if let Some(Expr::Variable(var_name)) = arg_exprs.first() {
    let mut val = self.get_var(var_name)?;
    if let Value::Array(ref mut arr) = val {
        // mutate arr.entries here
        self.set_var(var_name, val);
    }
}
```

## 4. OOP & Visibility Rules (Phase 3 Standard)
- Store visibility (`Visibility::Public | Protected | Private`) and `owner_class: String` on `PropertyDecl` and `MethodDecl`.
- Check `self.class_stack.last()`:
  - `Public`: allow anywhere.
  - `Private`: allow ONLY if `current_class == owner_class`.
  - `Protected`: allow if `current_class` is `owner_class`, subclass of `owner_class`, or ancestor of `owner_class`.
- Check `is_abstract` before `instantiate_class()` -> return `Err("[Fatal Error] Cannot instantiate abstract class ...")`.
- Check `is_final` on class during `extends` and on method during child method override -> return `Err("[Fatal Error] Cannot override final ...")`.

## 5. Type Validation Pattern (Phase 3 Standard)
- Represent parsed types as `TypeHint`: `Int`, `Float`, `String`, `Bool`, `Array`, `Object`, `Callable`, `Mixed`, `Void`, `Never`, `Class(String)`, `Nullable(Box<TypeHint>)`, `Union(Vec<TypeHint>)`.
- Validate arguments on function/method entry and return value on `ControlFlow::Return(val)`.
- Coercive mode (default): allow numeric `String` <-> `Int`/`Float`, `Int` -> `Float`, scalar -> `String`. Strict mode (`declare(strict_types=1)`): require exact `Value` variant match (except `Int` -> `Float` widening).

## 6. Namespace & Autoload Pattern (Phase 4 Standard)
- Track `current_namespace: Option<String>` and `use_aliases: HashMap<String, String>` per file (save/restore across `include`/`require`).
- Normalize names: strip leading `\`. If not starting with `\`, check `use_aliases` first, else prepend `current_namespace`.
- On missing class in `new`, `extends`, `implements`, or `::`, iterate `self.autoloaders` (`Vec<Value>`) and call `self.invoke_callable(loader, vec![Value::String(fqn)])` before failing with `[Fatal Error] Class not found`.

## 7. Build & Verification Checklist
- Run `cargo check` after every file batch.
- Keep `Cargo.toml` lean. Only add crates when required (`regex`, `url` allowed for Phase 2).
- Test new features with minimal `.radr` script in `public/` before moving to next phase.