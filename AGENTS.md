# AI Instructions for `radr`

These instructions apply to the whole repository. Follow repository-level `AGENTS.md` and applicable project instructions; higher-level instructions take precedence.

Goal: build `radr` across different AI models with zero context drift, zero hallucinated APIs, and minimal token burn.

## Required context

- Read `docs/INSTRUCTIONS.md`, `docs/SUPPORTED_FEATURES.md`, and `docs/ROADMAP.md` before starting work.
- Read actual struct definitions (`RadrArray`, `Interpreter`, etc.) before using them; never invent methods.
- Inspect existing tests and relevant source files before proposing changes.

## Workflow

- **Communication style (mandatory):** Caveman terse English. Drop filler words. State exact file path, line/function target, and Rust code block directly. Max 2-3 short lines explanation per change.
- **Pipeline order:** Every new syntax feature MUST follow `src/lexer.rs` (Token) -> `src/ast.rs` (AST Node) -> `src/parser.rs` (Parse Rule) -> `src/interpreter.rs` (Eval/Exec).
- **Builtin functions:** Value-args functions go in `Interpreter::call_builtin(&mut self, name: &str, args: &[Value])`. Reference-mutating functions (e.g., `array_push`, `array_pop`, `array_shift`, `sort`) MUST be intercepted in `Interpreter::eval_call` before `args` are evaluated by value, so the target variable in `self.scopes` mutates in place.
- **Path resolution:** File I/O functions (`file_exists`, `readfile`, `file_get_contents`, `mkdir`, etc.) MUST resolve relative paths via `self.resolve_relative_path(&path)` (relative to `self.current_file` parent first, fallback to CWD).
- **Error format:** Always prefix errors consistently: `[Lexer Error] Baris X: ...`, `[Parser Error] Baris X: ...`, `[Runtime Error] ...`, `[Fatal Error] ...`, `[DB Error] ...`.
- **Handoff protocol:** When finishing a task or phase: (1) run `cargo check` -> confirm `0 errors, 0 warnings`; (2) update `docs/SUPPORTED_FEATURES.md` (move completed items from roadmap to supported features); (3) output a 3-bullet status summary: `[Done]`, `[Modified Files]`, `[Next Step]`.

## Safety and validation

- **Allowed:** Modify `src/*.rs`, `Cargo.toml`, `settings.json`, `*.md`.
- **Forbidden:**
  - Do NOT add heavy async runtimes (`tokio`, `actix`, `axum`). Keep `std::net` + `std::thread` lightweight.
  - Do NOT split frontend into Node/npm build steps. Desktop GUI uses pure HTML/CSS/JS served by built-in `radr` HTTP server.
  - Do NOT break existing `.radr` syntax (`<?radr ... ?>`) or existing `db_*`, `json_*`, `tao`/`wry` IPC contracts.
  - Do NOT invent methods on `RadrArray` or `Interpreter`. Read actual struct definitions first.
- Zero compiler warnings allowed. Prefix unused struct fields with `_`.
- Preserve PHP dynamic semantics (numeric string coercion in comparisons, `isset`/`empty` must not error on undefined vars/keys).
- Desktop WebView2 drop rule: NEVER drop `Window` before `WebView`. Always `.take()` `webview_opt` before `window_opt` on exit.
- Always verify edits with `cargo check` before finishing.
