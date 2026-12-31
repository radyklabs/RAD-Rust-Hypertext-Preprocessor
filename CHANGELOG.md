# Changelog

All notable changes to `rshp` are documented in this file.

Format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versioning follows [Semantic Versioning](https://semver.org/).

## [Unreleased]

No tagged release exists yet, so this entry contains the entire project history to date.
Scope is frozen pending an explicit release command; nothing here has been promoted to a version.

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
- Language mode and file association for `*.rshp`.

### Fixed
- Cast parsing no longer treats an arbitrary identifier as a cast type, so `(fn(...))` grouping parses correctly.
- Postfix operators apply after grouped expressions: `(expr)->method()`.
- Indexed assignment into object properties (`$obj->arr[$k] = $v`).
- Lexer open-tag detection for files with leading comments.
- `switch` `default` semantics: runs only when no `case` matches, position-independent.

### Documentation
- All docs aligned with the codebase: README index and phase status, ROADMAP restructured (Phases 1–3 complete, Phase 4 next), SUPPORTED_FEATURES deduplicated and complete, INSTRUCTIONS corrected against the real `ControlFlow`, `TypeHint`, and type-validation behaviour.

### Known limitations
- `readonly` properties with a `null` default: first write is allowed (per-object initialized-bitmap not implemented).
- No numeric-string coercion in either typing mode; coercive mode only widens `int` to `float`.
- `__toString` is honoured by `echo`, `.`, and `(string)` but not by `sprintf`/`printf`.
- Phase 4 (namespaces, `use` imports, autoloading) is not implemented.
