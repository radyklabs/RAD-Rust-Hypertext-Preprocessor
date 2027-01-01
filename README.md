# RAD Rust Hypertext Preprocessor (`rshp`)

[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg?style=flat-square)](https://opensource.org/licenses/MIT)
[![Rust](https://img.shields.io/badge/rust-1.85+-orange.svg?style=flat-square&logo=rust)](https://www.rust-lang.org/)
[![Edition](https://img.shields.io/badge/edition-2024-blue.svg?style=flat-square&logo=rust)](https://doc.rust-lang.org/edition-guide/rust-2024/)
[![Status](https://img.shields.io/badge/status-experimental-orange?style=flat-square)](#-project-status)
[![GitHub Stars](https://img.shields.io/github/stars/radyklabs/RAD-Rust-Hypertext-Preprocessor?style=flat-square&logo=github)](https://github.com/radyklabs/RAD-Rust-Hypertext-Preprocessor/stargazers)
[![GitHub Issues](https://img.shields.io/github/issues/radyklabs/RAD-Rust-Hypertext-Preprocessor?style=flat-square&logo=github)](https://github.com/radyklabs/RAD-Rust-Hypertext-Preprocessor/issues)

---

> ⚠️ **EXPERIMENTAL PROJECT** — `rshp` is under active development. Syntax, APIs, and behavior may change without notice. Not recommended for production use yet. See [Project Status](#-project-status) for current phase.

---

**RAD Rust Hypertext Preprocessor** is a dynamic scripting language inspired by **PHP 8.1+**, built from the ground up in **Rust** on top of a *Tree-Walk Interpreter* architecture.

`rshp` bridges the developer ergonomics and familiarity of the PHP ecosystem with the native execution speed, memory safety, and single-binary distribution of Rust—allowing PHP developers to build CLI tools, dynamic websites, REST APIs, and desktop applications without learning a new systems language.

---

## ✨ Key Features

| Category | Features |
|----------|----------|
| **Templating** | First-class HTML templating with `<?rshp ... ?>` code blocks, mixed HTML mode |
| **HTTP Server** | Built-in zero-config dev server (`rshp serve`) with static assets, routing, `$_GET`/`$_POST`/`$_REQUEST`/`$_COOKIE`/`$_FILES`/`$_SERVER` (`HTTP_*`), multipart uploads, file-backed sessions |
| **Database** | Embedded SQLite via `rusqlite` with parameterized queries (`db_exec`, `db_query`) |
| **Syntax** | PHP 8.1+: `match`, arrow functions, enums, traits, union catch, `??`, `??=`, `**`, `<=>`, casts, `instanceof`, string interpolation, `declare(strict_types=1)` |
| **OOP** | Classes, inheritance, interfaces, traits, pure/backed enums, exceptions, `public`/`protected`/`private`, `abstract`/`final`/`readonly`, type hints + return types, constructor promotion, anonymous classes, magic methods, Late Static Binding |
| **Namespaces** | `namespace`/`use` (alias + group), `use function`/`use const`, FQN, `spl_autoload_register()` (PSR-4-ish file autoload), magic constants (`__NAMESPACE__`, `__CLASS__`, `__FILE__`, `__DIR__`, `__FUNCTION__`, `__METHOD__`, `__LINE__`) |
| **Stdlib** | 165 builtins: arrays, strings, regex, math, hash/crypto, date, filesystem, URL/env, sessions, SQLite |
| **Distribution** | Single native binary via `cargo build --release` — zero runtime dependencies |

---

## 🏗 Architecture

```text
Source Code (.rshp)
       │
       ▼
┌──────────────┐
│    Lexer     │  ──► Two-Mode Tokenizer (RawHtml Mode & Code Mode)
└──────┬───────┘
       ▼
┌──────────────┐
│    Parser    │  ──► Recursive Descent with Full Operator Precedence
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

---

## 🚀 Quick Start

### Choose your path

| Goal | Use |
|---|---|
| **Use RSHP as a runtime** (run `.rshp` apps locally or on a VPS) | Download a release binary |
| **Develop RSHP itself / build from source** | Clone + `cargo build --release` |

### Prerequisites

- **Production/runtime (binary):** Windows 10/11, macOS, or Linux (x86_64/aarch64 where provided). Desktop mode needs WebView2 (Windows) or WKWebView (macOS).
- **Development (source build):** [Rust toolchain](https://rustup.rs/) 1.85+ (edition 2024).

---

## Installation

### Production / real use (recommended)

Download the binary for your OS from [GitHub Releases](https://github.com/radyklabs/RAD-Rust-Hypertext-Preprocessor/releases/latest), then place it on your `PATH`.

```bash
# Linux (x86_64)
curl -L -o rshp https://github.com/radyklabs/RAD-Rust-Hypertext-Preprocessor/releases/latest/download/rshp-linux-x86_64
chmod +x rshp
sudo mv rshp /usr/local/bin/rshp
rshp --version
```

```bash
# macOS (aarch64)
curl -L -o rshp https://github.com/radyklabs/RAD-Rust-Hypertext-Preprocessor/releases/latest/download/rshp-macos-aarch64
chmod +x rshp
sudo mv rshp /usr/local/bin/rshp
rshp --version
```

```powershell
# Windows (PowerShell) — download the .exe from Releases, then:
.\rshp-windows-x86_64.exe --version
# Optional: rename to rshp.exe and add its folder to PATH
```

Verify checksums with `checksums-sha256.txt` from the same release.

### Development (build from source)

```bash
git clone https://github.com/radyklabs/RAD-Rust-Hypertext-Preprocessor.git
cd RAD-Rust-Hypertext-Preprocessor
cargo build --release
./target/release/rshp --version
```

Windows:

```powershell
cargo build --release
.\target\release\rshp.exe --version
```

---

## Usage

### 1) Run a script (local / dev)

```bash
rshp run hello.rshp
# or
rshp hello.rshp
```

### 2) Run as a local web app (development)

`rshp serve` serves `.rshp` files from a document root (default: `public/`, default entry: `index.rshp`).

Scaffold a starter app:

```bash
rshp init myapp
rshp serve myapp/public --port 8080
```

```bash
# serve ./public on http://127.0.0.1:8080
rshp serve

# explicit root + port + host
rshp serve ./public --host 127.0.0.1 --port 8080
# optional JSON access log
RSHP_ACCESS_LOG=json rshp serve ./public --host 127.0.0.1 --port 8080
```

Project config (`settings.json` in working dir or next to the binary) can set defaults:

```json
{
  "mode": "serve",
  "server": { "host": "127.0.0.1", "port": 8080, "root": "public" }
}
```

### 3) Run on a VPS (production-style)

RSHP is a single binary with a built-in HTTP server and embedded SQLite (no PHP/Apache/MySQL required for the default setup).

```bash
# on the VPS (Linux example)
sudo mkdir -p /opt/myapp
sudo cp -r public /opt/myapp/public
sudo cp rshp /usr/local/bin/rshp

# run (bind to localhost; put a reverse proxy in front for public HTTPS)
cd /opt/myapp
rshp serve ./public --host 127.0.0.1 --port 8080
```

Recommended VPS layout:

```text
/opt/myapp/
  rshp                 # binary (or installed in /usr/local/bin)
  settings.json        # optional
  public/
    index.rshp
    ...
  app.db               # SQLite file (created by your app)
```

Run as a service (systemd example):

```ini
# /etc/systemd/system/rshp-app.service
[Unit]
Description=RSHP App
After=network.target

[Service]
Type=simple
WorkingDirectory=/opt/myapp
ExecStart=/usr/local/bin/rshp serve /opt/myapp/public --host 127.0.0.1 --port 8080
Restart=on-failure
User=www-data
Group=www-data

[Install]
WantedBy=multi-user.target
```

```bash
sudo systemctl daemon-reload
sudo systemctl enable --now rshp-app
sudo systemctl status rshp-app
```

Put Nginx/Caddy in front for HTTPS/domain routing if exposing to the internet. RSHP can also bind `0.0.0.0`, but a reverse proxy is recommended for TLS and process isolation.

### 4) Desktop mode

```bash
rshp desktop
# or with options
rshp desktop public/index.rshp --title "My App" --width 1200 --height 800
```

Desktop packaging notes (by OS):

| OS | Requirement | Window / icon notes |
|---|---|---|
| **macOS** | Built-in WKWebView | `Cmd+Q` closes the window; `--icon icon.png` sets the window icon; app bundling (`.app`) is not automated yet — ship the binary + a launcher script. |
| **Windows** | WebView2 runtime (installed by default on Win10/11) | `.exe` runs standalone; set `icon` in `settings.json` or pass `--icon icon.png`; no console window suppression yet. |
| **Linux** | WebKitGTK | Best-effort desktop target; `--icon` supported where the window manager honors it. |

Session storage for the HTTP server defaults to `<temp>/rshp_sessions`; override with `RSHP_SESSION_DIR=/path/to/sessions`. `session_regenerate_id()` rotates session IDs (and server rotates cookie + removes old file). JSON `application/json` request bodies (object root) populate `$_POST`.

### 5) Useful commands

```bash
rshp --version
rshp --help
```

---

## 📖 Language Reference

### Basic Syntax

Verified example — every construct below runs on the current build:

```rshp
<?rshp
// PHP 8.1+ match expression (strict ===)
$code = 200;
$status = match ($code) {
    200, 201 => 'success',
    404 => 'not found',
    default => 'error'
};

// Arrow functions (first-class callable / variable call)
$double = fn($x) => $x * 2;
$answer = $double(21); // 42

// Enums (Pure & Backed)
enum Status: string {
    case Pending = 'pending';
    case Active = 'active';
    case Archived = 'archived';
}
$state = Status::Active->value; // "active"

// Traits
trait Loggable {
    public function log($msg) {
        echo "[" . $this->name . "] " . $msg . "\n";
    }
}

class User {
    use Loggable;
    public $name;

    public function __construct($name) {
        $this->name = $name;
    }
}

// Exception handling with union catch
try {
    $user = new User("Alice");
    $user->log("Created");
} catch (InvalidArgumentException | RuntimeException $e) {
    echo "Error: " . $e->getMessage();
}
?>
```

> Also available: string interpolation (`"$name"`), variable function calls (`$fn()`), typed properties (`public string $x`), parameter/return type hints (nullable `?T` and union `A|B`), and multi-line `function () use (...)` closures. See [Project Status](#-project-status).

### Built-in Superglobals

| Variable | Description |
|----------|-------------|
| `$_GET` | Query string parameters |
| `$_POST` | Form/JSON payload |
| `$_REQUEST` | Combined GET + POST |
| `$_SERVER` | Server info + `RAW_BODY` |
| `$_COOKIE` | Request cookies |
| `$_SESSION` | Native session store (`session_start()`) |
| `$_FILES` | Uploaded files |
| `$_ENV` | Environment variables |

### Database (SQLite)

```rshp
<?rshp
$db = db_connect("app.db");

// Parameterized queries (SQL injection safe)
db_exec($db, "CREATE TABLE IF NOT EXISTS users (id INTEGER PRIMARY KEY, name TEXT, email TEXT)");
db_exec($db, "INSERT INTO users (name, email) VALUES (?, ?)", ["Alice", "alice@example.com"]);

$users = db_query($db, "SELECT * FROM users WHERE name = ?", ["Alice"]);
foreach ($users as $user) {
    echo $user['name'] . " <" . $user['email'] . ">\n";
}

echo "last id: " . db_last_insert_id($db) . "\n";
?>
```

Available DB builtins: `db_connect`, `db_exec`, `db_query`, `db_last_insert_id`.

---

## 📚 Documentation

This README is the public documentation. Additional development documents — detailed roadmap, verified feature reference, and contributor instructions — live in a private companion repository available to project maintainers.

| Public resource | Description |
|----------|-------------|
| [AGENTS.md](AGENTS.md) | Instructions for AI contributors |
| [tests/](tests) | Executable `.rshp` feature tests |
| [Roadmap](#-project-status) | Phase status summary (this page) |

---

## 🛠 Development

### Project Structure

```
src/
├── main.rs       # CLI parser & mode router
├── config.rs     # Configuration (serde JSON)
├── lexer.rs      # HTML-first tokenizer
├── ast.rs        # AST definitions
├── parser.rs     # Recursive-descent parser
├── value.rs      # Runtime Value, RadrArray, RadrObject
├── interpreter.rs# Tree-walk evaluator, stdlib, OOP, SQLite
├── server.rs     # HTTP server & superglobals
└── desktop.rs    # Tao + Wry WebView desktop mode
```

### Commands

```powershell
# Check compilation (zero warnings required)
cargo check

# Lint (must pass)
cargo clippy -- -D warnings

# Build release binary
cargo build --release

# Run the .rshp test suite
Get-ChildItem tests\*.rshp | ForEach-Object { .\target\release\rshp.exe $_.FullName }

# Format code
cargo fmt
```

### Configuration

Create `settings.json` in the working directory or beside `rshp.exe`:

```json
{
  "mode": "serve",
  "server": {
    "host": "127.0.0.1",
    "port": 8080,
    "root": "public"
  },
  "desktop": {
    "width": 1200,
    "height": 800,
    "title": "RSHP App"
  }
}
```

---

## 🤝 Contributing

1. Fork the repository
2. Create a feature branch (`git checkout -b feat/amazing-feature`)
3. Follow the existing patterns in `src/` (pipeline: `lexer` → `ast` → `parser` → `interpreter`)
4. Run `cargo check`, `cargo clippy -- -D warnings`, and the `.rshp` test suite before committing
5. Submit a Pull Request

### Code Style

- **Zero warnings**: `cargo clippy -- -D warnings` must pass
- **Edition 2024** idioms preferred
- **Minimal dependencies**: stdlib/native first
- **PHP semantics preserved**: numeric string coercion, `isset`/`empty` behavior

---

## 📊 Project Status

| Phase | Status | Description |
|-------|--------|-------------|
| **Phase 1** | ✅ Complete | Operators, statements, control flow (`for`, `switch`, `break n`, `unset`, `global`, variadic, closures, destructuring) |
| **Phase 2** | ✅ Complete | Professional stdlib expansion — 165 builtins |
| **Phase 3** | ✅ Complete | Type system, class/method modifiers, magic methods, Late Static Binding |
| **Phase 4** | ✅ Complete (core) | Namespaces, `use` imports, autoloading (PSR-4-ish) |

Full detail lives in [`docs/ROADMAP.md`](docs/ROADMAP.md); today's exact capabilities are in [`docs/SUPPORTED_FEATURES.md`](docs/SUPPORTED_FEATURES.md).

---

## 🔒 Security

- **No `eval`/`exec`**: scripts run in the tree-walk interpreter; no OS command execution
- **Parameterized SQL**: `db_exec`/`db_query` bind parameters via `rusqlite`, preventing SQL injection
- **Path traversal guards**: the HTTP server resolves request paths against the document root
- **Memory safety**: Rust ownership model prevents buffer overflows and use-after-free

Report vulnerabilities via [GitHub Security Advisories](https://github.com/radyklabs/RAD-Rust-Hypertext-Preprocessor/security/advisories/new).

---

## 📄 License

MIT License — see [LICENSE](LICENSE) for details.

---

## 🙏 Acknowledgments

- Inspired by PHP's developer experience
- Built with [Rust](https://www.rust-lang.org/), [rusqlite](https://github.com/rusqlite/rusqlite), [tao](https://github.com/tauri-apps/tao), [wry](https://github.com/tauri-apps/wry)

---

<div align="center">

**Made with ❤️ by the RAD Rust Hypertext Preprocessor team**

[⭐ Star us on GitHub](https://github.com/radyklabs/RAD-Rust-Hypertext-Preprocessor) • [🐛 Report Bug](https://github.com/radyklabs/RAD-Rust-Hypertext-Preprocessor/issues) • [💡 Request Feature](https://github.com/radyklabs/RAD-Rust-Hypertext-Preprocessor/issues/new)

</div>
