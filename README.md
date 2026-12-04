# RADRust (`radr`)

**RADRust** is a dynamic scripting language inspired by **PHP 8.1+**, built from the ground up in **Rust** on top of a *Tree-Walk Interpreter* architecture.

`radr` is designed to bridge the developer ergonomics and familiarity of the PHP ecosystem with the native execution speed, memory safety, and single-binary distribution of Rust—allowing PHP developers to build CLI tools, dynamic websites, REST APIs, and desktop applications without having to learn a new systems language from scratch.

---

## Key Features

* **First-Class HTML Templating:** Mix raw HTML seamlessly with `<?radr ... ?>` code blocks inside `.radr` files, including optional trailing semicolons before closing tags.
* **Built-in HTTP Development Server:** Ships with a zero-config local web server (`radr serve`) supporting automatic `index.radr` routing, static asset serving with MIME detection, query strings (`$_GET`), form and JSON payloads (`$_POST`, `$_REQUEST`, `$_SERVER["RAW_BODY"]`), and response controls (`header()`, `http_response_code()`).
* **Zero-Dependency Embedded SQLite:** Bundles the SQLite engine directly inside the `radr` binary (via `rusqlite`) with prepared-statement helpers to prevent SQL injection out of the box.
* **Modern PHP 8.1+ Syntax & Helpers:** Supports strict `match` expressions (`===`), arrow functions (`fn($x) => ...`), modular file loading (`include`, `include_once`, `require`, `require_once` with return-value support), and modern array/JSON utilities (`json_encode`, `json_decode`, `json_validate`, `array_is_list`, `array_find`, `array_any`, `array_all`, `array_first`, `array_last`).
* **Full Object-Oriented Programming:** Supports `class`, `extends`, `new`, `static` properties and methods, `$this`, `self::`, `parent::`, `interface` contracts (`implements`), `trait` composition (`use`), Pure & Backed `enum` types (`::cases()`, `::from()`, `::tryFrom()`), and `try / catch / finally / throw` with union catch blocks.
* **Single Native Binary:** Compiles with `cargo build --release` into a standalone cross-platform executable with zero external runtime dependencies.

---

## System Architecture

```text
Source Code (.radr)
       │
       ▼
┌──────────────┐
│    Lexer     │  ──► Two-Mode Tokenizer (RawHtml Mode & Code Mode)
└──────┬───────┘
       ▼
┌──────────────┐
│    Parser    │  ──► Recursive Descent Parser with Full Operator Precedence
└──────┬───────┘
       ▼
┌──────────────┐
│     AST      │  ──► Heap-Allocated Stmt & Expr Nodes via Box<T>
└──────┬───────┘
       ▼
┌──────────────┐
│ Interpreter  │  ──► Tree-Walk Evaluator, Lexical Scopes, Rc<RefCell<Object>>
└──────┬───────┘
       ├──► CLI Standard Output
       ├──► HTTP Responses + Superglobals ($_GET, $_POST, $_SERVER)
       └──► Embedded SQLite Engine (rusqlite)
```

## Prerequisites

- [Rust toolchain](https://rustup.rs/) with edition 2024 support (stable, current release).
- Windows is the primary target; the desktop mode additionally needs WebView2 (bundled with Windows 10/11).

## Quick start

```powershell
# Build
cargo build --release

# Run a script
.\target\release\radr.exe path\to\script.radr

# Start the development HTTP server (serves public/ and index.radr by default)
.\target\release\radr.exe serve
```

Expected result: the script output appears in the terminal, or the server listens on the configured port (see `settings.json`).

## Documentation

| Document | Purpose |
| --- | --- |
| [docs/INSTRUCTIONS.md](./docs/INSTRUCTIONS.md) | Project rules, source map, and implementation patterns |
| [docs/ROADMAP.md](./docs/ROADMAP.md) | Future direction (Now / Next / Later) |
| [docs/SUPPORTED_FEATURES.md](./docs/SUPPORTED_FEATURES.md) | Verified current capabilities |
| [AGENTS.md](./AGENTS.md) | Instructions for AI contributors |
| [.docs/](./.docs/) | Documentation standards and templates |

## License

MIT — see [LICENSE](./LICENSE).

## Support

Report bugs and feature requests via the repository issue tracker.
