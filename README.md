# RADRust (`radr`)

[![Crates.io](https://img.shields.io/crates/v/radr?style=flat-square&logo=rust)](https://crates.io/crates/radr)
[![Crates.io Downloads](https://img.shields.io/crates/d/radr?style=flat-square&logo=rust)](https://crates.io/crates/radr)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg?style=flat-square)](https://opensource.org/licenses/MIT)
[![Rust Version](https://img.shields.io/badge/rust-1.85+-orange.svg?style=flat-square&logo=rust)](https://www.rust-lang.org/)
[![Edition](https://img.shields.io/badge/edition-2024-blue.svg?style=flat-square&logo=rust)](https://doc.rust-lang.org/edition-guide/rust-2024/)
[![Build Status](https://img.shields.io/github/actions/workflow/status/radyklabs/RADRust/ci.yml?branch=main&style=flat-square&logo=github-actions)](https://github.com/radyklabs/RADRust/actions)
[![Code Coverage](https://img.shields.io/codecov/c/github/radyklabs/RADRust?style=flat-square&logo=codecov)](https://codecov.io/gh/radyklabs/RADRust)
[![Security Audit](https://img.shields.io/badge/security-audit-green?style=flat-square&logo=rustsec)](https://github.com/radyklabs/RADRust/security)
[![Dependency Status](https://img.shields.io/badge/dependencies-up%20to%20date-brightgreen?style=flat-square&logo=dependabot)](https://github.com/radyklabs/RADRust/network/dependencies)

---

**RADRust** is a dynamic scripting language inspired by **PHP 8.1+**, built from the ground up in **Rust** on top of a *Tree-Walk Interpreter* architecture.

`radr` bridges the developer ergonomics and familiarity of the PHP ecosystem with the native execution speed, memory safety, and single-binary distribution of Rust—allowing PHP developers to build CLI tools, dynamic websites, REST APIs, and desktop applications without learning a new systems language.

---

## ✨ Key Features

| Category | Features |
|----------|----------|
| **Templating** | First-class HTML templating with `<?radr ... ?>` code blocks, mixed HTML mode |
| **HTTP Server** | Built-in zero-config dev server (`radr serve`) with static assets, routing, superglobals |
| **Database** | Zero-dependency embedded SQLite via `rusqlite` with prepared statements |
| **Syntax** | Modern PHP 8.1+: `match`, arrow functions, enums, traits, union catch, `??`, `??=` |
| **OOP** | Classes, inheritance, interfaces, traits, enums, visibility, magic methods |
| **Distribution** | Single native binary via `cargo build --release` — zero runtime dependencies |

---

## 🏗 Architecture

```text
Source Code (.radr)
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

### Prerequisites

- [Rust toolchain](https://rustup.rs/) 1.85+ (edition 2024)
- Windows 10/11 (primary target; WebView2 bundled for desktop mode)

### Installation

```powershell
# Clone and build
git clone https://github.com/radyklabs/RADRust.git
cd RADRust
cargo build --release

# Verify installation
.\target\release\radr.exe --version
```

### Usage

```powershell
# Run a script
.\target\release\radr.exe path\to\script.radr

# Start development HTTP server (serves public/ and index.radr by default)
.\target\release\radr.exe serve

# Run desktop application mode
.\target\release\radr.exe desktop
```

---

## 📖 Language Reference

### Basic Syntax

```radr
<?radr
// PHP 8.1+ match expression (strict ===)
$status = match ($code) {
    200, 201 => 'success',
    404 => 'not found',
    default => 'error'
};

// Arrow functions
$double = fn($x) => $x * 2;

// Enums (Pure & Backed)
enum Status: string {
    case Pending = 'pending';
    case Active = 'active';
    case Archived = 'archived';
}

// Traits
trait Loggable {
    public function log(string $msg): void {
        echo "[$this->name] $msg\n";
    }
}

class User {
    use Loggable;
    public string $name;
    
    public function __construct(string $name) {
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

### Built-in Superglobals

| Variable | Description |
|----------|-------------|
| `$_GET` | Query string parameters |
| `$_POST` | Form/JSON payload |
| `$_REQUEST` | Combined GET + POST |
| `$_SERVER` | Server info + `RAW_BODY` |
| `$_COOKIE` | HTTP cookies |
| `$_SESSION` | Session data (after `session_start()`) |
| `$_FILES` | File uploads |
| `$_ENV` | Environment variables |

### Database (SQLite)

```radr
<?radr
$db = db_connect("sqlite:app.db");

// Prepared statements (SQL injection safe)
$stmt = $db->prepare("INSERT INTO users (name, email) VALUES (?, ?)");
$stmt->execute(["Alice", "alice@example.com"]);

$users = db_query($db, "SELECT * FROM users WHERE active = 1");
foreach ($users as $user) {
    echo $user['name'] . "\n";
}
?>
```

---

## 📚 Documentation

| Document | Description |
|----------|-------------|
| [INSTRUCTIONS.md](docs/INSTRUCTIONS.md) | Project rules, source map, implementation patterns |
| [ROADMAP.md](docs/ROADMAP.md) | Future direction (Now / Next / Later) |
| [SUPPORTED_FEATURES.md](docs/SUPPORTED_FEATURES.md) | Verified current capabilities |
| [GUIDANCE.md](docs/GUIDANCE.md) | General project guidance |
| [AGENTS.md](AGENTS.md) | Instructions for AI contributors |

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
# Check compilation
cargo check

# Run tests
cargo test

# Build release binary
cargo build --release

# Format code
cargo fmt

# Lint
cargo clippy -- -D warnings
```

### Configuration

Create `settings.json` in working directory or beside `radr.exe`:

```json
{
  "server": {
    "host": "127.0.0.1",
    "port": 8080,
    "document_root": "public"
  },
  "desktop": {
    "width": 1200,
    "height": 800,
    "title": "RADRust App"
  }
}
```

---

## 🤝 Contributing

1. Fork the repository
2. Create a feature branch (`git checkout -b feat/amazing-feature`)
3. Follow the [INSTRUCTIONS.md](docs/INSTRUCTIONS.md) patterns
4. Run `cargo check` and `cargo test` before committing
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
| **Phase 1** | ✅ Complete | Operators, control flow, basic OOP |
| **Phase 2** | 🚧 In Progress | Professional stdlib expansion |
| **Phase 3** | 📋 Planned | Type system, modifiers, magic methods |
| **Phase 4** | 📋 Planned | Namespaces, autoloading, PSR-4 |

See [ROADMAP.md](docs/ROADMAP.md) for detailed milestones.

---

## 🔒 Security

- **No `eval`/`exec`**: Code execution is sandboxed to the interpreter
- **Prepared statements**: SQLite API prevents SQL injection by default
- **Memory safety**: Rust ownership model eliminates buffer overflows, use-after-free
- **Single binary**: No supply-chain attacks via external runtime dependencies

Report vulnerabilities via [GitHub Security Advisories](https://github.com/radyklabs/RADRust/security/advisories/new).

---

## 📄 License

MIT License — see [LICENSE](LICENSE) for details.

---

## 🙏 Acknowledgments

- Inspired by PHP's developer experience
- Built with [Rust](https://www.rust-lang.org/), [rusqlite](https://github.com/rusqlite/rusqlite), [tao](https://github.com/tauri-apps/tao), [wry](https://github.com/tauri-apps/wry)
- Logo/icon by [contributors](https://github.com/radyklabs/RADRust/graphs/contributors)

---

<div align="center">

**Made with ❤️ by the RADRust team**

[⭐ Star us on GitHub](https://github.com/radyklabs/RADRust) • [🐛 Report Bug](https://github.com/radyklabs/RADRust/issues) • [💡 Request Feature](https://github.com/radyklabs/RADRust/issues/new)

</div>
