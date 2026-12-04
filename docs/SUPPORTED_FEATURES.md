# `radr` Supported Features

Current state of active PHP 8.1+ features in the `radr` runtime. Source of truth for what is implemented today; planned work lives in [ROADMAP.md](./ROADMAP.md).

---

## 1. Tags, Comments & Base Types
* **Tags:** `<?radr ... ?>` with mixed HTML mode (outside text prints raw).
* **Comments:**
  * Single-line: `// ...` and `# ...`
  * Multi-line: `/* ... */`
* **Types & Literals:**
  * Scalar: `int` (`42`), `float` (`3.14`), `string` (`"..."`, `'...'` with `\n`, `\r`, `\t`, `\\`, `\'`, `\"`, `\$`), `bool` (`true`, `false`), `null`.
  * Compound/Special: `array` (indexed & associative), `object`, `enum` (Pure & Backed), `callable` (user fn & arrow fn), DB resource (`DbConn`).

## 2. Active Operators

| Category | Operators | Notes |
| :--- | :--- | :--- |
| **Math** | `+`, `-`, `*`, `/`, `%` | Auto `int`/`float` promotion |
| **String** | `.` | PHP string concat |
| **Assign** | `=` | Vars (`$a = 1`), nested arrays (`$a['k'][] = 1`), props (`$obj->p = 1`), static (`Cls::$p = 1`) |
| **Compare** | `==`, `===`, `!=`, `!==`, `<`, `>`, `<=`, `>=` | Loose/strict equality + numeric string & `null` coercion |
| **Logic** | `&&`, `\|\|`, `!` | Short-circuit eval with PHP truthy/falsy rules |
| **Object/Static** | `new`, `->`, `::` | Instantiation, instance prop/method access, static/enum access |

## 3. Control Flow & Active Language Constructs
* **Output & Exit:** `echo $a, $b, ...;` (comma multi-arg), `die`, `die($msg)`, `exit`, `exit($msg)`.
* **Branching:** `if (...) { ... } elseif (...) { ... } else { ... }`, `match ($subj) { $p1, $p2 => $res, default => $fallback }` (strict `===`).
* **Loops:** `while ($cond) { ... }`, `foreach ($arr as $val) { ... }`, `foreach ($arr as $k => $v) { ... }`.
* **File Inclusion:** `include`, `include_once`, `require`, `require_once` (resolves relative to active `.radr` file, supports `return` val).
* **Functions & Closures:** `function name($a, $b) { ... }`, `return $val;`, arrow fn `fn($x) => $x * 2`.
* **Var Checks:**
  * `isset($var, $arr['key'], ...)` — safe on undefined vars/keys.
  * `empty($var)` — evaluates `null`, `false`, `0`, `0.0`, `""`, `"0"`, `[]` as `true`.

## 4. OOP & Exception Handling (Active)
* **Class & Inheritance:** `class Child extends Parent implements InterfaceA, InterfaceB { ... }` (multi-level chain).
* **Member Modifiers:** `public`, `private`, `protected`, `static` (parsed on props & methods).
* **Context & Magic:** `$this`, `self::`, `parent::`, `__construct(...)`.
* **Interface, Trait & Enum (PHP 8.1+):**
  * `interface` with param count check on `class`/`enum` decl.
  * `trait` + class inclusion via `use TraitA, TraitB;`.
  * `enum` (Pure & Backed `: string` / `: int`) with `$case->name`, `$case->value`, `cases()`, `from()`, `tryFrom()`, custom methods, `implements`.
* **Exceptions (PHP 8.0+):**
  * `try { ... } catch (ExceptionA | ExceptionB $e) { ... } finally { ... }`, `throw`.
  * Built-in classes: `Exception` (`getMessage()`, `getCode()`), `RuntimeException`, `InvalidArgumentException`, `ValueError`.

## 5. Active Built-in Functions (`Stdlib`)
* **HTTP & JSON:** `header()`, `http_response_code()`, `json_encode()`, `json_decode()`, `json_validate()`.
* **Array (PHP 7.x – 8.5):** `count()`, `array_is_list()`, `array_first()`, `array_last()`, `array_keys()`, `array_values()`, `in_array()`, `array_map()`, `array_filter()`, `array_find()`, `array_any()`, `array_all()`.
* **String:** `strlen()`, `strtoupper()`, `strtolower()`, `trim()`, `explode()`, `implode()`.
* **Filesystem & I/O:** `file_exists()`, `is_file()`, `is_dir()`, `readfile()`.
* **Introspection & Reflection:** `is_null()`, `is_bool()`, `is_int()` (`is_integer`, `is_long`), `is_float()` (`is_double`), `is_numeric()`, `is_string()`, `is_array()`, `is_object()`, `is_callable()`, `get_class()`, `function_exists()`, `class_exists()`, `method_exists()`, `property_exists()`.
* **Dynamic Call:** `call_user_func()`, `call_user_func_array()` (supports fn name string, `"Class::method"`, arrow fn, `[$obj, "method"]`, `["Class", "method"]`).
* **SQLite DB (`rusqlite`):** `db_connect()`, `db_exec()`, `db_query()`, `db_last_insert_id()`.
