# Symbols

A **symbol** is a single value inside a file (e.g. `package.json#/version`, or `#/version` in the same file).

```rust
// <block same-as="package.json#/version">
pub const VERSION: &str = "1.4.2";
// </block>
```

Used by:

- [`same-as`](validators/same-as.md#symbols-as-targets): compares a block with a symbol's value.
- [`affects`](validators/affects.md#symbols): marks a symbol changed only when the diff touches it.
- [`check-lua`](validators/check-lua.md): passes `affects` symbol values to the script.
- [Virtual blocks](cli.md#blocks-in-the-config-file): wrap a symbol from `blockwatch.toml` without tags.

## Files with symbols

<!-- <block name="languages-with-symbols" same-as-pattern="^\| (?P<value>[^|]+?) +\|.*\]\(#"> -->

| Language         | Files, for example                                                     | Paths                                                   |
|------------------|------------------------------------------------------------------------|---------------------------------------------------------|
| JSON             | `*.json`, `*.jsonc`, `*.json5`, `*.webmanifest`, `.babelrc`            | [JSON](#json)                                           |
| TOML             | `*.toml`, `Pipfile`, `Cargo.lock`                                      | [TOML](#toml)                                           |
| YAML             | `*.yaml`, `*.yml`, `*.cff`                                             | [YAML](#yaml)                                           |
| Markdown         | `*.md`, `*.markdown`                                                   | [Markdown](#markdown)                                   |
| MDX              | `*.mdx`                                                                | [Markdown](#markdown)                                   |
| XML              | `*.xml`, `*.csproj`, `*.props`, `*.xaml`, `*.xsd`, `*.xslt`            | [XML](#xml)                                             |
| CSS              | `*.css`                                                                | [CSS](#css)                                             |
| Go               | `*.go`                                                                 | [Go](#go)                                               |
| Go modules       | `go.mod`                                                               | [Go modules](#go-modules)                               |
| C                | `*.c`                                                                  | [C and C++](#c-and-c)                                   |
| C++              | `*.cpp`, `*.cc`, `*.h`, `*.hpp`, `*.ino`                               | [C and C++](#c-and-c)                                   |
| Python           | `*.py`, `*.pyi`, `*.pyw`                                               | [Python and Starlark](#python-and-starlark)             |
| Starlark         | `*.bzl`, `*.bazel`, `*.star`, `BUILD`, `BUCK`, `WORKSPACE`, `Tiltfile` | [Python and Starlark](#python-and-starlark)             |
| Rust             | `*.rs`                                                                 | [Rust](#rust)                                           |
| TypeScript       | `*.ts`, `*.mts`, `*.cts`, `*.d.ts`, `*.tsx`                            | [TypeScript and JavaScript](#typescript-and-javascript) |
| JavaScript       | `*.js`, `*.mjs`, `*.cjs`, `*.jsx`                                      | [TypeScript and JavaScript](#typescript-and-javascript) |
| Java             | `*.java`                                                               | [Java](#java)                                           |
| C#               | `*.cs`                                                                 | [C#](#c)                                                |
| Kotlin           | `*.kt`, `*.kts`                                                        | [Kotlin](#kotlin)                                       |
| Swift            | `*.swift`                                                              | [Swift](#swift)                                         |
| Protocol Buffers | `*.proto`                                                              | [Protocol Buffers](#protocol-buffers)                   |
| GraphQL          | `*.graphql`, `*.graphqls`, `*.gql`                                     | [GraphQL](#graphql)                                     |
| HCL              | `*.tf` (Terraform), `*.tofu`, `*.tfvars`, `*.hcl`, `*.nomad`           | [HCL](#hcl)                                             |
| PHP              | `*.php`, `*.phtml`                                                     | [PHP](#php)                                             |
| Ruby             | `*.rb`, `*.rake`, `*.gemspec`, `Rakefile`, `Gemfile`                   | [Ruby](#ruby)                                           |
| Bash             | `*.sh`, `*.bash`, `*.bashrc`, `*.envrc`                                | [Shell](#shell)                                         |
| Makefile         | `Makefile`, `GNUmakefile`, `*.makefile`, `*.mk`, `*.mak`               | [Makefile](#makefile)                                   |
| Dart             | `*.dart`                                                               | [Dart](#dart)                                           |
| Dockerfile       | `Dockerfile`, `Containerfile`, `*.dockerfile`                          | [Dockerfile](#dockerfile)                               |
| Prisma           | `*.prisma`                                                             | [Prisma](#prisma)                                       |
| SQL              | `*.sql`, `*.mysql`, `*.udf`, `*.viw`                                   | [SQL](#sql)                                             |
| Dotenv           | `.env`, `*.env`, `.env.*`, `.env-*`, `.env_*`                          | [Dotenv](#dotenv)                                       |

<!-- </block> -->

- All other file names, variants (`Makefile.am`, `Dockerfile-dev`), and copy suffixes (`config.toml.example`) for these
  languages have the same symbols ([Language detection](cli.md#language-detection)).
- Files mapped with `-E` inherit that language's symbols (e.g. `-E sarif=json` enables `report.sarif#/version`).
- Targeting a file without symbol support stops the run.

## Writing a path

Paths use [RFC 6901](https://www.rfc-editor.org/rfc/rfc6901) (JSON Pointer): `/` separates keys
(`#/dependencies/inngest`), 0-based indices pick array items (`#/files/0`).

Escape special characters in keys (e.g. `@types/node` -> `#/dependencies/@types~1node`):

| Character | Escape | Why                 |
|-----------|--------|---------------------|
| `/`       | `~1`   | separates keys      |
| `~`       | `~0`   | starts an escape    |
| `,`       | `%2C`  | separates targets   |
| `%`       | `%25`  | starts an escape    |

## Picking an item by a key's value

Use a **filter** (`~[key=value]`) to select an item by value instead of brittle array index:

```yaml
services:
  - name: web
    port: 8080
  - name: worker
    port: 9090
```

| Path                             | Points at |
|----------------------------------|-----------|
| `#/services/1/port`              | `9090`    |
| `#/services/~[name=worker]/port` | `9090`    |

- **Unique match required:** 0 or >1 matches fail (`no item matches ~[name=db]`, `2 items match ~[name=web], at 2:5, 6:5`).
  Missing parent paths fail on the parent (`/servics not found`).
- **Value matching:** compares decoded symbol values (`~[port=8080]` matches `8080` and `"8080"`).
- **Nested keys:** use `/` inside a filter key (`~[metadata/name=api]`, `~[spec/containers/0/name=web]`). Without `/`,
  only direct children are checked.
- **Compound filters:** chain brackets for AND (`~[kind=Rollout][metadata/name=api]`). Repeated matching keys inside one
  item count once.
- **Works on maps, lists, multi-doc YAML, and sibling blocks:** `#/~[name=x]` matches `{"a": {"name": "x"}}`, `#/~[name=web]`
  works at root, multiple filters can be chained, and subsequent path segments stay scoped to the matched item (e.g.
  `#/resource/aws_security_group/web/~[from_port=443]/to_port` in HCL).
- **Errors:** an unreadable path in the matched item or at/above any condition key stops the run; unreadable paths in
  non-matching items are ignored.
- **Escaping:** value runs from the first `=` to the closing `]` (`~[k=a=b]c]` works). Use `%5D` for `]` before `[`,
  `%3D` for `=` in a key, and normal key escapes (`~1` for `/`, `%2C` for `,`, e.g.
  `~[apiVersion=argoproj.io~1v1alpha1]`).
- **Literal keys:** `[python]` needs no escape; keys starting with `~[` escape `~` as `~0[`.

## When a path does not resolve

- **Missing key:** violation with suggestions (`symbol not found; did you mean: /version`).
- **Syntax error:** stops the run. In [programming languages](#programming-languages), and in other formats whose
  section says so, only paths near the error stop it.
- **Missing file or unsupported language:** stops the run.
- **Virtual blocks:** stricter — missing or duplicate keys stop the run too.

## JSON

Every key and every array item is a symbol:

```json
{
  "name": "app",
  "files": ["dist", "README.md"],
  "scripts": { "build": "tsc" }
}
```

| Path              | Points at       |
|-------------------|-----------------|
| `#/name`          | `"app"`         |
| `#/files`         | the whole array |
| `#/files/1`       | `"README.md"`   |
| `#/scripts/build` | `"tsc"`         |

- Root arrays use `#/0`, `#/1`, etc. Comments don't shift array indices.
- Comments are allowed in `.json` and `.jsonc`. Trailing commas and JSON5 syntax (unquoted keys in `*.json5`,
  `.babelrc`, `*.code-workspace`, `*.hujson`, etc.) stop symbol lookups (block tags still work).
- Duplicate keys fail as ambiguous (`ambiguous symbol, defined at 2:3, 5:3`).

## TOML

Every key, every table and every array item is a symbol. A path follows the keys, however the file writes them:

```python
# <block same-as="pyproject.toml#/project/version" same-as-pattern="\d+\.\d+\.\d+">
__version__ = "0.8.4"
# </block>
```

This works whether `pyproject.toml` has `version = "0.8.4"` under `[project]`, or `project.version = "0.8.4"` at the
top.

- Table headers and dotted keys merge: `[tool.ruff]` + `line-length = 88` and `tool.ruff.line-length = 88` both give
  `#/tool/ruff/line-length`.
- Quoted keys stay one segment: `"b.c" = 1` under `[a]` is `#/a/b.c`.
- `[[bin]]` array tables are 0-indexed (`#/bin/0/name`); intervening tables don't shift indices. Sub-tables
  (`[fruits.physical]`) attach to the preceding `[[fruits]]` entry (`#/fruits/0/physical`).
- Table paths span all chunks (`#/package` covers `[package]` and `[package.metadata.docs]`).
- Duplicate keys are invalid TOML and stop the run.

## YAML

Every key and every list item is a symbol. Block style and flow style give the same paths:

```yaml
jobs:
  test:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - run: cargo test
```

| Path                      | Points at        |
|---------------------------|------------------|
| `#/jobs/test/runs-on`     | `ubuntu-latest`  |
| `#/jobs/test/steps`       | the whole list   |
| `#/jobs/test/steps/1/run` | `cargo test`     |

- Strings decode quotes, escapes, and block scalars (`|`, `>`). Tags (`!!str`) and anchors (`&default`) are stripped.
  Empty values (`key:`) decode to `""`.
- Aliases (`*name`) aren't symbols (still occupy list indices); `<<` is a normal key.
- Sequence/mapping keys (`? [a, b]`) and their subtrees are skipped.
- Duplicate keys in one document are a violation.

Multi-document files (2+ non-empty documents) prefix paths with 0-based document index (`/0`, `/1`, ...); empty or
comment-only `---` docs don't count:

```yaml
apiVersion: v1
kind: Service
metadata:
  name: api
---
apiVersion: argoproj.io/v1alpha1
kind: Rollout
metadata:
  name: api
spec:
  replicas: 2
```

| Path                                                 | Points at                |
|------------------------------------------------------|--------------------------|
| `#/0/kind`                                           | `Service`                |
| `#/1/spec/replicas`                                  | `2`                      |
| `#/0`                                                | the whole first document |
| `#/~[kind=Rollout][metadata/name=api]/spec/replicas` | `2`                      |

## Markdown

Every section is a symbol. A section is a heading and everything up to the next heading of the same or a higher level.
Its path is the text of each heading it is under, then its own:

```markdown
# Guide

## Install

Run `cargo install blockwatch`.

### From source

Clone the repository.
```

| Path                          | Points at                                   |
|-------------------------------|---------------------------------------------|
| `#/Guide`                     | everything below `# Guide`                  |
| `#/Guide/Install`             | `Run …` and the whole `From source` section |
| `#/Guide/Install/From source` | `Clone the repository.`                     |

- Top `#` title is part of every path.
- Sections include subsections (`affects` covers the heading and all nested lines); `same-as` reads the body without the
  heading or surrounding blank lines.
- Headings strip inline formatting (``## The `--diff` flag`` -> `#/The --diff flag`).
- Setext headings (`===`, `---`) count; headings in code blocks, quotes, lists, or HTML blocks don't.
- Duplicate sibling headings under one parent fail; same heading under different parents is fine. Escape `/` as `~1`.
- `.mdx` follows the same rules (JSX text and `{expr}` in headings count: `## Red <Badge>new</Badge> {version}` ->
  `#/Red new version`; headings inside JSX don't). Invalid MDX stops the run.

## XML

Applies to `.xml`, MSBuild (`.csproj`, `.fsproj`, `.vbproj`, `.vcxproj`, `.props`, `.targets`), `.xaml`, `.xsd`,
`.xsl`, and `.xslt`. Elements form the path from root down; attributes use `@name`:

```xml
<project xmlns="http://maven.apache.org/POM/4.0.0">
  <version>1.4.2</version>
  <dependencies>
    <dependency>
      <artifactId>junit</artifactId>
      <version>5.10.0</version>
    </dependency>
    <dependency scope="test">
      <artifactId>guava</artifactId>
      <version>33.0.0-jre</version>
    </dependency>
  </dependencies>
  <description>
    Tools &amp; helpers
  </description>
</project>
```

| Path                                                 | Points at                       |
|------------------------------------------------------|---------------------------------|
| `#/project/version`                                  | `1.4.2`                         |
| `#/project/dependencies`                             | the whole element               |
| `#/project/dependencies/dependency/version`          | a violation: two elements match |
| `#/project/dependencies/~[artifactId=guava]/version` | `33.0.0-jre`                    |
| `#/project/dependencies/~[artifactId=guava]/@scope`  | `test`                          |
| `#/project/description`                              | `Tools & helpers`               |

- **Sibling elements with the same name** fail as ambiguous; pick one with a [filter](#picking-an-item-by-a-keys-value)
  by child element or attribute (e.g. `#/Project/ItemGroup/~[@Include=Serilog]/@Version`). Numeric indices don't work.
- **Prefixes & case:** preserved literally (`#/manifest/application/@android:name`); `xmlns` attributes aren't symbols.
- **Values:** leaf elements decode entities/char refs, keep CDATA, skip comments, and trim outer whitespace (`<a/>` ->
  `""`). Elements with children return raw source with tags. Attributes decode entities and normalize tabs/newlines to
  spaces (keeping outer whitespace).
- **Spans:** elements cover start-to-end tags; attributes cover `name="value"`. XML declarations, DOCTYPE, comments, and
  processing instructions aren't symbols.
- **Errors:** DOCTYPE entities and forbidden char refs (`&#0;`) stop their path. Any syntax error, empty file, DOCTYPE
  without space before `]`, or processing instruction with data inside an element stops the run.

## CSS

Rules, block at-rules (`@media`, `@supports`, `@layer`, `@container`, `@font-face`, `@theme`, etc.), and declarations
are symbols. Paths go from outer selector/at-rule down to property:

```css
:root {
  --brand: #5097ba;
  --gap: 8px !important;
}

.dark { --brand: #ffffff; }

@media (max-width: 768px) {
  .card { padding: 4px; }
}

.card {
  display: -webkit-box;
  display: flex;
  content: "a\"b";
  &:hover { color: blue; }
}

h1, h2 { margin: 0; }

@keyframes spin { to { rotate: 1turn; } }
```

| Path                                        | Points at                                 |
|---------------------------------------------|-------------------------------------------|
| `#/:root/--brand`                           | `#5097ba`                                 |
| `#/:root/--gap`                             | `8px`, without `!important`               |
| `#/.dark/--brand`                           | `#ffffff`                                 |
| `#/--brand`                                 | not found: a property needs its rule      |
| `#/@media (max-width: 768px)/.card/padding` | `4px`                                     |
| `#/.card/padding`                           | not found: only the `@media` rule sets it |
| `#/.card/display`                           | a violation: it is set twice              |
| `#/.card/content`                           | `a"b`                                     |
| `#/.card/&:hover/color`                     | `blue`                                    |
| `#/.card`                                   | the whole rule                            |
| `#/h1%2C h2/margin`                         | `0`                                       |
| `#/@keyframes spin/to/rotate`               | `1turn`                                   |

- **Segments:** selectors/at-rules strip comments and collapse whitespace (`.card  >  a` -> `#/.card > a`). Selector
  lists are one segment (`h1, h2` -> `#/h1%2C h2`). Escape `~` (`~0`), `/` (`~1`), `,` (`%2C`). Case-sensitive; no
  numeric indices.
- **Full path required:** properties require their enclosing rule (`#/:root/--brand`, not `#/--brand`).
- **Duplicates:** repeated selectors or properties (e.g. CSS fallbacks) fail as ambiguous; wrap the target in a block.
- **Values:** trimmed of outer whitespace, outer comments, and trailing `!important`. Single-string values decode
  (`"a\"b"` -> `a"b`); multi-token values stay raw (`"Inter", sans-serif`).
- **Not symbols:** blockless at-rules (`@import`), HTML `<style>`, `.scss`, `.sass`, `.less`.
- **Error recovery:** skipped CSS regions (e.g. IE `*zoom: 1`, stray `}`) stop only paths using words from that region.

## Programming languages

These rules are the same for every programming language. The section of each language lists its symbols and says where
it differs.

A path follows the names in the code, from the outside in:

| Symbol             | Path                            |
|--------------------|---------------------------------|
| A top-level name   | `consts.go#/MaxPorts`           |
| A member of a type | `Config.java#/Config/MAX_PORTS` |

- **With a value**, such as a constant, a symbol points at the value as written: `20 * 1024` stays `20 * 1024`. Two
  things change: a string loses its quotes and escapes, and `(32)` becomes `32`. To compare part of a value, use
  `same-as-pattern`.
- **Without a value**, such as a function or a type, it points at the whole definition: keywords and attributes
  included, comments above it left out.
- **A name defined twice** fails as ambiguous.
- **A syntax error** stops only the paths near it, and those with a name from the text that the parser skipped. The name
  of a namespace doesn't count: `Foo(app::x)` in that text stops `#/app/x`, but not `#/app/y`. A string that can't be
  decoded stops its own path.

## Go

```go
const ExprStatusBits = 4

type Mode int

const (
    DNSPortsMax = 8
    ModeA Mode = iota
    ModeB
)

var Name, Port = "web", 8080

type Server struct {
    *sync.Mutex
    Port int `json:"port"`
}

type Store interface {
    Get(key string) error
}

var Limits = map[string]int{"slug": 40}

var Default = &Config{TLS: TLS{Cert: "a.pem"}}

func Helper() {}
```

| Path                 | Points at                              |
|----------------------|----------------------------------------|
| `#/ExprStatusBits`   | `4`                                    |
| `#/DNSPortsMax`      | `8`                                    |
| `#/Mode`             | `type Mode int`, without its constants |
| `#/Mode/ModeA`       | `iota`, as does `#/ModeA`              |
| `#/Mode/ModeB`       | `ModeB`, its line, as it has no value  |
| `#/Port`             | `8080`                                 |
| `#/Server`           | the whole struct, without its methods  |
| `#/Server/Port`      | ``Port int `json:"port"` ``            |
| `#/Server/Mutex`     | `*sync.Mutex`                          |
| `#/Store/Get`        | `Get(key string) error`                |
| `#/Limits`           | the whole map, as written              |
| `#/Limits/slug`      | `40`                                   |
| `#/Default/TLS/Cert` | `a.pem`                                |
| `#/Helper`           | the whole function                     |

- Grouped `const ( ... )` / `var ( ... )` items cover only their own line; standalone declarations include `const`/`var`.
- **Struct fields:** an embedded field has the name of its type: `*sync.Mutex` is `Mutex`. In `X, Y int`, both names
  point at the whole line. A nested `struct{ ... }` is one field, without paths for the fields in it.
- **Field tags** don't change a path. `same-as-format = 'flat'` matches `SizeBytes` with `size_bytes`. When the names
  differ more, compare the tags with a [pattern](examples/shared-values.md#types-shared-with-the-frontend).
- **Interface methods** are symbols, but embedded interfaces and type unions (`~int | string`) aren't. So a comparison
  of `interface { io.Closer; Get() }` checks `Get`, but not the methods of `io.Closer`.
- **Constants of a type:** a constant is also a member of its type when the same file defines the type. Its line must
  write the type (`ModeA Mode = iota`) or repeat a line that does (`ModeB`). `Blue = Mode(3)` is only `#/Blue`. So
  [`same-as-symbols="paths"`](validators/same-as.md#compare-symbol-paths) on `#/Mode` compares the constants. When their
  names repeat the type, `same-as-pattern = '^/(?:Mode)?(?P<value>\w+)$'` matches `ModeRed` with `Red`.
- `#/Mode` doesn't cover the constants, so a change to one doesn't count as a change to `#/Mode`: `affects` on it
  doesn't fire, and `--only-changed` skips a block with that target. To compare the constants, run without
  `--only-changed`.
- A syntax error in a `const` group stops the paths of the whole group under the type (`#/Mode/ModeA`), but not
  `#/ModeA`.
- **Keys of map and struct literals:** symbols at any depth, on top-level variables. A key can be a string
  (`#/Limits/slug`), a decimal integer (`#/Codes/404`) or a name (`#/Default/TLS`). A name is kept as written, even when
  it is a constant: `map[Mode]string{Red: "r"}` gives `#/Labels/Red`.
- **Keys without a path:** `http.StatusOK`, `0x10`, `'a'` and other expressions, a key in parentheses, and a string that
  isn't UTF-8 text. A comparison doesn't check them. Nothing inside a slice, an array, a call or a literal in
  parentheses has a path either.
- **Limit:** in `map[string][]string{"a": {0: "x"}}`, the inner slice leaves out its type, so its index gets a path
  (`/a/0`). Write `[]string{0: "x"}` to avoid it.
- Positional values: `var x, y = f()` leaves both without a value. Types are stripped (`const X Mode = 3` -> `3`).
- Strings decode Go escapes (`"\xc3\xa9"` -> `é`); raw strings strip `\r`; runes (`'r'`) stay raw; non-UTF-8 strings
  stop the run.
- **Parser limit (`tree-sitter-go`):** a value in `new`, such as `new(3)` (Go 1.26), is read as a syntax error. So a path
  to a definition that uses it stops the run, and so does a comparison of the whole file. Use a named block instead. See
  [#200](https://github.com/mennanov/blockwatch/issues/200).
- Not symbols: `func init`, `_`, and methods such as `func (s *Server) Start()`. So `same-as-symbols` on a struct
  compares only its fields.

## Go modules

```go-mod
module example.com/app

go 1.27

toolchain go1.27.4

require golang.org/x/sync v0.8.0

require (
    github.com/pkg/errors v0.9.1 // indirect
    golang.org/x/mod v0.21.0
)
```

| Path                                | Points at         |
|-------------------------------------|-------------------|
| `#/module`                          | `example.com/app` |
| `#/go`                              | `1.27`            |
| `#/toolchain`                       | `go1.27.4`        |
| `#/require/golang.org~1x~1sync`     | `v0.8.0`          |
| `#/require/github.com~1pkg~1errors` | `v0.9.1`          |

- Applies only to `go.mod` (not `go.sum`, `go.work`, `go.work.sum`).
- Symbols: `module`, `go`, `toolchain`, and `require` entries (not `replace`, `exclude`, `retract`, `tool`, `godebug`,
  `ignore`).
- Module paths are one segment with `/` escaped as `~1` (`#/require/golang.org~1x~1mod`).
- `require ( ... )` entries cover only their line; comments (`// indirect`) aren't part of the span. Only `//` comments
  are parsed (not `/* */`).
- Quoted tokens decode Go string escapes (invalid escapes / non-UTF-8 stop the run). Duplicate `require` entries fail.
- A syntax error stops only the paths near it. An unclosed `require (` stops every requirement from there on.
- Parser limit (`tree-sitter-gomod-orchard`): unquoted 1-char tokens like `module m` fail as syntax errors.

## C and C++

```c
#define DNS_PORTS_MAX 8
#define FLAGS (1u << 4) // bits
#define NAME "ab" "cd"

static const int Retries = 3;

enum color { RED, GREEN = 2 };

typedef enum throttle_mode { THROTTLE_A } throttle_mode_t;

struct server {
  int port;
  char *host, *path;
  union { int fd; void *handle; };
};

int helper(void) { return 0; }
```

| Path                | Points at                                        |
|---------------------|--------------------------------------------------|
| `#/DNS_PORTS_MAX`   | `8`                                              |
| `#/FLAGS`           | `1u << 4`                                        |
| `#/NAME`            | `abcd`                                           |
| `#/Retries`         | `3`                                              |
| `#/color`           | the whole enum                                   |
| `#/color/RED`       | `RED`, as does `#/RED`. It has no value          |
| `#/color/GREEN`     | `2`, as does `#/GREEN`                           |
| `#/throttle_mode_t` | the whole `typedef`, as does `#/throttle_mode`   |
| `#/server`          | the whole struct                                 |
| `#/server/port`     | `int port;`                                      |
| `#/server/host`     | `*host`                                          |
| `#/server/fd`       | `int fd;`                                        |
| `#/helper`          | the whole function                               |

- **Macros:** symbols everywhere (even inside `#if` or functions). A macro in a namespace or a type is top-level too.
  Multi-line bodies keep backslashes; `#define FOO_H` -> `""`; function-like macros have no value. Macros defined in
  multiple `#if` branches fail as duplicates. Inline `/* */` comments inside a macro (`#define X 1 /* c */ + 2`) stop
  that macro (trailing comments work).
- **Namespaces:** each part of the name starts the path: `kMax` in `namespace app::net { ... }` is `#/app/net/kMax`. An
  inline namespace counts too. The names in a namespace without a name belong to the level around it (`#/kMax`). A
  namespace isn't a symbol itself (`#/app` isn't found).
- **Members:** the fields, nested types and aliases of a struct, union or class, private ones too: `#/Widget/Part/size`.
  A field with a default value points at the value: `5` for `static constexpr int kMax = 5;`. Methods aren't symbols, so
  [`same-as-symbols="paths"`](validators/same-as.md#compare-symbol-paths) on `#/server` compares only the data.
- **Types without a name:** the fields of an unnamed `union` or `struct` belong to the type around it (`#/server/fd`).
  With a field name, as in `struct { int x; } pos;`, only the field is a symbol (`#/server/pos`).
- **A type and a variable with one name:** `struct addr { ... } addr;` is one symbol, `#/addr`, in a type too.
- **Macros in a type:** the parser (`tree-sitter-c`, `tree-sitter-cpp`) can't expand them. A macro such as `Q_OBJECT`,
  or `GUARDED_BY(mu)` after a field, can be a syntax error. Then a path to the type or to that field fails. The fields
  that a macro adds have no path. In `struct { int x; } PACKED;`, the parser takes `PACKED` for the name of a field, so
  `x` has no path. `__attribute__((packed))` works.
- **Macros next to the name of a type:** `class API Foo { ... }` is `#/Foo`, with its members. The macro is ignored, also
  with arguments (`struct ALIGN(16) Vec`), after the name (`struct Table FINAL`), or next to another one. When both words
  could be the name, the macro is the one in capital letters, or the one that starts with `__`. Five limits:
  - When both words are in capitals, the first one is the macro. So `class JSON FINAL { ... }` is `#/FINAL`.
  - A macro in lowercase isn't found before the name of an `enum` or an empty type, as `enum api Mode { DEV };` looks
    like the variable `Mode` of the type `enum api`.
  - An empty `struct` or `union` needs its macro in capitals before the name. The parser takes `FINAL` and `Foo` for
    variables in `struct Table FINAL {};` and `struct __packed Foo {};`.
  - A variable of a type in capitals can look like a type. `enum MODE m{DEV};` and `struct RECT r{};` are read as a type
    with the macro `MODE` or `RECT`. Write `MODE m{DEV};` or `struct RECT r = {};` instead.
  - `struct API Foo;` is a variable `Foo`, as in `struct tm now;`. When the file defines `Foo` too, `#/Foo` fails as
    ambiguous. `class API Foo;` works.
- **Enums:** a constant of a plain `enum` has two paths, `#/color/RED` and `#/RED`. A constant of an `enum class` has
  only `#/Mode/Dev`, and one of an enum without a name only `#/RED`. In a class, a constant has one path:
  `#/Widget/Color/RED`, or `#/Widget/RED` when the enum has no name. So `same-as-symbols="paths"` on `#/color` compares
  the constants. When their names repeat the type, `same-as-pattern = '^/(?:COLOR_)?(?P<value>\w+)$'` matches
  `COLOR_RED` with `RED`.
- **Types in a `typedef` or `using`:** the members sit under each name of the type (`#/throttle_mode_t/THROTTLE_A`), but
  not under a pointer to it (`*throttle_mode_ptr`).
- **`#if` in a type:** the members of every branch count. One defined in two branches fails as a duplicate.
- **`#define` inside an enum:** the parser can't read it. The macro has no path. A path to the enum, or to the constant
  after the macro, can fail with a syntax error. To avoid both, move the macro out of the enum.
- **Declarations:** in `int a = 1, b = 2;`, each name covers its own declarator, in a type too. `template <...>` and
  `extern "C"` are included; `extern "C" { ... }` adds nothing to a path.
- **Strings:** decode C escapes and join adjacent literals; `R"(...)"` normalizes `\r\n` to `\n`; `L`/`u`/`U` strings
  and char literals stay raw.
- **Not symbols:** prototypes, `extern` declarations, namespaces, methods, constructors, operators, `friend`
  declarations, `Foo::bar`, and a macro call with a body, such as `TEST(Suite, Case) { ... }`.

## Python and Starlark

```python
PYTHON_VERSION = "3.12"
TIMEOUT: Final[int] = 30
A = B = 5

if TYPE_CHECKING:
    MODE = "check"
else:
    MODE = "run"

class Color(StrEnum):
    RED = "red"

@dataclass
class Point:
    label: str
    x: int = 0

    def move(self):
        pass

PRESETS: dict[str, str] = {
    "fast-mode": "fast",
}

def load(path):
    return path
```

| Path                    | Points at                               |
|-------------------------|-----------------------------------------|
| `#/PYTHON_VERSION`      | `3.12`                                  |
| `#/TIMEOUT`             | `30`                                    |
| `#/B`                   | `5`, as does `#/A`                      |
| `#/MODE`                | a violation, as `MODE` is defined twice |
| `#/Color/RED`           | `red`                                   |
| `#/Point`               | the whole class, `@dataclass` included  |
| `#/Point/label`         | `label: str`, as it has no default      |
| `#/Point/x`             | `0`                                     |
| `#/Point/move`          | the whole method                        |
| `#/PRESETS`             | the whole dict, as written              |
| `#/PRESETS/fast-mode`   | `fast`                                  |
| `#/load`                | the whole function                      |

- **Class members:** class attributes, annotated fields, `Enum` members, methods, type aliases, and nested classes at
  any depth (`#/Outer/Inner/X`). Local names and `self.x = 1` aren't symbols.
- **Dict literals:** string keys at any depth on top-level and class dicts (`#/PRESETS/fast-mode`, `#/CONFIG/db/host`).
  Keys decode like strings and escape per [Writing a path](#writing-a-path). Bytes, f-strings with fields, non-string
  keys, `**other`, dict comprehensions, and sets are skipped.
- **Control flow:** `if`/`try`/`with` bodies at module or class level count (duplicate names across branches or
  `@property` + setter fail); `for`/`while`/`match` don't.
- **Assignments & decorators:** `A = B = 5` spans both names (`A = B = {"k": 1}` exposes `#/A/k` and `#/B/k`); `X: int`
  has no value; `X += ...` is ignored; decorators are included.
- **Strings:** decode Python escapes (unknown escapes like `\d` stay raw); raw strings and fieldless f-strings decode;
  f-strings with fields and bytes stay raw; `\N{...}` and invalid escapes (`"\x4"`) stop their path.
- **Starlark (`BUILD`, `.bzl`):** same rules (including dict keys); rule calls like `cc_library(...)` aren't symbols.
- **Not symbols:** imports, `as` targets, unpacking (`a, b = 1, 2`), `obj.x = 1`, `_`. `type Pair[T] = ...` is a symbol
  with no value.
- **Errors:** syntax errors stop only the affected member/entry and its enclosing class/dict.

## Rust

```rust
pub(crate) const MAX_MESSAGE_SIZE: usize = 20 * 1024 * 1024;
static NAMES: [&str; 2] = ["a", "b"];

#[cfg(unix)]
const PLATFORM: &str = "unix";
#[cfg(windows)]
const PLATFORM: &str = "windows";

#[derive(Debug)]
pub enum LogLevel {
    Error = 1,
    #[serde(rename = "warn")]
    Warning,
    Remote { port: u16 },
}

pub struct Config {
    /// The name to show.
    #[serde(default)]
    pub name: String,
    r#type: u8,
}

impl Config {
    pub const MAX_PORTS: u8 = 8;
    pub fn new() -> Self { todo!() }
}

trait Named {
    const LIMIT: u8 = 3;
    fn label(&self) -> String;
}

mod limits {
    pub const MAX: u8 = 5;
}

fn run() {}
```

| Path                 | Points at                                     |
|----------------------|-----------------------------------------------|
| `#/MAX_MESSAGE_SIZE` | `20 * 1024 * 1024`                            |
| `#/NAMES`            | `["a", "b"]`                                  |
| `#/PLATFORM`         | a violation, as `PLATFORM` is defined twice   |
| `#/LogLevel`         | the whole enum, `#[derive(Debug)]` included   |
| `#/LogLevel/Error`   | `1`                                           |
| `#/LogLevel/Warning` | `#[serde(rename = "warn")]` and `Warning`     |
| `#/LogLevel/Remote`  | `Remote { port: u16 }`                        |
| `#/Config/name`      | `#[serde(default)]` and `pub name: String`    |
| `#/Config/type`      | `r#type: u8`                                  |
| `#/Config/MAX_PORTS` | `8`                                           |
| `#/Named/LIMIT`      | `3`                                           |
| `#/Named/label`      | `fn label(&self) -> String;`                  |
| `#/limits/MAX`       | `5`                                           |
| `#/run`              | the whole function                            |

- **Symbols:** `const`, `static`, `fn`, `struct`/`enum`/`type`, `trait`, `macro_rules!`, and inline `mod foo { ... }`.
  Types are stripped (`const X: u8 = 3` -> `3`).
- **Modules:** the items of an inline module sit under it, in test modules too (`#/tests/PORT`). `mod file;` isn't a
  symbol, as its items are in another file.
- **Members:** enum variants, the named fields of structs and unions, and the constants, types and functions of traits.
  A variant's value is its discriminant, if written. So
  [`same-as-symbols="paths"`](validators/same-as.md#compare-symbol-paths) on an enum compares its variants, even when
  some have fields.
- **`impl` blocks:** the constants in a type's own `impl` are members of the type, even when another file defines it.
  Functions aren't symbols, so `same-as-symbols` compares only fields or variants, and constants. To leave the constants
  out, add `same-as-pattern = '^/\w*[a-z]\w*$'`, which keeps the names that have a lowercase letter. Don't use it on a
  type with a variant such as `V1` or `OK`: it would skip that variant too. Nothing in a trait's `impl`
  (`impl Named for Config`) is a symbol, nor in an `impl` for a type such as `fmt::Error` or `dyn Named`. A syntax
  error between the items of an `impl` stops a comparison of its type.
- **Changes in an `impl`:** `#/Config` covers only the type itself. When only a constant in an `impl` changes, `affects`
  on `#/Config` doesn't fire, and `--only-changed` skips the block.
- **Raw names:** lose their `r#` (`r#type` is `#/Config/type`). A `#[serde(rename = "...")]` doesn't change a path.
- **Spans:** include attributes (`#[cfg(...)]`), exclude doc comments.
- **Strings:** decode Rust escapes (`"\u{e9}"` -> `é`) and line-continuation whitespace; raw strings decode; byte/C
  strings and chars stay raw.
- **Not symbols:** tuple fields, the fields of a variant, `use`, `extern`, `const _`, macro-generated items
  (`lazy_static!`).

## TypeScript and JavaScript

```ts
export const MAX_RETRIES = 5;
const MODE = "dev" as const;
const A = 1, B = 2;

export const LIMITS = {
  SLUG: 40,
  "branch-name": 100,
} as const;

@sealed
export class Point {
  static readonly ORIGIN = 0;
  constructor(public readonly x: number) {}
  distance() { return this.x; }
}

export enum Status {
  OPEN = "open",
  PENDING,
}

export interface Options {
  readonly retries?: number;
}

export namespace Api {
  export const VERSION = "1.0";
}

type Mode = "dev" | "prod";

function normalize(text: string): string {
  return text;
}
```

| Path                   | Points at                           |
|------------------------|-------------------------------------|
| `#/MAX_RETRIES`        | `5`                                 |
| `#/MODE`               | `dev`                               |
| `#/B`                  | `2`, and covers only `B = 2`        |
| `#/LIMITS`             | the whole object, as written        |
| `#/LIMITS/SLUG`        | `40`                                |
| `#/LIMITS/branch-name` | `100`                               |
| `#/Point`              | the whole class, `@sealed` included |
| `#/Point/ORIGIN`       | `0`                                 |
| `#/Point/x`            | `public readonly x: number`         |
| `#/Point/distance`     | the whole method                    |
| `#/Status/OPEN`        | `open`                              |
| `#/Status/PENDING`     | `PENDING`, as it has no value       |
| `#/Options/retries`    | `readonly retries?: number`         |
| `#/Api/VERSION`        | `1.0`                               |
| `#/Mode`               | the whole type                      |
| `#/normalize`          | the whole function                  |

- **Top-level:** `const`/`let`/`var`, functions (including `export default function main()`), classes, enums,
  interfaces, type aliases, namespaces (dotted `namespace A.B` nests as `#/A/B/...`).
- **Object literals:** properties, methods, getters, setters, shorthand `{ PORT }`, and decimal integer keys (up to
  `2^53 - 1`) at any depth on variables, class fields, and param defaults. String keys decode and escape per
  [Writing a path](#writing-a-path). Non-decimal numbers (`0x10`, `1_000`, `1.5`, `1e2`, `1n`), computed `[key]`, and
  `...spread` are skipped.
- **Members:** class fields, `#private` (`#/Box/%23secret`), getters/setters (same name = duplicate), methods, abstract
  methods, TS constructor parameter properties (`public`/`private`/`protected`/`readonly`/`override`). `constructor`,
  overload signatures, index signatures, and `static {}` aren't symbols.
- **Type wrappers stripped:** `as const`, `satisfies T`, `<T>x`, `x!` unwrap to the value (and still expose object/class
  members).
- **Overloads & ambient declarations:** functions/methods with overloads use the implementation (bodyless interface or
  abstract overloads fail as duplicates). `declare const`/`function`/`module`/`global` aren't symbols; `declare class`/
  `enum`/`namespace` (and members with bodies) are.
- **Strings:** decode JS escapes (`"\uD83D\uDE00"` -> `😀`) and fieldless templates; templates with `${...}` and tagged
  templates stay raw; legacy escapes (`\07`) stop their path.
- **Not symbols:** imports, `export { ... }`, destructuring, `module.exports`, anonymous `export default`, `_`.
- **Errors:** syntax errors stop only the affected member/property and its enclosing type/namespace/object.

## Java

```java
public class Config {
    @Native
    public static final int MAX_RETRIES = 20 * 1024;
    static final String QUERY = """
        SELECT *
        FROM t
        """;

    void run() {}
    void run(int times) {}

    enum Mode { RED, GREEN }

    static class Limits {
        static final long ID = 0x10L;
    }
}
```

| Path                   | Points at                                     |
|------------------------|-----------------------------------------------|
| `#/Config`             | the whole class                               |
| `#/Config/MAX_RETRIES` | `20 * 1024`                                   |
| `#/Config/QUERY`       | `SELECT *` and `FROM t`, on two lines         |
| `#/Config/run`         | a violation, as `run` is defined twice        |
| `#/Config/Mode/GREEN`  | `GREEN`, as it has no value                   |
| `#/Config/Limits/ID`   | `0x10L`                                       |

- **Symbols:** types and all nested members — fields, methods (including bodyless interface methods), enum constants,
  annotation elements (`default` is the value), nested types (`#/Config/Limits/ID`), and Java 25 top-level methods/
  fields (`#/main`).
- **Duplicates:** overloads and same-name field/method pairs (`name` + `name()`) fail as ambiguous.
- **Spans:** include annotations, exclude Javadoc. Multi-declarators (`int a = 1, b = 2;`) cover only their own part.
- **Strings:** decode Java escapes and text-block indentation; chars (`'a'`) and string templates stay raw; `\u005c`
  stops its path.
- **Not symbols:** constructors, initializers, record components (explicit record accessors are methods), local/anonymous
  classes, enum-constant body members.
- **Errors:** syntax errors stop only the affected member and enclosing types.

## C\#

```csharp
namespace Acme.Billing;

public class Config
{
    [Obsolete]
    public const int MaxRetries = 20 * 1024;
    public static readonly string Query = """
        SELECT *
        FROM t
        """;
    public string Name { get; set; } = "default";
    public static string Url => $"https://{Host}/x";

    void Run() {}
    void Run(int times) {}

    public enum Mode { Red = 1, Green }

    class Limits { const long Id = 0x10L; }
}
```

| Path                               | Points at                              |
|------------------------------------|----------------------------------------|
| `#/Acme/Billing/Config`            | the whole class                        |
| `#/Acme/Billing/Config/MaxRetries` | `20 * 1024`                            |
| `#/Acme/Billing/Config/Query`      | `SELECT *` and `FROM t`, on two lines  |
| `#/Acme/Billing/Config/Name`       | `default`                              |
| `#/Acme/Billing/Config/Url`        | `$"https://{Host}/x"`, as written      |
| `#/Acme/Billing/Config/Run`        | a violation, as `Run` is defined twice |
| `#/Acme/Billing/Config/Mode/Green` | `Green`, as it has no value            |
| `#/Acme/Billing/Config/Limits/Id`  | `0x10L`                                |

- **Namespaces:** prefix the path (`namespace Acme.Billing;` -> `#/Acme/Billing/Config`), but aren't symbols themselves
  (`#/Acme/Billing` isn't found). Types outside namespaces start at root (`#/Config`).
- **Symbols:** classes, structs, interfaces, enums, records, delegates, and all nested members (fields, constants,
  properties, methods, events, enum members, nested types). Names keep `@` (`#/Config/@switch`).
- **Property values:** initializer (`X { get; set; } = v;`) or expression body (`X => v;`). Methods have no value even
  with `=> v`.
- **Duplicates:** overloads, `#if`/`#else` branches (preprocessor directives are flattened), and `Cache` + `Cache<T>`
  fail as ambiguous (unique members inside one of them still resolve).
- **Spans:** include attributes, exclude `///` comments. Multi-declarators (`int a = 1, b = 2;`) cover their own part.
- **Strings:** decode C# escapes, verbatim `@"..."`, raw `"""..."""` (stripping closing-quote indent), and holeless
  `$"v1"`. Interpolated strings with holes, `"abc"u8`, and chars stay raw. Invalid escapes or raw-string indentation
  stop their path.
- **Not symbols:** constructors, finalizers, indexers, operators, explicit interface implementations, record parameters
  (body properties work), top-level statements.
- **Errors:** syntax errors stop only the affected member and enclosing types.

## Kotlin

```kotlin
const val MAX_RETRIES = 20 * 1024

data class Config(val timeout: Int = 30, val name: String) {
    @JvmField
    val url = "https://example.com"

    fun run() {}
    fun run(times: Int) {}

    companion object {
        const val ORIGIN = 0
    }

    enum class Mode { RED, GREEN }
}
```

| Path                  | Points at                                  |
|-----------------------|--------------------------------------------|
| `#/MAX_RETRIES`       | `20 * 1024`                                |
| `#/Config`            | the whole class                            |
| `#/Config/timeout`    | `30`                                       |
| `#/Config/name`       | `val name: String`, as it has no default   |
| `#/Config/url`        | `https://example.com`                      |
| `#/Config/run`        | a violation, as `run` is defined twice     |
| `#/Config/ORIGIN`     | `0`                                        |
| `#/Config/Mode/GREEN` | `GREEN`, as it has no value                |

- **Symbols:** top-level properties, functions, types, type aliases, and all type members (properties, functions, enum
  entries, nested types, `val`/`var` constructor params, companion object members directly under the class — even named
  `companion object Builder` -> `#/Config/ORIGIN`). Backticks are stripped from names.
- **Property values:** initializer or `get() = v` (`by lazy { ... }` and block-body getters have no value).
- **Duplicates:** overloads, same-name property/function pairs, and extension functions sharing a name
  (`Foo.toDto` + `Bar.toDto`) fail as ambiguous.
- **Spans:** include annotations (except a top-of-file annotation with arguments on its own line before an un-modified
  `fun`/`val`), exclude KDoc.
- **Strings:** decode Kotlin escapes and raw `"""..."""` (LF line endings); template strings (`"$major"`) and chars stay
  raw; invalid escapes (`"\q"`) stop their path.
- **Not symbols:** constructors, `init`, companion object itself, locals, enum-entry body members, `.kts` DSL calls
  (`plugins { ... }`).
- **Errors & parser limits:** syntax errors stop only the affected member and enclosing types. Context parameters,
  `$$"..."` strings, and single-line class bodies with a property (`class A { val x = 1 }`) fail to parse.

## Swift

```swift
public let maxRetries = 20 * 1024

struct Config {
    static let timeout = 30
    var name: String
    var ready: Bool { timeout > 0 }

    func run() {}
    func run(times: Int) {}

    enum Mode: String {
        case red = "r", green
    }
}

extension Config {
    static let url = "https://example.com"
}
```

| Path                  | Points at                                  |
|-----------------------|--------------------------------------------|
| `#/maxRetries`        | `20 * 1024`                                |
| `#/Config`            | the whole struct, without its extension    |
| `#/Config/timeout`    | `30`                                       |
| `#/Config/name`       | `var name: String`, as it has no value     |
| `#/Config/ready`      | `timeout > 0`                              |
| `#/Config/run`        | a violation, as `run` is defined twice     |
| `#/Config/Mode/red`   | `r`                                        |
| `#/Config/Mode/green` | `green`, as its raw value is implicit      |
| `#/Config/url`        | `https://example.com`                      |

- **Symbols:** top-level properties, functions, types (including protocols), type aliases, macros, and all type members
  (properties, functions, enum cases, associated types, nested types). Backticks are stripped.
- **Extensions:** members sit under the extended type (`extension Outer.Inner` -> `#/Outer/Inner/...`,
  `extension Swift.String` -> `#/Swift/String/...`). Extensions of unnamed types (`extension [Int]`) have no symbols.
- **Values:** property initializer or `{ v }` / `{ return v }` (multi-statement, `get`/`set`, or non-expression bodies
  have no value). Enum cases take explicit raw values (`= v`) only.
- **Duplicates:** overloads, same-name property/function pairs, `#if`/`#else` copies, and protocol requirement +
  extension default fail as ambiguous.
- **Spans:** include attributes, exclude doc comments. In `let a = 1, b = 2` / `case a = 1, b`, `#/a` includes the
  leading keyword/attributes and `#/b` covers `b = 2`.
- **Strings:** decode Swift escapes, raw `#"..."#` (`\#n`), and multi-line indent (LF line endings). Interpolated
  strings (`"\(major)"`) and regexes stay raw. Invalid escapes (`"\u{D800}"`) stop their path.
- **Not symbols:** `init`, `deinit`, `subscript`, operators, precedence groups, extensions themselves, locals, top-level
  statements.
- **Errors & parser limits:** syntax errors stop only the affected member and enclosing type (errors inside an extension
  don't affect the type itself). Empty tuple calls like `f(())` fail to parse.

## Protocol Buffers

```protobuf
syntax = "proto3";

package shop.v1;

option go_package = "shop/v1";

message Item {
  string name = 1;
  map<string, int32> counts = 2;
  enum Color {
    COLOR_UNSPECIFIED = 0;
    RED = 1;
    BLUE = -2;
  }
  oneof price {
    int64 cents = 3;
  }
}

service Items {
  rpc Get(Item) returns (Item);
}
```

| Path                 | Points at                    |
|----------------------|------------------------------|
| `#/Item`             | the whole message            |
| `#/Item/name`        | `1`                          |
| `#/Item/counts`      | `2`                          |
| `#/Item/Color`       | the whole enum               |
| `#/Item/Color/RED`   | `1`                          |
| `#/Item/Color/BLUE`  | `-2`                         |
| `#/Item/price`       | the whole oneof              |
| `#/Item/cents`       | `3`                          |
| `#/Items/Get`        | the whole rpc                |

- **Symbols:** messages, enums, services, fields, map fields, oneofs, enum values (`#/Item/Color/RED`), RPCs, and proto2
  groups (`#/Item/Result/code`; group itself has no value). `package` is omitted from paths.
- **Field & enum values:** raw field/enum numbers (`0x3`, `- 2`), without trailing `[...]` options.
- **Placement:** `oneof` fields sit directly under their message (`#/Item/cents`). `extend` fields sit where `extend` is
  written (`#/tag` at top level, `#/Item/tag` inside `Item`).
- **Spans:** whole statement including label, options, and `;`, without leading comments.
- **Not symbols:** `option`, `syntax`, `package`, `import`, `extend` blocks, `reserved`, `extensions` (use a virtual
  block with `target-pattern` for options like `go_package`).
- **Errors:** syntax errors stop only the affected definition and enclosing messages.

## GraphQL

```graphql
directive @auth(role: Role = ADMIN) on OBJECT | FIELD_DEFINITION

"""A person."""
type User implements Node @key(fields: "id") {
  id: ID!
  "Shown in lists."
  email: String! @deprecated
  avatar(size: Int = 80): String
}

extend type Query {
  user(id: ID!): User
}

input Page {
  size: Int = 20
  label: String = "first"
  after: ID
}

enum Role {
  ADMIN
  GUEST @deprecated
}

union SearchResult = User | Post

query GetUser($id: ID!) {
  user(id: $id) { ...UserFields }
}

fragment UserFields on User { id email }
```

| Path             | Points at                                                                  |
|------------------|----------------------------------------------------------------------------|
| `#/User`         | the whole type, `@key(fields: "id")` included, without `"""A person."""`   |
| `#/User/email`   | `email: String! @deprecated`                                               |
| `#/User/avatar`  | `avatar(size: Int = 80): String`                                           |
| `#/Query/user`   | `user(id: ID!): User`                                                      |
| `#/Page/size`    | `20`                                                                       |
| `#/Page/label`   | `first`                                                                    |
| `#/Page/after`   | `after: ID`, as it has no default                                          |
| `#/Role/ADMIN`   | `ADMIN`                                                                    |
| `#/SearchResult` | the whole union                                                            |
| `#/@auth`        | the whole directive definition                                             |
| `#/GetUser`      | the whole query                                                            |
| `#/UserFields`   | the whole fragment                                                         |

- **Symbols:** `type`, `interface`, `input`, `enum`, `union` and `scalar` definitions, with their fields and enum values.
  Directive definitions, with their `@`. Queries, mutations, subscriptions and fragments that have a name.
- **Comparing types:** [`same-as-symbols="paths"`](validators/same-as.md#compare-symbol-paths) can compare an enum or a
  type with one in another language.
- **Extensions:** the members of an `extend` sit under the type it extends, even when another file defines the type.
  Then the type itself has no path: `#/Query` is not found above. `#/User` covers only the definition. When only an
  `extend type User` changes, `affects` on `#/User` doesn't fire, and `--only-changed` skips a block with that target.
- **Values:** an input field's default. A string loses its quotes, and its escapes (`\n`, `\u00e9`, `\u{1F600}`) are
  decoded. An invalid escape (`"\q"`) stops its path. A `"""` string also loses the indentation its lines share, and its
  only escape is `\"""`. Other fields and enum values have no value.
- **Spans:** include directives (`@deprecated`), exclude the description before the definition.
- **Not symbols:** arguments, variables, the members of a union, `schema`, the selected fields of an operation or a
  fragment, and operations without a name.
- **Parser limits:** the parser can't read two directives on one selected field (`name @a @b`), or a description before
  an operation or a fragment. Both count as a [syntax error](#programming-languages). Two directives stop the operation
  or fragment that holds them, and a description of several lines can stop the one after it. Both also stop any path
  with a name from the text that the parser skipped, and a comparison of the whole file. For example, the description
  `"Returns a User."` stops `#/User`. Use a [named block](validators/README.md#name) there instead.

## HCL

Terraform, OpenTofu, Terragrunt, Nomad and Packer files are HCL.

```hcl
terraform {
  required_providers {
    aws = {
      source  = "hashicorp/aws"
      version = "~> 5.0"
    }
  }
}

variable "region" {
  default = "us-east-1"
}

locals {
  name = "app-${var.env}"
  tags = { Team = "core", "cost center" = 42 }
}

resource "aws_instance" "web" {
  ami       = data.aws_ami.ubuntu.id
  count     = (3)
  user_data = <<-EOT
    #!/bin/sh
    echo hi
  EOT
}
```

| Path                                         | Points at                                 |
|----------------------------------------------|-------------------------------------------|
| `#/terraform/required_providers/aws/version` | `~> 5.0`                                  |
| `#/variable/region`                          | the whole block                           |
| `#/variable/region/default`                  | `us-east-1`                               |
| `#/locals/name`                              | `"app-${var.env}"`, as written            |
| `#/locals/tags`                              | the whole object, as written              |
| `#/locals/tags/cost center`                  | `42`                                      |
| `#/resource/aws_instance/web/ami`            | `data.aws_ami.ubuntu.id`                  |
| `#/resource/aws_instance/web/count`          | `3`                                       |
| `#/resource/aws_instance/web/user_data`      | `#!/bin/sh` and `echo hi`, each on a line |

- **Paths:** blocks use type + all labels (`#/resource/aws_instance/web`; partial labels like `#/resource/aws_instance`
  aren't symbols). `.tfvars` attributes sit at root (`#/region`).
- **Duplicate blocks:** fail on the block path (e.g. two `locals` or `ingress` blocks), though unique children still
  resolve (`#/locals/name`) and filters pick one block (`#/resource/aws_security_group/web/~[from_port=443]/to_port`).
- **Object keys:** identifiers, plain strings, `true`, and `false` are symbols. Numbers, expressions, list items, and
  labels/keys with escapes (`"a\"b"`) aren't symbols.
- **Values & strings:** expressions stay raw (outer parentheses stripped). Strings decode HCL escapes (`\u00e9`, `$${`,
  `%%{`) without Unicode NFC; `<<-` heredocs strip common indent; strings/heredocs with `${...}` or `%{...}` stay raw;
  invalid escapes (`"\uD800"`) stop their path.
- **Errors:** syntax errors stop the affected definition and enclosing blocks (may also affect later paths).

## PHP

```php
<?php
namespace App\Billing;

const MAX_RETRIES = 3;
define('API_URL', 'https://api.example.com');
$version = '2.4.1';

if (!function_exists('money')) {
    function money(int $cents): string { return number_format($cents / 100, 2); }
}

#[Entity]
final class Invoice extends Model
{
    public const STATUS_PAID = 'paid';
    protected static int $perPage = 25;
    protected $table;

    public function __construct(private readonly string $currency = "EUR") {}

    public function table(): string { return $this->table; }
}

enum Status: string
{
    case Open = 'open';
    case Paid = 'paid';
}
```

| Path                    | Points at                                       |
|-------------------------|-------------------------------------------------|
| `#/MAX_RETRIES`         | `3`                                             |
| `#/API_URL`             | `https://api.example.com`                       |
| `#/$version`            | `2.4.1`                                         |
| `#/money`               | the whole function                              |
| `#/Invoice`             | the whole class, with `#[Entity]`               |
| `#/Invoice/STATUS_PAID` | `paid`                                          |
| `#/Invoice/$perPage`    | `25`                                            |
| `#/Invoice/$table`      | `protected $table;`, as it has no default       |
| `#/Invoice/$currency`   | `EUR`                                           |
| `#/Invoice/table`       | the whole method                                |
| `#/Status/Paid`         | `paid`                                          |
| `#/App`                 | nothing, as a namespace is not a symbol         |

- **Symbols:** top-level constants (`const` and plain-string statement `define('NAME', val);`), top-level `$var = val`
  (in `$a = $b = 1`, only `$a`), functions, classes, interfaces, traits, enums, and type members (constants, properties,
  methods, enum cases, constructor promoted properties). Case-sensitive; namespaces aren't in paths.
- **Variables & properties keep `$`:** `#/Invoice/$perPage` vs `#/Invoice/table`.
- **Control flow & scope:** `if`/`else`/`try`/`catch`/`finally`/`switch`/`declare`/`{ }` count (loops don't; duplicates
  across branches fail). Inside functions/methods, only `define(...)` is a symbol, at root (`#/BOOTED`). HTML in PHP
  templates is skipped.
- **Spans:** include attributes, exclude doc comments. Multi-declarators (`const A = 1, B = 2;`) cover their own part.
- **Strings:** decode PHP escapes and heredoc/nowdoc indent; strings with `$var`/`{$a}`, non-UTF-8 bytes (`"\xFF"`), or
  invalid escapes stay raw.
- **Not symbols:** `namespace`, `use`, trait uses (members sit under the trait), `declare(...)`, closures, arrow
  functions, anonymous classes, dynamic/named-arg `define`, array keys.
- **Errors & parser limits:** syntax errors stop only the affected definition and enclosing types.

## Ruby

```ruby
retries = 3

module Billing
  VERSION = '2.4.1'.freeze

  class Invoice < Base
    MAX_ITEMS = 20 * 1024
    STATE = :open
    LABELS = { open: 'Open', 'past-due' => "Past due" }.freeze
    @@limit = 10

    attr_reader :total

    def self.find(id) = store[id]

    def find(line)
      lines[line]
    end

    private def total=(value)
      @total = value
    end
  end
end

class Billing::Invoice::Line
end
```

| Path                                | Points at                                    |
|-------------------------------------|----------------------------------------------|
| `#/retries`                         | `3`                                          |
| `#/Billing`                         | the whole module                             |
| `#/Billing/VERSION`                 | `2.4.1`                                      |
| `#/Billing/Invoice`                 | the whole class                              |
| `#/Billing/Invoice/MAX_ITEMS`       | `20 * 1024`                                  |
| `#/Billing/Invoice/STATE`           | `open`                                       |
| `#/Billing/Invoice/LABELS`          | the whole hash as written, without `.freeze` |
| `#/Billing/Invoice/LABELS/past-due` | `Past due`                                   |
| `#/Billing/Invoice/@@limit`         | `10`                                         |
| `#/Billing/Invoice/self.find`       | the whole class method                       |
| `#/Billing/Invoice/find`            | the whole instance method                    |
| `#/Billing/Invoice/total=`          | the whole method, from `private`             |
| `#/Billing/Invoice/total`           | nothing, as `attr_reader` is a method call   |
| `#/Billing/Invoice/Line`            | the whole class                              |

- **Symbols:** modules, classes, methods, constants, variables outside methods, and hash keys. `$x`, `@x` and `@@x`
  keep their prefix. A class or module opened twice in a file fails as ambiguous, but its members resolve.
- **Hash keys:** `a:`, `:a =>`, `'a' =>` and `"a":` are all `#/X/a`, at any depth. Two of them in one hash fail as
  ambiguous. Other keys (`1 =>`, `Foo =>`, `"#{x}" =>`), `**other`, keys with an escape that can't be decoded, and hashes
  in an array or a method call are skipped.
- **Names with `::`:** inside `module Billing`, `class Tax::Rate` is `#/Billing/Tax/Rate`, `class Billing::Tax` is
  `#/Billing/Tax`, and `class ::Tax` is `#/Tax`.
- **Class methods:** have `self.` in their path, also when they are written `def Invoice.find` or inside
  `class << self`. A constant, variable or class inside `class << self` gets no `self.`, as in `#/Invoice/LIMIT`.
- **Method names:** keep `?`, `!` and `=` (`#/Invoice/total=`). Operators are names too: `/` is `#/Vector/~1`.
- **Assignments:** `X ||= 1` defines `X`, and `A = B = 5` defines both. `A, B = 1, 2`, `x += 1`, `Foo::BAR = 1` and
  `user.name = 1` define nothing.
- **Values:** `.freeze` is left out, and `:open` is `open`. A hash, an array and a call such as `T.let('a', String)` stay
  as written.
- **Control flow:** the branches of `if`, `unless`, `case` and `begin` count (the same name in two branches fails). Loops
  don't.
- **Spans:** cover the whole statement, such as `private def ...`, `X = 1 unless defined?(X)` and `X = y or abort`. A
  `sig { ... }` on the line above is left out. A statement with a heredoc goes on up to the end of its text.
- **Strings:** decode Ruby escapes in `'...'`, `"..."`, `%q()`, `%Q()` and `%()`, and join `"a" "b"`. Strings with
  `#{x}` stay as written. `"\cA"`, `"\C-a"`, `"\M-a"` and bytes that aren't UTF-8 text (`"\xFF"`) stop their path.
- **Heredocs:** `SQL = <<~EOS` is the text up to `EOS`, without the indent that `<<~` leaves out. `<<~'EOS'` keeps its
  escapes. With `#{x}`, or inside a call or an array, the value stays as written, with the text of the heredoc after it.
- **Unclear end of a heredoc:** stops the path of every definition around it. The parser can end a heredoc too
  early, as at `#{x}EOS` or at `EOS` with a space after it, or too late, as when its `#{...}` holds another heredoc.
- **Text of another heredoc:** in `{ a: <<~EOS, b: [`, `b` stops its path when it goes on after the text of `a`.
- **Not symbols:** what a method call defines (`attr_reader`, `define_method`, Rails' `enum`), code in a block, code in
  a method, `alias`, and anything after `__END__`.
- **Parser limits:** the parser reads some symbols of special variables, such as `:$:` and `:$'`, as a
  [syntax error](#programming-languages). After a heredoc inside the `#{...}` of another one, it reads the rest of the
  file as text, so nothing after it is a symbol.

## Shell

```bash
#!/usr/bin/env bash
GO_VERSION=1.22.5
export REGISTRY='ghcr.io/acme'
readonly IMAGE="${REGISTRY}/app:${GO_VERSION}"
PORT="${PORT:-8080}"
TARGETS=(linux darwin)

if [[ "$(uname)" == Darwin ]]; then
  SED=gsed
else
  SED=sed
fi

log() { echo "$@" >&2; }

while [[ $# -gt 0 ]]; do
  case "$1" in
    --go) GO_VERSION="$2"; shift 2 ;;
  esac
done
```

| Path           | Points at                                            |
|----------------|------------------------------------------------------|
| `#/GO_VERSION` | `1.22.5`, as the copy in the loop doesn't count      |
| `#/REGISTRY`   | `ghcr.io/acme`                                       |
| `#/IMAGE`      | `"${REGISTRY}/app:${GO_VERSION}"`, as written        |
| `#/PORT`       | `"${PORT:-8080}"`, as written                        |
| `#/TARGETS`    | `(linux darwin)`, as written                         |
| `#/SED`        | a violation, as both branches define it              |
| `#/log`        | the whole function                                   |

- **Scope:** variables and functions outside loops (`for`/`while`/`until`), functions, subshells `( ... )`, and
  backgrounded commands (`&`). `if`, `case`, `{ ... }`, `&&`, and `||` count (duplicate branches fail). Function names
  may contain `-`, `.`, `:` (`#/ns::helper`).
- **Keywords:** `export`, `readonly`, `declare`, `typeset` (with flags like `-r`) work; `export A=1 B=2` spans each
  pair separately. Values aren't evaluated (`declare -l X=ABC` -> `ABC`, `declare -i X=1+2` -> `1+2`).
- **Not symbols:** `NAME+=val`, `A[0]=x`, command-scoped `FOO=1 make`, `export NAME` without `=`, `local`,
  `: "${NAME:=default}"`, `read`/`for`/`getopts`, and zsh files (`.zsh`, `.zshrc`).
- **Strings & expansion:** `'...'`, `"..."` (`\$`, `` \` ``, `\"`, `\\`, line continuations), unquoted `\`, and
  adjacent parts (`"a"'b'c` -> `abc`) decode; `X=` -> `""`. Expanded values (`$HOME`, `$(cmd)`, `` `cmd` ``, `~/bin`,
  `"a"~/b`) and arrays stay raw (use `same-as-pattern` to extract defaults like `8080` from `"${PORT:-8080}"`).
  `$'...'` and `$"..."` stop their path.
- **Parser limits:** syntax errors often skip large chunks (`sed -e /^$/d`, `${x/#$/y}`, `V=2 ns::log "x"`, or backtick
  comments like `` `# comment` ``). Quote multi-line values (`X="a..."`) and trailing `$` (`Z='$'`), or the parser
  misreads the next line.

## Makefile

```make
GO_VERSION := 1.22.5
VERSION ?= $(shell git describe --tags)
export IMAGE = ghcr.io/acme/app:$(VERSION)
LINT := v2.10.1   # keep in sync with CI
TARGETS = linux \
          darwin
CFLAGS += -O2

ifeq ($(shell uname),Darwin)
SED = gsed
else
SED = sed
endif

define BANNER
Build $(VERSION)
endef

build: deps
	go build ./...

bin/app: $(SRC)
	go build -o $@ .

%.o: %.c
	$(CC) -c $<

.PHONY: build
```

| Path           | Points at                                         |
|----------------|---------------------------------------------------|
| `#/GO_VERSION` | `1.22.5`                                          |
| `#/VERSION`    | `$(shell git describe --tags)`, as written        |
| `#/IMAGE`      | `ghcr.io/acme/app:$(VERSION)`, as written         |
| `#/LINT`       | `v2.10.1`, without the comment                    |
| `#/TARGETS`    | `linux darwin`                                    |
| `#/CFLAGS`     | not found, as `+=` adds to a name                 |
| `#/SED`        | a violation, as both branches set it              |
| `#/BANNER`     | `Build $(VERSION)`                                |
| `#/build`      | the whole rule: the target line and the recipe    |
| `#/bin~1app`   | the whole rule                                    |
| `#/%25.o`      | not found, as a pattern rule is not a symbol      |
| `#/.PHONY`     | not found, as a special target is not a symbol    |

- **Symbols:** variables (`=`, `:=`, `::=`, `:::=`, `?=`, `!=`, `define ... endef`, with optional `export`/`override`/
  `private`) and targets at top level or inside `ifeq`/`ifneq`/`ifdef`/`ifndef` conditionals (every branch counts;
  variables and targets share one namespace, so duplicates fail). Escape `/` as `~1` (`#/bin~1app`).
- **Rule spans:** targets cover their full rule through the last recipe line (respects `.RECIPEPREFIX`; multi-target
  `a b: c` gives both the full rule; duplicate targets fail even with `::`). Tab lines outside rules are parsed as
  normal statements.
- **Not symbols:** `+=`, target-specific vars (`build: NAME = x`), valueless `export NAME`, computed names
  (`$(PKG)_VERSION = 1`), pattern rules (`%.o`), prerequisite-less suffix rules (`.c.o`), special targets (`.` +
  uppercase/underscore like `.PHONY`; `.venv` works), `include`d files (target them directly), BSD make directives
  (`.if`/`.include`).
- **Values (unexpanded):** strips comments (`#`; `\#` -> `#`), trailing whitespace, `\r`, and operator-adjacent spaces;
  joins `\` continuations with one space (including comments ending in `\` and `A = a$\`); keeps `$(...)`, `${...}`,
  `$$`, and `define` comments/`\#` literal; `X != cmd` returns `cmd` without executing; `X =` -> `""`.
- **Errors:** unclosed `define`/`ifeq`, stray `else`/`endif`, or missing `ifeq` args stop the run.

<!-- <block name="makefile-nesting"> -->

- **Nesting > 128 levels** (conditionals or `$(...)`) stops the run (`makefile-lossless` skips deeper conditionals).

<!-- </block> -->

- **Parser limits (`makefile-lossless`):** tab-indented lines inside `define` keep trailing `\` + newline; `#` at the
  start of a recipe or `define` line is parsed as a comment (so block tags there are read).

## Dart

```dart
const kApiVersion = '2.1.0';
int retries = 3, timeout = 30;
String get greeting => 'hi';

class Invoice {
  static const int maxLines = 20 * 1024;
  final int id;

  Invoice(this.id);
  Invoice.draft() : id = 0;

  int get total => _total;
  set total(int v) => _total = v;
  void send() {}
}

enum Mode { light, dark('d'); const Mode([this.code]); final String? code; }

extension StringX on String { bool get isBlank => trim().isEmpty; }
```

| Path                 | Points at                                         |
|----------------------|---------------------------------------------------|
| `#/kApiVersion`      | `2.1.0`                                           |
| `#/retries`          | `3`                                               |
| `#/greeting`         | `hi`                                              |
| `#/Invoice`          | the whole class                                   |
| `#/Invoice/maxLines` | `20 * 1024`                                       |
| `#/Invoice/id`       | `final int id;`, as it has no value               |
| `#/Invoice/draft`    | the whole constructor                             |
| `#/Invoice/total`    | a violation, as a getter and a setter share it    |
| `#/Invoice/send`     | the whole method                                  |
| `#/Mode/dark`        | `dark('d')`, as an enum value has no value        |
| `#/Mode/code`        | `final String? code;`                             |
| `#/StringX/isBlank`  | `trim().isEmpty`                                  |

- **Symbols:** top-level variables, functions, getters, setters, types (classes, mixins, enums, named extensions,
  extension types), type aliases, and type members (fields, methods, getters, setters, named constructors including
  extension-type header constructors/fields, enum values). Max path depth is 2 (`#/Mode/dark`).
- **Values:** variable initializers and `=> v` getters (block-body getters, functions, methods, constructors have no
  value).
- **Duplicates:** same-name getter/setter or named constructor/field fail as ambiguous.
- **Spans:** include annotations, exclude doc comments. Multi-declarators (`int a = 1, b = 2;`) cover their own part.
- **Strings:** decode Dart escapes, raw `r'...'`, triple-quoted first-blank-line trim, and adjacent literals. Strings
  with `$name`/`${...}` stay raw; invalid escapes (`'\u{110000}'`, `'\u{D800}'`) stop their path.
- **Not symbols:** unnamed constructors (including `.new()`), unnamed extensions, operators, `external`,
  `library`/`import`/`part`, locals, closures.
- **Errors:** syntax errors stop only the affected member and enclosing type.

## Dockerfile

```dockerfile
# syntax=docker/dockerfile:1
ARG GO_VERSION=1.25
ARG BASE="debian:bookworm-slim"

FROM golang:${GO_VERSION}-alpine AS builder
ARG GO_VERSION
ARG TARGETOS TARGETARCH=amd64
ENV CGO_ENABLED=0 GOFLAGS="-mod=vendor"
ENV LEGACY some value
LABEL org.opencontainers.image.version="2.1.0"
RUN go build -o /app ./cmd/app

FROM ghcr.io/astral-sh/uv:0.13.5 AS uv

FROM ${BASE}
ENV APP_HOME="/srv/app" PATH="${APP_HOME}/bin:${PATH}"
COPY --from=builder /app /app
ENTRYPOINT ["/app"]
```

| Path                                         | Points at                                          |
|----------------------------------------------|----------------------------------------------------|
| `#/GO_VERSION`                               | `1.25`                                             |
| `#/BASE`                                     | `debian:bookworm-slim`                             |
| `#/0`                                        | `golang:${GO_VERSION}-alpine`, as written          |
| `#/builder`                                  | `golang:${GO_VERSION}-alpine`, as written          |
| `#/builder/GO_VERSION`                       | not found: it has no default                       |
| `#/builder/TARGETARCH`                       | `amd64`                                            |
| `#/builder/CGO_ENABLED`                      | `0`                                                |
| `#/builder/GOFLAGS`                          | `-mod=vendor`                                      |
| `#/builder/LEGACY`                           | `some value`                                       |
| `#/builder/org.opencontainers.image.version` | `2.1.0`                                            |
| `#/1`                                        | `ghcr.io/astral-sh/uv:0.13.5`                      |
| `#/uv`                                       | `ghcr.io/astral-sh/uv:0.13.5`                      |
| `#/2`                                        | `${BASE}`, as written                              |
| `#/APP_HOME`                                 | `/srv/app`                                         |
| `#/PATH`                                     | `"${APP_HOME}/bin:${PATH}"`, as written            |

- **Symbols:** `ARG` with a default (`ARG NAME=` -> `""`), `ENV`, `LABEL`, and `FROM` stages.
- **Stages:** every `FROM` has a 0-based index (`#/0`, `#/1`); named stages also use their case-sensitive name
  (`#/builder`), nesting their `ARG`/`ENV`/`LABEL` under `#/builder/`. Unnamed stages put names at root alongside
  pre-`FROM` `ARG`s. Stage value is the raw image/tag/digest (`COPY --from=...` isn't a symbol).
- **Duplicates & spans:** same-name `ARG`/`ENV` in one stage, repeated names across unnamed stages, or a top-level name
  matching a stage index (`LABEL 0=...`) fail as ambiguous. Multi-pair `ENV`/`ARG` lines cover each pair separately;
  `FROM` covers the whole line.
- **Strings & directives:** `"..."` unescapes only `"`, `$`, and the escape char (`'...'` is literal); adjacent parts
  join; comment lines in continuations are stripped; `$NAME`/`${...}` stays raw. `# escape=` at column 1 changes the
  escape char (leading spaces before `#` fail to resolve).
- **Not symbols:** valueless `ARG`, `ONBUILD` instructions, other instructions, comments. Valueless `ENV`/`LABEL` and
  blank lines inside continuations fail to resolve.
- **Errors:** a syntax error stops only the paths near it. A `FROM` without an image also stops the index of every later
  stage (`#/1`), but not its name (`#/run`).

## Prisma

```prisma
datasource db {
  provider = "postgresql"
  url      = env("DATABASE_URL")
}

generator client {
  provider        = "prisma-client-js"
  previewFeatures = ["views"]
}

enum Color {
  RED
  GREEN @map("green")
}

model Item {
  id      String   @id @default(uuid())
  name    String   @unique
  address Address?

  @@map("items")
}

type Address {
  street String
}

view ActiveItem {
  id String @unique
}
```

| Path                        | Points at                         |
|-----------------------------|-----------------------------------|
| `#/db`                      | the whole `datasource` block      |
| `#/db/provider`             | `postgresql`                      |
| `#/db/url`                  | `env("DATABASE_URL")`, as written |
| `#/client/previewFeatures`  | `["views"]`, as written           |
| `#/Color`                   | the whole `enum`                  |
| `#/Color/RED`               | `RED`                             |
| `#/Color/GREEN`             | `GREEN @map("green")`             |
| `#/Item`                    | the whole `model`                 |
| `#/Item/name`               | `name    String   @unique`        |
| `#/Address/street`          | `street String`                   |
| `#/ActiveItem/id`           | `id String @unique`               |

- **Symbols:** `datasource`, `generator`, `model`, `view`, `type`, `enum`, and their properties/fields/enum values.
  Block attributes (`@@map`, `@@index`, `@@unique`, `@@schema`) aren't symbols.
- **Values:** `datasource`/`generator` properties decode JSON-style double-quoted strings and leave other expressions
  raw (`env(...)`, `["views"]`); single-quoted strings or invalid escapes stop their path. Fields and enum values have
  no value (`same-as` reads their whole declaration including `@unique`, `@map`, etc.).
- **Duplicates & errors:** duplicate block names fail at the block path (unique members still resolve). Syntax errors
  stop only the affected member and enclosing block.

## SQL

```sql
CREATE TABLE IF NOT EXISTS public.users (
  id BIGINT PRIMARY KEY, -- never reused
  "Email" TEXT NOT NULL DEFAULT 'x',
  status TEXT CHECK (status IN ('on', 'off')),
  CONSTRAINT users_email_key UNIQUE ("Email")
);

CREATE INDEX users_status ON users (status);

CREATE TYPE mood AS ENUM ('sad', 'it''s ok');
CREATE TYPE city AS (name text, zip text);
CREATE DOMAIN year AS integer CHECK (VALUE >= 1901);
CREATE VIEW active_users AS SELECT * FROM users WHERE status = 'on';
CREATE FUNCTION touch(id bigint) RETURNS void AS $$
  UPDATE users SET seen = now() WHERE users.id = touch.id;
$$ LANGUAGE sql;
```

| Path             | Points at                                     |
|------------------|-----------------------------------------------|
| `#/users`        | the whole statement, without the `;`          |
| `#/users/id`     | `id BIGINT PRIMARY KEY`                       |
| `#/users/Email`  | `"Email" TEXT NOT NULL DEFAULT 'x'`           |
| `#/users/status` | `status TEXT CHECK (status IN ('on', 'off'))` |
| `#/mood`         | the whole statement                           |
| `#/mood/it's ok` | `it's ok`                                     |
| `#/city/name`    | `name text`                                   |
| `#/year`         | the whole statement                           |
| `#/active_users` | the whole statement                           |
| `#/touch`        | the whole statement, with the body            |

- **Symbols:** tables and their columns, types and their fields, enums and their labels, domains, views, functions and
  procedures. A view has no columns, also when it lists them.
- **Values:** the value of a label is its text. Nothing else has a value. To compare a part, such as the `64` in
  `VARCHAR(64)`, use `same-as-pattern`.
- **Enums:** `same-as-symbols="paths"` on `#/mood` compares the labels with the members of an enum in code. The labels
  that MySQL writes in a column, such as `status ENUM('on', 'off')`, are not symbols.
- **Names** have no schema and no quotes: `[dbo].[Users]` and `` `my-project.dbo.Users` `` are `#/Users`. Letter case
  counts: `#/Users` doesn't find `users`.
- **A name defined twice** fails as ambiguous, such as a table `public.users` and a view `api.users`, or a function with
  two lists of arguments. So does a view that `pg_dump` writes twice, with `CREATE OR REPLACE VIEW` the second time.
  `#/users/email` still works when only one of them has that column.
- **Functions and procedures:** a body that is a string, such as `$$ ... $$`, or one expression, such as `RETURN a + 1`,
  ends at its `;`. Any other body, such as `BEGIN ... END`, ends at the next line `GO` or `/`, at the mark that MySQL's
  `DELIMITER` sets, or at the end of the file if nothing else is defined after it. Otherwise, the path stops with an
  error. To fix it, add such a line after the body, or move the procedure to its own file. Its own file doesn't help a
  procedure that creates a table, unless the table is temporary.
- **Only `CREATE` counts.** `ALTER TABLE users ADD COLUMN age INT` and `ALTER TYPE mood ADD VALUE 'ok'` add nothing. So
  point at a file with the whole schema, such as `db/structure.sql`, and not at a migration.
- **Not symbols:** constraints, indexes, triggers, packages, and anything temporary (`CREATE TEMP TABLE`, `#tmp`). Nor is
  anything created in a string, in a `DO $$ ... $$` block, or in the body of a procedure or a trigger that ends with a
  `GO`, a `/` or a `DELIMITER` mark. Nor is a `CREATE` in the middle of a line, such as after an `IF`.
- **The end of a statement** is its `;`, a line `GO` or `/`, or the next line that starts with `CREATE`. Without a `;`,
  a table also includes an `INSERT` or an `ALTER TABLE` after it, or the `END` of the block around it.
- **The lines `GO`, `/` and `DELIMITER $$`:** a `/` and a `DELIMITER` count only without spaces before them, so an indented
  division is fine. A line with only `GO` always ends a statement, as in SQL Server's client. So don't put a column called
  `go` on its own line.
- **Rules of one database** are often not known:
  - Not symbols: the columns after ClickHouse's `ON CLUSTER main`, and a `CREATE` with a word such as Oracle's
    `EDITIONABLE` or Snowflake's `SECURE`.
  - Wrong extra names: CockroachDB's `FAMILY f (a)` and SQL Server's `INDEX i UNIQUE (a)` in a table look like the columns
    `FAMILY` and `INDEX`. Oracle's `MEMBER FUNCTION` in a type looks like a field. BigQuery's `CREATE TABLE FUNCTION f`
    looks like a table `FUNCTION`, and Oracle's `CREATE TYPE BODY t` like a type `BODY`.
- **Templates and syntax errors:** a part that can't be read, such as `{% if extra %} age INT`, stops its table or type
  and each path with a name from that part. `CREATE TABLE {env}.users (...)` stops each path with a name from that
  statement, and `CREATE VIEW {env}.active AS ...` each path with a name from before the `AS`. A `(` that never closes
  stops each path with a name from its statement, and from the statements after it up to the next `;`.
- **MySQL:** a `\'` is a quote in a string only before a letter or a digit, as in `'it\'s'`, and a `#` starts a comment
  only at the start of a line. When another one leaves a quote open, every path into the file stops with an error. Write
  `''` and `--` there instead. After a line such as `DELIMITER $$`, both are read as in MySQL, and only a `$$` ends a
  statement.

## Dotenv

```dotenv
# Database configuration
DATABASE_POOL_LIMIT=10
EMAIL_FROM=Example <noreply@example.com>
export VITE_API_URL=https://api.example.com
COLOR=#5097ba
PORT = 8080 # inline comment
MESSAGE="hello\nworld\t\"\$1\"\\end\d"
SINGLE='literal \n $HOME # hash'
MULTILINE=`line 1
line 2`
EMPTY=
```

| Path                    | Points at                                             |
|-------------------------|-------------------------------------------------------|
| `#/DATABASE_POOL_LIMIT` | `10`                                                  |
| `#/EMAIL_FROM`          | `Example <noreply@example.com>`                       |
| `#/VITE_API_URL`        | `https://api.example.com`                             |
| `#/COLOR`               | `#5097ba`                                             |
| `#/PORT`                | `8080`                                                |
| `#/MESSAGE`             | `hello`, `world`, `"$1"\end\d` (with newline and tab) |
| `#/SINGLE`              | `literal \n $HOME # hash`                             |
| `#/MULTILINE`           | `line 1` and `line 2` on two lines                    |
| `#/EMPTY`               | `""` (empty string)                                   |

- **Assignments:** `KEY=VALUE` (optional `export`; keys allow ASCII letters, digits, `_`, `.`, `-`; spaces around `=`
  ignored). Duplicate keys fail.
- **Unquoted values:** keep internal spaces and `<`/`>`, trim trailing whitespace. `#` starts a comment only after a
  space or tab (`#5097ba` and URL fragments stay intact).
- **Quoted values (`"..."`, `'...'`, `` `...` ``):** multi-line allowed (`\r\n` -> `\n`). `"..."` decodes `\n`, `\r`,
  `\t`, `\"`, `\\`, `\$` (other escapes stay raw). `'...'` and `` `...` `` are strictly literal. `$VAR` isn't expanded.
- **Errors:** any syntax error stops the run (lines without `=`, Ruby `KEY: val`, bad keys, unterminated quotes,
  trailing text after closing quote, bare `\r`, or escaped `\'` inside single quotes).

---

[← Return to README](../README.md)
