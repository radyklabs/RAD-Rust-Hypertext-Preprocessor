# Changelog

All notable changes to `rshp` are documented in this file.

Format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versioning follows [Semantic Versioning](https://semver.org/).

## [Unreleased]

> Target release: **0.3.0** (MINOR, not tagged). Evaluation: backward-compatible Phase 5A language additions (nullsafe `?->`, throw expression, heredoc/nowdoc, named arguments, first-class callable syntax, attributes accepted) + throw-propagation bugfix + Phase 5B stdlib core (scalar conversion/introspection, string/array/regex/json/ini helpers, filter_var minimal, real json_last_error state); no breaking API/CLI/config changes. Promote this section to `0.3.0 - YYYY-MM-DD` only on explicit release command.

### Added

#### Language (Phase 5A, core)
- Nullsafe operator `?->` for property/method access (short-circuits to `null` when left side is `null`).
- `throw` as expression (`Expr::Throw`) — usable in `??`/`?:`/`match` arms and other expression positions.
- Heredoc/nowdoc strings (`<<<LABEL` / `<<<'LABEL'`), with interpolation for heredoc and literal body for nowdoc.
- Named arguments for user-defined functions, methods, static methods, and constructors (`name: value`, reorder/skip defaults).
- First-class callable syntax `fn(...)` / `$obj->m(...)` / `Class::m(...)` (PHP 8.1).
- PHP 8 attributes `#[Attr]` / `#[Attr(args)]` accepted on declarations/params/members (parsed and ignored; not stored/reflected at runtime).

#### Standard library (Phase 5B, core)
- Scalar conversion/introspection: `intval()`, `floatval()`/`doubleval()`, `strval()`, `boolval()`, `gettype()`.
- String: `ucfirst()`, `lcfirst()`, `ucwords()`, `strrev()`, `str_split()`, `str_shuffle()`, `chunk_split()`, `wordwrap()`.
- Array: `array_key_first()`, `array_key_last()`, `range()`, `array_walk()`, `array_replace()` (`usort` existed pre-5B).
- Regex: `preg_quote()`, `preg_last_error()`.
- JSON: `json_last_error()`, `json_last_error_msg()` now track real decode/encode/validate error state.
- Validation: `filter_var()` minimal (VALIDATE_INT/EMAIL/URL/BOOLEAN, SANITIZE_NUMBER_INT/EMAIL, default pass-through).
- Misc: `parse_ini_string()`.

#### Web runtime (Phase 5C, in progress)
- Cookie header parsed into `$_COOKIE`.
- Request headers exposed as `$_SERVER['HTTP_*']`.
- Request body size limit (8MB) -> `413 Payload Too Large`.
- `multipart/form-data` parsing -> `$_POST` + `$_FILES` (tmp upload file); added `is_uploaded_file()` / `move_uploaded_file()`.
- File-backed session persistence (`/tmp/rshp_sessions/<id>.json`) keyed by `RSHPSESSID` cookie; session saved on request end when started.
- `session_regenerate_id()` builtin (rotate session id; optional `delete_old=true` drops old data; server rotates cookie and removes old session file).
- HTTP hardening (minimal): read timeout, method allowlist + `OPTIONS`/`405`, URI length limit (`414`), explicit `Connection: close`, status-text map fixed (no unknown->200).
- Static file serving: `ETag` (weak) + `If-None-Match` / `If-Modified-Since` -> `304 Not Modified`; `Cache-Control: no-cache`.
- Request access logging with latency (`[status] METHOD URI 12.3ms`), optional JSON lines via `RSHP_ACCESS_LOG=json`.
- New CLI: `rshp init [folder]` scaffolds `settings.json`, `public/`, `public/index.rshp`.
- `HEAD` handled without response body (script/static/error responses).
- Accept-aware error bodies: `Accept: application/json` -> JSON error envelope; otherwise HTML.
- Header limits: max 100 headers / 64KB total -> `431 Request Header Fields Too Large`.
- Session dir configurable via `RSHP_SESSION_DIR` (default temp dir).
- README: desktop packaging/platform notes (macOS/Windows/Linux) + session dir note.
- `$_SERVER` now also exposes `SCRIPT_NAME`/`PHP_SELF`, `QUERY_STRING`, `CONTENT_LENGTH`, `REMOTE_ADDR`, `SERVER_PORT`, `SERVER_PROTOCOL`, `DOCUMENT_ROOT`.
- `application/json` request bodies (object root) are parsed into `$_POST` (minimal JSON-body support).

### Deferred (5B)
- `JSON_*` flags/bitmask constants (needs cross-API flag plumbing).
- `DateTimeImmutable` class (large object model; prefer procedural `date_*` additions when needed).
- Full `filter_var` flag/option matrices; `mb_*`/intl.

### Fixed
- Throw inside user-defined functions now propagates as catchable exception (`__RADR_THROW__`) instead of being stringified as uncaught.
- UTF-8 string literals/interpolated strings no longer double-encode multibyte chars (parser char-iteration fix).
- `Throwable`/`Error`/`TypeError`/`ArgumentCountError` base hierarchy added; `catch (Throwable ...)` now matches exceptions.
- Missing required named/positional arguments now throw catchable `ArgumentCountError`; named-arg misuse throws catchable `Error`.
- `session_destroy()` now deletes persisted session file, clears session cookie, and resets `$_SESSION`; session IDs generated with crypto RNG and cookie IDs validated.
- `session_regenerate_id()` rotates the session id, migrates session data (default) or drops it (`delete_old=true`), and the server removes the old session file and re-issues the `RSHPSESSID` cookie.
- `range()` supports single-char ranges and rejects step=0.
- `array_walk()` passes key and optional userdata to callback.
- `intval()` parses leading numeric prefix (PHP-like) and accepts base arg.
- `chunk_split("")` returns empty string (PHP parity).
- `FILTER_*` common constants registered for `filter_var()`.
- `setcookie()` supports basic options (expires/max-age, path, domain, secure, httponly, samesite).
- `preg_last_error()` tracks invalid-pattern errors (minimal state).
- `is_uploaded_file()`/`move_uploaded_file()` validate upload temp-file path (name prefix + temp dir + regular file), not just substring match.
- Early HTTP rejects (405/414/OPTIONS/431/413/403) are access-logged; multipart temp upload filenames are unique to avoid collisions.
- `$_REQUEST` now includes cookie values (minimal GPC merge).
- Query/multipart field parsing supports `name[]` and `name[key]` (one-level) array fields; multipart parser enforces a max part count.
- `json_encode()` returns `false` and sets `json_last_error()` on encode failure (instead of fatal).
- `parse_ini_string()` strips inline comments and supports `key[]` array entries (minimal).
- `random_bytes()` returns binary-safe bytes from OS CSPRNG (`getrandom`); `strlen`/`bin2hex`/`base64_*`/hash builtins handle byte strings.
- Global `[]` indexed assignment uses global-bound scope correctly (array append in global-bound function context).
- `${__LINE__}`/`${__FILE__}`/other magic constants no longer mis-prefixed in string interpolation preprocessing.
- Closure/arrow function dynamic calls support named arguments (resolved by parameter signature).
- Nullsafe chain propagation: after `?->` short-circuits to null, subsequent `->` access also stays null-safe in the same chain.
- HTTP request/header line reads are capped (16KB request line, 8KB header line) to avoid unbounded memory growth before limit checks.

## [0.2.0] - 2026-12-31

### Added

#### Namespaces, imports, autoloading (Phase 4, core)
- `namespace Name;` statement form and `namespace Name { ... }` / `namespace { ... }` brace forms.
- Fully-qualified names (`\A\B`) in declarations, `new`, `extends`/`implements`, `instanceof`, `catch`, static access.
- `use A\B\C;` with alias, group `use A\B\{C, D as E};`, `use function`/`use const` + aliases.
- Namespace/use state saved/restored across `include`/`require`; function/const name resolution (ns-qualified preferred, unqualified fallback).
- Magic constants: `__NAMESPACE__`, `__CLASS__`, `__FILE__`, `__DIR__`, `__FUNCTION__`, `__METHOD__`, `__LINE__` (parse-time line literal).
- `spl_autoload_register()` (callable or default file-based PSR-4-ish `Ns\Class` -> `Ns/Class.rshp`) + autoload hook on missing class/`class_exists()`.

#### Desktop
- macOS: Command+Q closes the desktop window.

### Known limitations (Phase 4)
- Unqualified function fallback prefers ns-then-global (no per-call global fallback retry on miss inside ns body).
- `__LINE__` is a parse-time literal (not runtime-evaluated span).
- Autoloader error-handling parity is minimal; multi-namespace-block edge cases not exhaustively tested.

## [0.1.0] - 2026-12-31

First tagged release of `rshp`. This entry covers the entire project history to date.

### Added

#### Language (Phase 1)
- Operators: `@`, `??`, `??=`, ternary + elvis (`? :`, `?:`), `<=>`, `**`, compound assign (`+=`, `-=`, `*=`, `/=`, `%=`, `.=`), `++`/`--`, `instanceof`, explicit casts `(int)`, `(float)`, `(string)`, `(bool)`, `(array)`, `(object)`.
- Statements and control flow: `for`, `do`/`while`, `switch` with fallthrough and free-position `default`, `break n`, `continue n`, `unset`, `const`/`define()`/class constants, `global`.
- Functions: default parameters, variadic `(...$args)`, call-time spread `f(...$arr)`, closures with `use`, arrow functions, array destructuring, variable function calls, string interpolation.
- File inclusion: `include`, `include_once`, `require`, `require_once`.

#### Standard library (Phase 2) — 165 builtins
- String and formatting: search/slice, replace/clean, `sprintf()`/`printf()`, `number_format()`, `parse_str()`, `http_build_query()`.
- Regex (PCRE via `regex`): `preg_match()`, `preg_match_all()`, `preg_replace()`, `preg_split()`.
- Arrays: in-place mutation (`array_push`/`pop`/`shift`/`unshift`), merge/slice/chunk/column/unique/diff/intersect, search, `sort`/`rsort`/`asort`/`ksort`/`usort`, `array_reduce`, `extract()`, `compact()`.
- Math: `abs`, `ceil`, `floor`, `round`, `min`, `max`, `rand`, `mt_rand`, `random_int`, `pow`, `sqrt`.
- Hash and encoding: `md5`, `sha1`, `sha256`, `sha512`, `hash`, `password_hash`/`password_verify`, `base64_*`, `urlencode`/`urldecode`, `bin2hex`, `uniqid`, `random_bytes`.
- Date and time, filesystem and path, URL/environment/debug, sessions and superglobals (`$_SESSION`, `$_COOKIE`, `$_FILES`, `$_ENV`, `$_REQUEST`, `setcookie()`).
- SQLite via `rusqlite`: `db_connect()`, `db_exec()`, `db_query()`, `db_last_insert_id()`.

#### OOP, type system and magic methods (Phase 3)
- Visibility enforcement for properties and methods (`public`, `protected`, `private`).
- `abstract class` / `abstract function`, `final class` / `final method`, `readonly` property, `readonly class`.
- Type hints and return types: scalar, `object`, `callable`, `mixed`, `void`, `never`, `self`, `static`; nullable (`?T`) and union (`A|B`) types.
- `declare(strict_types=1)` for exact type matching.
- Constructor property promotion, including promoted `readonly` properties.
- Anonymous classes: `new class extends Parent { ... }`.
- Late Static Binding: `static::` and `get_called_class()`.
- Magic methods: `__toString`, `__get`, `__set`, `__isset`, `__unset`, `__call`, `__callStatic`, `__invoke`, `__clone`, plus the `clone` operator.

#### Runtime and tooling
- Integrated blocking HTTP server (`rshp serve`) with static assets, routing, superglobals, and persistent sessions.
- Desktop mode via `tao` + `wry` with background HTTP server and JS IPC.
- CLI modes: `cli`, `serve`, `desktop`, configured by `settings.json` and CLI flags.
- `rshp --version` / `-V` flag; the version string is single-sourced from `Cargo.toml`.
- Language mode and file association for `*.rshp`.

#### Continuous integration
- GitHub Actions workflow (`.github/workflows/ci.yml`) on push and pull request to `main`/`dev`:
  - `cargo clippy --all-targets -- -D warnings` and the `tests/*.rshp` suite across `ubuntu-latest`, `windows-latest`, `macos-latest`.
  - `cargo build --release` plus a smoke test on all three platforms; binaries uploaded as artifacts when a `v*` tag is pushed.

### Fixed
- Property access on objects produced by the `(object)` cast: `stdClass` is not a registered class, so reading or writing `$obj->prop` on a cast array failed with `Class 'stdClass' tidak ditemukan`. Class declarations are now only consulted for visibility/`readonly` rules; an object that exists can always have its own stored properties read and written.
- Cast parsing no longer treats an arbitrary identifier as a cast type, so `(fn(...))` grouping parses correctly.
- Postfix operators apply after grouped expressions: `(expr)->method()`.
- Indexed assignment into object properties (`$obj->arr[$k] = $v`).
- Lexer open-tag detection for files with leading comments.
- `switch` `default` semantics: runs only when no `case` matches, position-independent.

### Testing
- Every file in `tests/*.rshp` now carries assertions: 19 of 19 print `ALL PASS`. The 12 legacy echo-based scripts were converted to the `check($label, $got, $want)` harness (one was a byte-identical duplicate of another and was rewritten to cover untested string functions); their stale expected-value comments were corrected against verified runtime behaviour.

### Documentation
- All docs aligned with the codebase: README index and phase status, ROADMAP restructured (Phases 1–3 complete, Phase 4 next), SUPPORTED_FEATURES deduplicated and complete, INSTRUCTIONS corrected against the real `ControlFlow`, `TypeHint`, and type-validation behaviour.

### Known limitations
- `readonly` properties with a `null` default: first write is allowed (per-object initialized-bitmap not implemented).
- No numeric-string coercion in either typing mode; coercive mode only widens `int` to `float`.
- `__toString` is honoured by `echo`, `.`, and `(string)` but not by `sprintf`/`printf`.
- `strip_tags($s, "<b>")` drops the matching closing tag: PHP yields `<b>Bold</b> and italic`, rshp yields `<b>Bold and italic`. Asserted as current behaviour in `tests/test_interpolation.rshp`.
- Phase 4 (namespaces, `use` imports, autoloading) is not implemented.
