# Roadmap

> Status: Planning document. Items are intent, not a promise or a statement of current capability.
> Current capabilities are listed in [SUPPORTED_FEATURES.md](./SUPPORTED_FEATURES.md).

## Principles

- Close daily syntax gaps first: procedural scripts and HTML templates must work before advanced architecture.
- Keep parser, type rules, and Rust borrow checker safe: each phase follows the `lexer -> ast -> parser -> interpreter` pipeline ([INSTRUCTIONS.md](./INSTRUCTIONS.md)).
- Preserve PHP 8.1+ semantics; never break existing `<?radr ... ?>` syntax or `db_*`, `json_*`, `tao`/`wry` IPC contracts.
- Zero compiler warnings; verify every change with `cargo check`.

## Now

### Phase 1: Standard Operators, Statements & Control Flow

- **Outcome:** Close daily syntax gaps for procedural scripts and HTML templates.
- **Why:** These are the most common constructs in everyday PHP scripts.
- **Success evidence:** Minimal `.radr` script exercising each construct passes; `cargo check` clean.

**Operators:**
* `@` (error suppression): catch runtime error on expr, return `null`.
* `??` & `??=` (null coalescing & assign): `$val = $_GET['page'] ?? 1;`.
* `? :` (ternary & elvis): `$s = $ok ? 'Yes' : 'No';`, `$n = $in ?: 'Guest';`.
* `<=>` (spaceship): 3-way compare (`-1`, `0`, `1`).
* `**` (power) + compound assign: `+=`, `-=`, `*=`, `/=`, `%=`, `.=`, `++`, `--` (pre/post).
* `instanceof`: check inheritance & interface implementation (`$obj instanceof UserInterface`).
* Explicit casts: `(int)`, `(float)`, `(string)`, `(bool)`, `(array)`, `(object)`.

**Statements & Control Flow:**
* `for ($i = 0; $i < 10; $i++) { ... }` and `do { ... } while ($cond);`.
* `switch ($val) { case 1: ... break; default: ... }`.
* `break;`, `break 2;`, `continue;`, `continue 2;`.
* `unset($var, $arr['key'], ...)` to delete vars or array entries.
* `const NAME = 'val';`, `define('NAME', 'val')`, class constants `ClassName::CONST`.
* `global $var;` inside functions to bind global scope.
* Default param values (`function greet($name = 'Guest')`) + variadic params/unpacking (`function sum(...$nums)`, `sum(...$arr)`).
* Array destructuring: `[$a, $b] = $arr;`, `['id' => $id] = $row;`.
* Multi-line closures with capture: `$fn = function($x) use ($tax) { return $x * $tax; };`.

## Next

### Phase 2: Professional Standard Library (`Stdlib`) Expansion

- **Outcome:** Add core built-ins for text, arrays, filesystem, regex, and debugging.
- **Why:** Scripts need a complete stdlib to be practical; mutation functions require the in-place array pattern.
- **Dependencies / risks:** `regex` crate for PCRE; in-place mutation must intercept in `eval_call` before args are evaluated by value.

**String & Formatting:**
* Search/slice: `strpos()`, `strrpos()`, `stripos()`, `substr()`, `str_contains()`, `str_starts_with()`, `str_ends_with()`.
* Replace/clean: `str_replace()`, `str_ireplace()`, `ltrim()`, `rtrim()`, `str_pad()`, `str_repeat()`, `nl2br()`, `htmlspecialchars()`, `htmlspecialchars_decode()`, `strip_tags()`.
* Format/parse: `sprintf()`, `printf()`, `number_format()`, `parse_str()`, `http_build_query()`.

**Regex (PCRE via `regex` crate):**
* `preg_match()`, `preg_match_all()`, `preg_replace()`, `preg_split()`.

**Advanced Array (Mutation & Transform):**
* In-place mutation: `array_push()`, `array_pop()`, `array_shift()`, `array_unshift()`.
* Merge/slice: `array_merge()`, `array_merge_recursive()`, `array_combine()`, `array_slice()`, `array_splice()`, `array_chunk()`, `array_column()`, `array_unique()`, `array_reverse()`, `array_flip()`, `array_diff()`, `array_intersect()`.
* Search/sort: `array_key_exists()`, `array_search()`, `sort()`, `rsort()`, `asort()`, `ksort()`, `usort()`, `array_reduce()`.
* Var extraction: `extract()`, `compact()`.

**Filesystem, Path & I/O:**
* File ops: `file_get_contents()`, `file_put_contents()` (`FILE_APPEND`), `unlink()`, `rename()`, `copy()`.
* Dir/perms: `mkdir()` (recursive), `rmdir()`, `scandir()`, `glob()`, `is_readable()`, `is_writable()` / `is_writeable()`.
* Path helpers: `realpath()`, `dirname()`, `basename()`, `pathinfo()`.

**Date & Time:**
* `time()`, `microtime()`, `date()`, `strtotime()`, `mktime()`, `gmdate()`.

**Math, Hash & Encoding:**
* Math: `abs()`, `ceil()`, `floor()`, `round()`, `min()`, `max()`, `rand()`, `mt_rand()`, `random_int()`, `pow()`, `sqrt()`.
* Encoding/Crypto: `base64_encode()`, `base64_decode()`, `urlencode()`, `urldecode()`, `md5()`, `sha1()`, `hash()`, `password_hash()`, `password_verify()`, `uniqid()`, `random_bytes()`, `bin2hex()`.

**URL, Env, System & Debug:**
* `parse_url()`, `getenv()`, `putenv()`, `error_reporting()`, `version_compare()`, `phpversion()`.
* Debug dumpers: `print_r()`, `var_dump()`, `var_export()`.

**Web Superglobals & Session:**
* Native HTTP session: `session_start()`, `session_destroy()`, `session_id()`, `$_SESSION`, `$_COOKIE`, `$_FILES`, `$_REQUEST`, `$_ENV`, `setcookie()`.

## Later

### Phase 3: Modern OOP Modifiers, Type System & Magic Methods

- **Opportunity:** Enforce object architecture safety and runtime type checks per PHP 8.1+ standards.
- **Assumptions:** Phase 1 operators/statements are stable; visibility data is already stored on `PropertyDecl`/`MethodDecl`.

**Class & Method Modifiers:**
* `abstract class` and `abstract public/protected function ...;` (block direct instantiation, require child implementation).
* `final class` and `final public function ...;` (block inheritance or method override).
* `readonly` properties and `readonly class` (PHP 8.1/8.2: write-once on init).
* Constructor property promotion (PHP 8.0+): `public function __construct(public string $name, private int $age) {}`.

**Visibility Enforcement:**
* Enforce `public`, `protected`, `private` access on props and methods at runtime via `class_stack`.

**Type Hints & Return Types:**
* Param & return types: `int`, `float`, `string`, `bool`, `array`, `object`, `callable`, `mixed`, `void`, `never`, `self`, `static`, `ClassName`/`InterfaceName`.
* Nullable (`?string`, `?int`) & Union types (`int|string`, `array|false`).
* `declare(strict_types=1);` vs default coercive typing.

**Magic Methods & Late Static Binding:**
* `static::` (Late Static Binding) + `get_called_class()`.
* Magic methods: `__toString()`, `__get()`, `__set()`, `__isset()`, `__unset()`, `__call()`, `__callStatic()`, `__invoke()`, `__clone()` + `clone $obj`.

### Phase 4: Namespaces, `use` Imports & Autoloading

- **Opportunity:** Enable large-scale framework architecture (Laravel, Symfony, Slim style).
- **Assumptions:** Phase 3 type system is in place; `include`/`require` file state save/restore already defined.

**Namespaces:**
* `namespace App\Controllers;` and `namespace App\Models { ... }`.
* `\` separator in lexer (`TokenKind::Backslash`) + FQN resolution (`\App\Models\User`).
* Magic constants: `__NAMESPACE__`, `__CLASS__`, `__METHOD__`, `__FUNCTION__`, `__FILE__`, `__DIR__`, `__LINE__`.

**`use` Statements (Import & Alias):**
* Import classes/interfaces/traits/enums: `use App\Models\User;`, alias `use App\Models\User as UserModel;`.
* Group imports (PHP 7.0+): `use App\Http\{Request, Response};`.
* Function & const imports: `use function App\Helpers\format_rupiah;`, `use const App\Config\APP_VERSION;`.

**Dynamic Autoloader:**
* `spl_autoload_register(callable $callback)` for PSR-4 class loading on `new`, `extends`, `implements`, or `::`.

## Not planned

- **Proposal:** None recorded. Add rejected proposals here with rationale and conditions that could change the decision.

## Maintenance

For each item, record an owner or tracking link when available. Review priorities periodically. Remove completed work: move it to [SUPPORTED_FEATURES.md](./SUPPORTED_FEATURES.md) and release notes; move rejected items to `Not planned` with rationale. Do not attach dates or commitments without an approved delivery plan.
