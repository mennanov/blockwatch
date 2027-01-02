# Changelog

All notable user-facing changes to blockwatch are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

Releases up to and including v0.3.11 predate this file. Their notes live on the
[GitHub releases page](https://github.com/mennanov/blockwatch/releases).

<!-- next-header -->

## [Unreleased] - ReleaseDate

## [0.24.3] - 2027-01-02

### Added

- SQL tables, types, views, functions and procedures are symbols, and so are columns and enum labels: `#/users/email`,
  `#/mood/sad`. So `same-as-symbols` can compare a Postgres enum with its copy in code, and `same-as` can compare a
  column, such as the length of a `VARCHAR(64)`, with a value in another file, without tags. See
  [SQL](docs/symbols.md#sql).

### Fixed

- In PHP, a constructor parameter with `readonly` but no visibility, such as `__construct(readonly int $id = 3)`, is a
  symbol: `#/Invoice/$id`. Before, it was a syntax error, and a path to its class stopped the run.

## [0.24.2] - 2027-01-01

### Added

- Ruby modules, classes, methods, constants, variables and hash keys are symbols: `#/Billing/Invoice/MAX_ITEMS`,
  `#/ROLES/admin`. A class method has `self.` in its path: `#/User/self.find`. So `same-as` can compare a Ruby constant
  with a value in another file, without tags. See [Ruby](docs/symbols.md#ruby).

### Fixed

- Symbols now work in GraphQL files with an `extend schema @link(...)` line, such as Apollo Federation 2 schemas, or with
  an escape in a string (`"\n"`). Before, many of their paths stopped with a syntax error. The default of an input field
  has its escapes decoded: `"caf\u00e9"` is `café`.
- A `#` in a GraphQL `"""` string is no longer read as a comment when `\"""` comes before it. So a `<block>` tag there is
  no longer read as a rule, and doesn't fail the run when it isn't closed.

## [0.24.1] - 2026-12-31

### Added

- GraphQL types and their members are symbols: `#/User/email`, `#/Role/ADMIN`. So `same-as-symbols="paths"` can compare
  a GraphQL enum or type with one in another language, without tags. Directive definitions (`#/@auth`), and operations
  and fragments with a name (`#/GetUser`), are symbols too. Most paths don't work yet in a file with an
  `extend schema @link(...)` line, such as an Apollo Federation 2 schema. See [GraphQL](docs/symbols.md#graphql).

## [0.24.0] - 2026-12-30

### Added

- Members of Rust types are symbols: enum variants (`#/LogLevel/Error`), the named fields of structs and unions
  (`#/Config/name`), the constants in a type's own `impl` (`#/Config/MAX_PORTS`), and the items of traits
  (`#/Named/LIMIT`). So `same-as-symbols="paths"` can compare a Rust enum or struct with a type in another language,
  without tags. See [Rust](docs/symbols.md#rust).
- Items in an inline Rust module are symbols, in test modules too: `#/limits/MAX`.
- A Go constant with a type from the same file has a second path, under the type: `#/Mode/Red` next to `#/Red`. So
  `same-as-symbols="paths"` can compare a Go enum with one in another language, without tags. See
  [Go](docs/symbols.md#go).
- The fields of Go structs and the methods of Go interfaces are symbols: `#/Server/Port`, `#/Store/Get`. An embedded
  field has the name of its type: `*sync.Mutex` is `#/Server/Mutex`.
- The keys of map and struct literals in Go variables are symbols, at any depth: `#/Limits/slug`, `#/Default/TLS/Cert`.
- The constants of C and C++ enums are symbols under their type: `#/Color/RED` next to `#/RED` for a plain `enum`, and
  `#/Mode/Dev` for an `enum class`. So `same-as-symbols="paths"` can compare an enum with one in another language, without
  tags. See [C and C++](docs/symbols.md#c-and-c).
- The fields, nested types and aliases of C and C++ structs, unions and classes are symbols: `#/Point/x`,
  `#/Widget/Mode/Dev`. Methods are not. So `same-as-symbols="paths"` can compare a struct with a type in another
  language.
- The names in a C++ namespace are symbols: `kMax` in `namespace app::net` is `#/app/net/kMax`. Before, only macros in a
  namespace had a path.

### Changed

- `same-as-symbols="paths"` on a whole Rust file now lists the members of types and the items of modules, such as
  `/LogLevel/Error` where it listed `/LogLevel`.
- `same-as-symbols="paths"` on a whole Go file now lists the members of types and the keys of literals. It lists
  `/Server/Port` where it listed `/Server`, `/Limits/slug` where it listed `/Limits`, and `/Mode/Red` next to `/Red`
  where it listed `/Mode` and `/Red`.
- `same-as-symbols="paths"` on a whole C or C++ file now lists the members of types. It lists `/Point/x` where it listed
  `/Point`, `/Mode/Dev` where it listed `/Mode`, and `/Color/RED` next to `/RED` where it listed `/Color` and `/RED`.
  It also lists the names in namespaces, such as `/app/net/kMax`.
- In C and C++, a macro call with a body, such as `TEST(Suite, Case) { ... }`, is no longer a function `#/TEST`. Nor is
  a C function without a return type, such as `main() { ... }`.
- In C++, a top-level name that a namespace without a name also defines in the same file is now ambiguous.
- A raw Rust name loses its `r#` in a symbol path: `fn r#match` is now `#/match`. Before, it was `#/r%23match`.

### Fixed

- In C and C++, an enum constant inside an `#if` is a symbol. Before, it had no path, and a comparison of the whole file
  missed it.
- A syntax error no longer stops every path in a namespace when the text that the parser skipped contains the name of the
  namespace. The same goes for other names that only group symbols, such as the labels of an HCL block.
- In C and C++, a type with a macro next to its name, such as `class API Foo { ... }`, is a symbol with its members, and
  the names after it in the file are found too. Before, the parser took `Foo` for a function, and `#/Foo` had no members.
- In C and C++, `struct addr { ... } addr;` is one symbol. Before, `#/addr` failed as ambiguous.
- In C and C++, a pointer to a function with a calling convention, such as `int (__stdcall *close)(void);`, is a symbol.
  Before, it had no path.

## [0.23.4] - 2026-12-15

### Fixed

- `affects` now recognizes changed binary files in a diff, so whole-file targets such as
  `affects="docs/images/settings.png"` pass when the binary file changes alongside the block. It
  works with default unified diffs (`Binary files … differ`), `git diff --binary` and `hg diff --git`
  (`GIT binary patch`), `jj diff --git`, and plain `hg diff` (`Binary file … has changed`)
  ([#196](https://github.com/mennanov/blockwatch/issues/196)).
- `--diff` now fails when a hunk holds more changed lines than its `@@` line says. Before, the extra
  lines were skipped, so blocks they changed went unchecked.

## [0.23.3] - 2026-12-10

### Fixed

- Some non-ASCII characters no longer end or open a block comment in a Rust file. For example, `Ԫ/` read as `*/` and
  ended the comment, and `是*` read as `/*`. blockwatch then missed the tags in the file, or reported a tag that is
  not closed.

## [0.23.2] - 2026-12-09

### Added

- Symbols in `go.mod`: `#/module`, `#/go`, `#/toolchain`, and the version of each required module, such as
  `go.mod#/require/golang.org~1x~1mod`. See [Go modules](docs/symbols.md#go-modules).

### Changed

- `go.mod` now reads only `//` comments, as Go does. A block tag inside `/* */` in `go.mod` is no longer found. Go
  refuses such a file anyway.

## [0.23.1] - 2026-12-07

### Added

- `blockwatch explain` now includes `symbol_paths` on `same-as` and each target when `same-as-symbols="paths"` is set,
  showing the raw leaf paths extracted before `same-as-pattern` and `same-as-format` run.

### Changed

- `same-as` violations for an empty side now say which side has no values (`this block has no values`,
  `the target has no values`, or `neither side has values`) instead of
  `this block or its target has no values to compare`.
- Several `[[block]]` entries in `blockwatch.toml` can now wrap the same whole file, symbol, or `target-pattern` match,
  including overlapping globs. Before, a second entry for the same target stopped the run
  ([#195](https://github.com/mennanov/blockwatch/issues/195)).

## [0.23.0] - 2026-12-05

### Added

- `same-as-symbols="paths"` on `[[block]]` entries to compare the nested leaf symbol paths of structured files and
  symbol subtrees (JSON, YAML, TOML, and every other language with symbols) while ignoring values. Stops at arrays and
  lists, keeps empty mappings as leaves, defaults `same-as-mode` to `set`, filters paths with `same-as-pattern`,
  formats each `/`-separated path segment independently under `same-as-format`, and works with `blockwatch explain`.
  See [Compare symbol paths](docs/validators/same-as.md#compare-symbol-paths).

### Changed

- `same-as-mode="set"` mismatches now report only the values that differ (`missing: [...]` and
  `missing from target: [...]`) instead of printing both full sets (`[...] != [...]`).
- In a Makefile, a `#` that make keeps in a value no longer starts a comment, so a block tag after it is not found:
  - later in a `define` body line, as in `X = 1 # tag`. A body line that starts with `#`, after any white space,
    still holds a comment.
  - in `$#`, as in `D = a$# b`. `#/D` now gives `a$# b`, not `a$#`.
  - after a `;` in a target-specific variable, as in `lint: N = x;y # tag`.

  See [Makefile](docs/symbols.md#makefile).
- A Makefile rule now ends at its last recipe line. A comment line after it is no longer part of the rule's symbol,
  such as `#/test`, so editing that comment no longer counts as a change to the rule.
- A Makefile line that make stops on, such as `a b = 6` or `= 7`, no longer gives targets such as `#/a` or `#/7`.
- Many `[[block]]` entries or symbol references into one large file are now about three times faster. blockwatch
  finds where the file's lines start once, not again for each entry or reference. For example, 200 entries in a 7 MB
  JSON file, each with a `same-as` reference into another 7 MB file, now take about 1 second instead of 3.

### Fixed

- A path through a filter no longer stops the run when a key that blockwatch can't read is in another item at the same
  path. For example, `items.xml#/items/~[name=blue]/content` now resolves when only the `red` item's `content` holds
  an entity that XML doesn't define. A key that the filter compares still stops the run when any item can't read it.

## [0.22.0] - 2026-11-26

### Added

- Support for dotenv files (`.env`, `*.env`, `.env.*`, `.env-*`, `.env_*`, and copy suffixes such as `.env.example`),
  with `#` comment parsing for `<block>` tags and `KEY=VALUE` symbols (including optional `export` prefix, unquoted
  values with spaces or `<`/`>`, and single/double/backtick-quoted values). See [Dotenv](docs/symbols.md#dotenv)
  ([#186](https://github.com/mennanov/blockwatch/issues/186)).
- TypeScript, TSX, and JavaScript now expose nested symbols at any depth. Object literal properties (including
  through `as const`, `satisfies`, and `<T>` assertions) are symbols, such as `#/STRING_LIMITS/SLUG` and
  `#/brand/iconPlate`. Class members (`#/Config/MAX_RETRIES`), enum members (`#/Status/OPEN`), interface members, and
  namespace members (`#/Api/VERSION`) are symbols too. See
  [TypeScript and JavaScript](docs/symbols.md#typescript-and-javascript)
  ([#187](https://github.com/mennanov/blockwatch/issues/187)).
- Python class members and dict string keys are now symbols, at any depth: class attributes, annotated fields, `Enum` /
  `StrEnum` members, methods, type aliases, nested classes (`#/Color/RED`, `#/Point/x`, `#/Point/move`), and string
  keys of dict literals on top-level or class assignments (`#/PRESETS/fast-mode`), in both Python and Starlark. See
  [Python and Starlark](docs/symbols.md#python-and-starlark) ([#188](https://github.com/mennanov/blockwatch/issues/188)).
- Support for Prisma schema files (`*.prisma`), with `//`, `///` and `/* */` comment parsing for `<block>` tags and
  symbols for `datasource`, `generator`, `model`, `view`, `type` and `enum` blocks and their members (`#/Color`,
  `#/Color/RED`, `#/Item/name`, `#/db/provider`, `#/client/provider`). See [Prisma](docs/symbols.md#prisma)
  ([#185](https://github.com/mennanov/blockwatch/issues/185)).
- Dockerfile (and Containerfile) `FROM` stages now have 0-based positional symbols (`#/0`, `#/1`, ...), matching
  Docker's `COPY --from=0`. Unnamed stages can now be referenced directly (for example `apps/*/Dockerfile#/0`), while
  named stages keep their `#/<name>` symbols and unnamed-stage `ARG`, `ENV`, and `LABEL` names stay at the top level. A
  top-level name matching a stage index (such as `LABEL 0=...`) now reports an ambiguous symbol.

### Changed

- Files ending in `.env` now resolve as Dotenv ahead of prefix variants, so `Makefile.env`, `Dockerfile.env`, and
  `Jenkinsfile.env` are read as Dotenv rather than Makefile, Dockerfile, or Groovy. Use `-E Makefile.env=makefile`
  (or `extensions` in `blockwatch.toml`) if a project keeps Makefile syntax in `Makefile.env`.

## [0.21.0] - 2026-11-25

### Added

- Multi-document YAML files (2 or more non-empty documents separated by `---`) now have symbols, with each document
  indexed from 0 (`/0`, `/1`, ...) and its contents nested under it. Files with one non-empty document keep their
  existing paths, and empty or comment-only documents do not take an index. Together with nested compound filters,
  paths such as `k8s/workload.yaml#/~[kind=Rollout][metadata/name=api]/spec/replicas` work directly on multi-document
  manifests.
- Symbol path filters now accept nested keys separated by `/` and chained `[key=value]` conditions on one item, such as
  `#/items/~[kind=Rollout][metadata/name=api]/spec/replicas` and `#/items/~[spec/containers/0/name=web]/kind`. Escape a
  literal `/` in a key segment or filter value as `~1`, and a literal `]` before `[` as `%5D`. Repeated matching keys
  inside one item count that item once instead of failing as ambiguous.

### Changed

- A filter in a symbol path that matches no item now reports `no item matches ~[...]` (or `/parent not found` when the
  path before the filter does not exist). Before, it reported `symbol not found` and suggested `did you mean:` paths.
- Symbol path filters now split conditions and keys before percent-decoding, which changes three forms that worked in
  0.20.0:
  - `][` inside a filter value now starts another condition instead of matching literally; escape the `]` as `%5D`
    (`~[k=a%5D[b]=c]`).
  - `%3D` inside a filter key now decodes to a literal `=` in the key (`~[a%3Db=1]` matches key `a=b`, value `1`)
    instead of separating key from value.
  - A filter segment must start with a literal `~[`; percent-encoded forms such as `~%5B...` or `%7E%5B...` are now
    read as keys, not filters.

### Fixed

- YAML mapping and list symbol ranges no longer include trailing comment lines written after the block. Before, a
  container at the end of a file or mapping could include a following `# ...` comment in its text for `same-as` and
  virtual blocks.

## [0.20.0] - 2026-11-21

### Changed

- **Breaking:** `blockwatch list`, `blockwatch explain`, `--verbosity full`, and `ctx.attrs` in `check-lua` now output
  normalized attribute values (for example, `"asc"` for a bare `keep-sorted`, `"info"` for `severity="InFo"`, and
  `"<=50"` for `line-count="<= 50"`). `affects` and `same-as` are now always arrays of strings, whether written in a tag
  or as a TOML list. A Lua script that reads a value as it was written, such as `ctx.attrs["affects"]` as a string, must
  be updated.
- Invalid attribute values (such as a bad `line-count`, a bad or empty required regex, a blank `check-ai`, `check-lua`,
  or `same-as-paths`, or an unknown `keep-sorted`, `same-as-mode`, `same-as-format`, or `severity` value) now fail as
  soon as the block or `[[block]]` entry is read, rather than only when a validator runs. As a result, `blockwatch list`,
  `blockwatch explain`, runs with `--disable` or `skip-blocks`, untouched blocks under `--only-changed`, and target-only
  files read for `affects` or `same-as` now fail on bad attribute values too. Every such error names the attribute, as
  in ``invalid `line-count` ``.
- An empty `keep-sorted-pattern` is now an error. Before, `keep-sorted-pattern=""` meant no pattern.
- Spaces around the value of `keep-sorted`, `keep-sorted-format`, `same-as-format`, `same-as-mode`, `same-as-paths` and
  `severity` are now ignored. Before, `keep-sorted=" desc "` was an error.
- Building blockwatch from source, as with `cargo install blockwatch`, now needs Rust 1.98 or newer. On an older Rust,
  `cargo` now stops at the start and says which version is needed.

### Fixed

- A `same-as-format` that lists a group twice, such as `value:numeric, value:flat`, is now an error. Before, the last
  entry was used and the first was ignored.
- With `--only-changed` and several files that fail to parse, the error now always shows the file with the lowest
  path. Before, the file shown could change from run to run.
- An invalid number in `line-count` now says why it is invalid, as in `invalid number: number too large to fit in
  target type`. Before, the error said only `invalid number`.
- With `--diff`, a source path in a `---` line that is quoted badly, such as `"a/x\9.py"`, is now an error. Before, it
  was read as `/dev/null`, so the file could resolve to the wrong path.
- When a filter in a symbol path matches no item, `did you mean` now lists only paths that exist. Before, it also listed
  items that lack the rest of the path, such as `steps/~[uses=actions~1checkout@v7]/with/toolchain`.

## [0.19.2] - 2026-11-14

### Added

- In a `[[block]]` entry of `blockwatch.toml`, `affects` and `same-as` can now be TOML lists, such as
  `same-as = ['README.md:version', 'docs/install.md']`. Each entry is one reference, so it can have a comma, as in
  `'README.md#/Install, upgrade'`. A string with the references separated by commas still works. `blockwatch list`
  and `blockwatch explain` show such a list as a JSON array, and `check-lua` scripts get it as an array of strings in
  `ctx.attrs`.

### Fixed

- `blockwatch explain` now lists a validator that the settings turn off under `disabled` when the block has only
  `line-pattern-forbidden` or `same-as-paths`. Before, it listed `line-pattern` or `same-as` only for a block with an
  attribute of that exact name.
- An unknown attribute in a `[[block]]` entry of `blockwatch.toml` now always fails with
  ``unrecognized attribute `keep-sortd` ``. With a value such as `false` or a list, the error used to be about the
  value's type.

## [0.19.1] - 2026-11-13

### Added

- Filter glob targets in `blockwatch.toml` with `target-if = { symbols = ['#/path'], patterns = ['^regex'] }`. Only
  the matched files that have every listed symbol, and that every pattern matches, get the block. Such a file must
  still have the `target`. A run that reads every matched file fails when none of them passes. A diff that touches a
  listed symbol or a pattern's match counts as a change to the entry, so `--diff --only-changed` checks the block. See
  [Glob targets](docs/cli.md#glob-targets).

### Fixed

- A `target-pattern` in `blockwatch.toml` now reads CRLF line ends the way the other patterns do: `$` matches before
  the `\r`. Before, `^MODEL = "a"$` matched no text in such a file and stopped the run, and `^MODEL = .*$` kept the
  `\r` in the block.

## [0.19.0] - 2026-11-12

### Added

- Recognize more variants of Dockerfiles, Jenkinsfiles and Makefiles:
  - after a `-` or `_`, when no `.` follows: `Dockerfile-dev`, `Dockerfile_prod`. `Dockerfile-logo.png` is not a
    Dockerfile;
  - of more names: `Jenkinsfile.release`, `Makefile.am`, `GNUmakefile-local`;
  - of the lowercase spellings: `dockerfile.ci`, `makefile.inc`.

  `Makefile.PL`, `Makefile.SH`, `Makefile.bat` and `Makefile.cmd` are other languages, so they are not read as
  Makefiles.
- Read a copy of a file in the language of the file it copies. A copy ends in `.example`, `.sample`, `.dist`,
  `.template` or `.in`: `config.toml.example` is TOML, and `config.h.in` is C++. Template languages such as `.j2`
  are not stripped.
- Recognize 305 more extensions and file names of the languages blockwatch reads, such as `.babelrc`, `.json5`,
  `Cargo.lock`, `Jakefile`, `.cppm`, `.ino` and `.zshenv`. The list comes from
  [GitHub Linguist](https://github.com/github-linguist/linguist). A name that Linguist gives to several languages,
  such as `.inc` or `.spec`, is still skipped. See [Language detection](docs/cli.md#language-detection).

  A new name of a language with symbols has them too: `.babelrc#/presets` works. A path into a JSON file stops the run
  once the file uses more than JSON, such as trailing commas in `.code-workspace` or JSON5 syntax in `.json5`.

Files that these names match were skipped before, and are now checked. To skip them, add them to `ignore` in the
config file, or pass `--ignore`.

### Changed

- An extension mapping no longer applies to the variants of a name, such as `Dockerfile.ci` or `Containerfile.prod`:
  - With `-E Earthfile=Dockerfile`, `Earthfile` is still a Dockerfile, but `Earthfile.ci` is not. Map the whole name
    instead: `-E Earthfile.ci=Dockerfile`.
  - With `-E Dockerfile=sh`, `Dockerfile` is still read as a shell script, but `Dockerfile.ci` is now read as a
    Dockerfile. Before, it was skipped.
- The longest ending of a file name now picks its language, mapped or not, and the whole name is the longest. Before,
  the shortest ending won. Without mappings, no file changes language. With one, a name in the list keeps its
  language: `-E txt=md` no longer turns `CMakeLists.txt` into Markdown, `-E ts=js` no longer reaches `.d.ts` files,
  and `-E mod=...` no longer reaches `go.mod`. A longer mapping now wins too: `-E y.rs=py` makes `a.y.rs` Python.
- The agent skill that `blockwatch skill` prints is about a third as long: 19 KB instead of 67 KB. It takes less of
  an agent's context each time it loads. The full reference stays in the docs.

## [0.18.1] - 2026-11-11

### Added

- Symbols in Dockerfiles (`Dockerfile`, `Containerfile`, `.dockerfile` and `.containerfile`). `Dockerfile#/GO_VERSION`
  points at the default value of an `ARG` or the value of an `ENV`, and `#/builder/CGO_ENABLED` at a value in a named
  stage. Each `ARG` with a default, each `ENV`, each `LABEL` and each named stage is a symbol. See
  [Dockerfile](docs/symbols.md#dockerfile).
- Recognize Dockerfiles named with a suffix, such as `Dockerfile.ci` and `Containerfile.prod`.
  `Dockerfile.dockerignore` and `Containerfile.dockerignore` are ignored.
- Each release archive has a minisign signature, such as `blockwatch-x86_64-unknown-linux-gnu.tar.xz.sig`.
  `cargo binstall blockwatch` checks it against the public key in the crate. Each release file also has a build
  attestation, which `gh attestation verify` checks. See [Verifying a Download](SECURITY.md#verifying-a-download).

## [0.18.0] - 2026-11-07

### Added

- Symbols in CSS files (`.css`). `theme.css#/:root/--brand` points at the value of `--brand` in the `:root` rule, and
  `#/@media (max-width: 768px)/.card/padding` at a declaration in a rule inside `@media`. Each rule, each at-rule with
  a block and each declaration is a symbol. A value loses `!important` and the comments around it, and a value that is
  one string is decoded. See [CSS](docs/symbols.md#css).

### Changed

- A symbol path can hold a `:`, such as `#/manifest/application/@android:name` or `#/ns::helper`. Before, a reference
  couldn't hold both `#` and `:`, so each `:` had to be written `%3A`. `%3A` still works. Messages now show a `:` as
  written.

### Fixed

- In CSS files, `/*` inside an unquoted `url(...)` no longer starts a comment. Browsers read it as part of the URL. A
  comment left open at the end of a CSS file is now read as a comment, as CSS says, so a tag in it counts.

## [0.17.0] - 2026-11-06

### Added

- Symbols in Dart files (`.dart`). `config.dart#/Invoice/maxLines` points at a field of the class `Invoice`, and
  `#/kApiVersion` at a variable at the top of the file. Each type is a symbol, and so is each field, method, getter,
  setter, named constructor and enum value in it. A named extension's members sit under its name. See
  [Dart](docs/symbols.md#dart).

### Changed

- In a tag that wraps over several comment lines, a longer marker such as `##`, `////` or `---` is now blanked whole,
  in every language with `#`, `//` or `--` comments. So an attribute value that goes on to such a line loses the extra
  characters. For example, in Python, a value that goes on to the line `##a` now holds `a` there, not `#a`. The same
  goes for the stars at the start of a line in a `/* */` comment, such as ` ** `.

### Fixed

- A tag that wraps over several comment lines is no longer reported as malformed when each line starts with a longer
  marker, such as `///`, `////`, `//!`, `##`, `---` or Python's `#:`. This works in every language with `//`, `#` or
  `--` comments. In C and C++, it also works with Doxygen's `///<` and `//!<`. In Markdown, a tag can now wrap over
  several `[//]: # (...)` lines too. In a `/* */` or OCaml `(* *)` comment, it can wrap over lines that start with
  ` ** `.
- In Bash and zsh files, a comment that starts with `#!` is no longer skipped, unless it is the shebang on the first
  line. Before, a tag in such a comment was ignored.
- A string value with one of these line ends now reads as its language reads it:
  - In JavaScript and TypeScript, a backslash before U+2028 or U+2029 joins the two lines. Before, the value kept the
    separator.
  - In a JavaScript or TypeScript template, a lone `\r` line end is `\n`. Before, the value kept the `\r`.
  - In a C++ raw string, a `\r\n` line end is `\n`. Before, the value kept the `\r`.

## [0.16.8] - 2026-11-05

### Added

- Symbols in Makefiles (`Makefile`, `GNUmakefile`, `makefile`, `.mk` and `.mak`). `Makefile#/GO_VERSION` points at
  the value of a variable, and `#/build` at the rule of a target. A value is read as GNU make reads it, without its
  inline comment, and is never expanded. See [Makefile](docs/symbols.md#makefile).

### Fixed

- Some block tags in Makefile comments were not found, such as one after an assignment, as in `VERSION := 1.2 # ...`,
  or one below a `(` that is not part of a reference. Now Makefiles are read with the `makefile-lossless` crate. A
  comment that ends in `\` takes in the next line. A `#` after a rule's `;`, after a backslash, as in `\#`, or inside
  `$(...)` doesn't start a comment.

### Changed

- A block tag in a Makefile is now found on a recipe line whose first character after the tab is `#`, and after any
  `#` in a `define` body. Make reads no comment there, so these tags were not found before. See the known limits in
  [Makefile](docs/symbols.md#makefile).

## [0.16.7] - 2026-11-04

### Added

- Symbols in PHP files (`.php` and `.phtml`). `Invoice.php#/Invoice/STATUS_PAID` points at a class constant,
  `#/Invoice/$perPage` at a property, and `version.php#/$wp_version` at a top-level variable. A
  `define('NAME', value)` call is a symbol too, at `#/NAME`. The namespace is not part of a path. See
  [PHP](docs/symbols.md#php).
- Symbols in shell scripts (`.sh`, `.bash`, `.bashrc`, `.bash_profile` and `.envrc`). `install.sh#/GO_VERSION`
  points at the value of a variable, and `#/log` at a function. A name counts when it is set outside functions, loops
  and subshells. zsh files have no symbols. See [Shell](docs/symbols.md#shell).

### Fixed

- A Python or Starlark string with an escape that Python rejects, such as `"\x4"` or `"\N"`, gave its text as the
  value. Now a path to it stops the run, as a path to a string with a `\N{...}` escape does.

## [0.16.6] - 2026-11-04

### Added

- Symbols in XML files: `.xml`, the MSBuild files (`.csproj`, `.fsproj`, `.vbproj`, `.vcxproj`, `.props`,
  `.targets`), `.xaml`, `.xsd`, `.xsl` and `.xslt`. `pom.xml#/project/version` points at the text of an element, and
  `#/Project/@Sdk` at the value of an attribute. A filter picks one of several elements with one name:
  `#/project/dependencies/~[artifactId=guava]/version`. See [XML](docs/symbols.md#xml).
- A filter picks one of several items that share a path, such as two `ingress` blocks in HCL:
  `#/resource/aws_security_group/web/~[from_port=443]/to_port`. Before, the path was ambiguous. See
  [Picking an item by a key's value](docs/symbols.md#picking-an-item-by-a-keys-value).

### Fixed

- A filter over several items that share a path could read a key of another item, when only that item had the key.
- A filter could pick the wrong item when an item had a syntax error or a string that blockwatch can't decode. Now
  such a path stops the run, as a path to that item does.

## [0.16.5] - 2026-11-03

### Added

- Symbols in Protocol Buffers files (`.proto`). `item.proto#/Item/Color/RED` points at the number of an enum value,
  and `#/Item/name` at the number of a field. Each message, enum and service is a symbol, and so is each field, oneof,
  enum value and rpc in it. The package is not part of a path, and options are not symbols. See
  [Protocol Buffers](docs/symbols.md#protocol-buffers).
- Symbols in HCL files: Terraform and OpenTofu (`.tf`, `.tofu`, `.tfvars`), Nomad (`.nomad`), and `.hcl` files such
  as Terragrunt's. See [HCL](docs/symbols.md#hcl).
- blockwatch now checks the tags in Nomad job files (`.nomad`). Before, it skipped them.

## [0.16.4] - 2026-11-03

### Added

- Symbols in Kotlin files (`.kt` and `.kts`). `Config.kt#/Config/MAX_RETRIES` points at a property of the class
  `Config`, and `#/MAX_RETRIES` at one at the top of the file. Each type is a symbol, and so is each property,
  constructor property, function, enum entry and nested type in it. A companion object's members sit under the class.
  See [Kotlin](docs/symbols.md#kotlin).
- Symbols in Swift files. `Config.swift#/Config/maxRetries` points at a property of the type `Config`, and
  `#/maxRetries` at one at the top of the file. Each type is a symbol, and so is each property, function, enum case and
  nested type in it. An extension's members sit under the type it extends, and an enum case's value is its raw value.
  See [Swift](docs/symbols.md#swift).

### Fixed

- A Java text block with `\u` and a sign, such as `\u+041`, counted as the character, here `A`. Java rejects this
  escape, so a path to the text block now stops the run.
- A Java string in `"` quotes with a line break in it counted as text. Java rejects it, so a path to it now stops the
  run. Before, a string missing its closing quote took in the next line as its value.

## [0.16.3] - 2026-11-02

## [0.16.2] - 2026-10-30

### Added

- Symbols in Java files. `Config.java#/Config/MAX_RETRIES` points at a field of the class `Config`, and
  `#/Config/Mode/RED` at an enum constant. Each type is a symbol, and so is each field, method, enum constant and
  nested type in it. A text block counts as the text Java reads, without the indentation its lines share. See
  [Java](docs/symbols.md#java).
- Symbols in C# files. `Config.cs#/Acme/Billing/Config/MaxRetries` points at a constant of the class `Config` in the
  namespace `Acme.Billing`. Each type is a symbol, and so is each field, property, method, event, enum member and
  nested type in it. A raw string counts as the text C# reads, without the white space before its closing quotes. See
  [C#](docs/symbols.md#c).

### Changed

- Projects now install the agent skill as a short stub that runs `blockwatch skill` each time an agent loads it. So the
  skill always matches the installed version. Before, projects saved the whole skill, which went stale until an agent
  saved it again after an upgrade. A saved copy now tells the agent to replace it with the stub. See
  [Annotating Codebases with AI Agents](docs/agents.md).
- The agent skill now loads when a change touches something that another place must match, such as an enum and its
  docs, or a list that must stay sorted. It also loads for files with block tags, or that `blockwatch.toml` points at.
  Before, it loaded for every code change. This applies to the Claude Code plugin too.

### Fixed

- A path into a YAML file with lists or mappings nested hundreds of levels deep, such as `a: [[[...]]]`, no longer
  crashes blockwatch with a stack overflow.

## [0.16.1] - 2026-10-28

### Added

- Symbols in Go, C, C++, Python, Starlark, Rust, TypeScript and JavaScript files. `consts.go#/MaxPorts` points at a
  top-level constant, variable, type or function, and `limits.h#/MAX_PORTS` at a macro. A value is the initializer as
  written, such as `20 * 1024 * 1024`, so `same-as` can compare it with a constant in another file without a
  `target-pattern`. A syntax error stops the run only for the names near it. See
  [Programming languages](docs/symbols.md#programming-languages),
  [Go](docs/symbols.md#go), [C and C++](docs/symbols.md#c-and-c),
  [Python and Starlark](docs/symbols.md#python-and-starlark), [Rust](docs/symbols.md#rust) and
  [TypeScript and JavaScript](docs/symbols.md#typescript-and-javascript).

## [0.16.0] - 2026-10-24

### Changed

- Without `same-as-pattern`, `same-as` compares each line that isn't blank as one value. Before, the whole block was
  one value, so `same-as-mode` and `same-as-format` didn't work on a block of several lines. For example,
  `same-as-mode="single"` passed with two lines, `subset` failed on a line that the target had, and `numeric` reported
  that `1` and `2` together are not a number ([#179](https://github.com/mennanov/blockwatch/issues/179)).
- Without `same-as-mode`, a block without `same-as-pattern` compares in `sequence` mode. So it still fails when its
  lines differ from the target's or come in another order. A block with a pattern still compares in `set` mode.
- A block without `same-as-pattern` now fails when its target's pattern finds a value more than once, or in another
  order: `["1.2.3"] != ["1.2.3", "1.2.3"]`. Before, the default `set` mode ignored this. To keep the old result, add
  `same-as-mode="set"`, or `same-as-mode="subset"` when the target may hold other values too.
- `same-as` now fails on two empty blocks, as it does on a pattern that matches nothing. The message for both is
  `this block or its target has no values to compare`.
- `same-as-paths` no longer needs `same-as-pattern`. Without one, each line of the block must be a path, in sorted
  order.
- An attribute that changes how a validator works now stops the run on a block without the validator's main
  attribute. Before, it did nothing there. For example, `same-as-mode="sequence"` on a target let values in another
  order pass. The attributes are:
  - `same-as-mode` and `same-as-format`, without `same-as` or `same-as-paths`;
  - `same-as-pattern`, without `same-as`, `same-as-paths` or `name`, because only a block with a name can be a target;
  - `keep-sorted-pattern` and `keep-sorted-format`, without `keep-sorted`;
  - `line-count-pattern`, without `line-count`;
  - `check-ai-pattern`, without `check-ai`;
  - `check-lua-pattern` and `check-lua-timeout`, without `check-lua`.

### Fixed

- An empty alternative in braces now matches, so `{,sub/}a.yml` matches both `a.yml` and `sub/a.yml`. Before, it
  matched only `sub/a.yml`, with no error. This was true of every glob: a `[[block]]` target, `same-as-paths`, the
  `ignore` setting and `--ignore`, and a path argument ([#177](https://github.com/mennanov/blockwatch/issues/177)).

## [0.15.0] - 2026-10-21

### Changed

- In Markdown, a `<!--` is a comment only where HTML is kept as it is: in an HTML block or in raw HTML in a line of
  text. These were read as comments before and are not now:
  - the alt text of an image: `![Logo <!-- x -->](logo.png)`;
  - the title of a link: `[Docs](docs.md "<!-- x -->")`;
  - an escaped `<`: `\<!-- x -->`.

  In a line of text, `<!-->` is now a whole comment, so a tag after it on that line is not read.

### Fixed

- In Markdown, blockwatch skipped every tag after a fenced code block that holds a line like `` ``` `` indented by 4
  spaces or a tab, or `` echo x``` ``. Such a line closed the code block too early, so the rest of the file became
  code. The run gave no error. Now such a line stays in the code block, as CommonMark says
  ([#176](https://github.com/mennanov/blockwatch/issues/176)).

## [0.14.2] - 2026-10-21

### Added

- `line-count-pattern` makes `line-count` count only the lines that match the regex. For example,
  `line-count="<=20" line-count-pattern='^"\w+",$'` skips comments and blank lines in a list. See
  [`line-count`](docs/validators/line-count.md).
- `blockwatch explain FILE:BLOCK_NAME` checks one named block and prints it as JSON: its attributes, the text its
  validators read and where that text is. For example: `blockwatch explain package.json:version`. The output also lists
  the validators the block asks for but the settings turn off (`"disabled"`). Under `"checks"`, it shows what each
  validator saw:
  - `same-as`: each record the pattern matched, with its line, on both sides, and the reason of each mismatch.
  - `keep-sorted` and `keep-unique`: the value each line gives, up to the first line out of order or repeated.
  - `line-pattern`: what each pattern matched on each line, up to the first line that fails.
  - `affects`: whether the block changed, and for each target, whether it changed or why it doesn't resolve.
  - `line-count`: the value each line gives, how many lines count, and the rule they were checked against.
  - `check-lua`: the `content` and `ctx.affects` the script got, and the message it returned.
  - `check-ai`: the model, the prompt it was sent and its answer.

  `"with_diff"` says whether `--diff` was given. Without it, no block counts as changed. Violations go to stderr, and
  the exit code is the same as for a normal run. See [The `explain` Command](docs/cli.md#the-explain-command).

### Changed

- A message of `affects` or `same-as` about a whole-file target shows the path alone, without `file` in front. For
  example: `Block a.py:b at line 1 is modified, but config.json is not`.

### Fixed

- A `check-lua` script got no `ctx.affects` entry for a block target that the run didn't check, such as with
  `--only-block` or `--diff --only-changed`. Now `ctx.affects` holds the same targets in every run.

## [0.14.1] - 2026-10-17

### Changed

- The error for a wrong `keep-sorted`, `keep-sorted-format`, `same-as-mode`, `same-as-format` or `BLOCKWATCH_LUA_MODE`
  value now has one form, such as `invalid keep-sorted "up" (expected asc or desc)`. It lists the valid values.
  `keep-sorted-format` did not list them before.
- `same-as-mode`, `same-as-format` and `BLOCKWATCH_LUA_MODE` ignore upper and lower case, so `Numeric` and `Safe` work
  like `numeric` and `safe`. `keep-sorted` and `keep-sorted-format` already did.
- A message about a block of `keep-sorted`, `keep-unique`, `line-count`, `line-pattern`, `check-ai` or `check-lua` now
  says `at line 3` where it said `defined at line 3`, as the messages of `affects` and `same-as` always did. For
  example: `Block src/a.rs:limits at line 3 has an out-of-order line 5 (asc)`.
- Every error now starts with a lowercase letter and has no period at the end. Before, about 30 started with a capital
  letter or ended with a period. For example: `failed to read file "a.py"`, `could not find the repository root
  directory` and `malformed block tag at line 1, column 4. If this is not meant as a tag, put it in backticks`. An
  error that gives advice in a second sentence keeps that sentence. An error that starts with a name, such as `API` or
  `Lua`, keeps its capital letter.

## [0.14.0] - 2026-10-16

### Added

- `same-as-pattern` can compare a key with its value. Every named group, such as `(?P<code>\d+)` and
  `(?P<message>.+)`, takes part, and each match is one record. So a message that moves to another code fails, even
  though the messages alone still agree. Both patterns need the same groups. Each group can have its own
  `same-as-format`, such as `name:identifier,value:numeric`. See
  [Compare several groups](docs/validators/same-as.md#compare-several-groups) and
  [A format for each group](docs/validators/same-as.md#a-format-for-each-group)
  ([#99](https://github.com/mennanov/blockwatch/issues/99)).

### Changed

- A `same-as-pattern` with named groups other than `value` now compares them too. Before, only `value` counted, or the
  whole match when the pattern had no `value` group. To keep comparing only `value`, change the other groups to
  `(?:…)`.
- An error about the `same-as-mode`, `same-as-format` or `same-as-pattern` of a block with `same-as` or
  `same-as-paths` now shows the block, such as `invalid same-as attributes on block src/config.rs:limits at line 3`.
  Before, it showed only the bad value.

## [0.13.0] - 2026-10-15

### Added

- A symbol path can point at a section of a Markdown file (`.md`, `.markdown`, `.mdx`) by its headings. For example,
  `docs/cli.md#/CLI Reference/Run Modes` is the `## Run Modes` section under the `# CLI Reference` title. So
  `affects` and `same-as` can point at a section, and a `[[block]]` entry can wrap one, with no tags in the file. See
  [Markdown](docs/symbols.md#markdown) ([#175](https://github.com/mennanov/blockwatch/issues/175)).

### Changed

- Messages now show a space inside a key of a symbol path as written. Markdown headings almost always hold spaces, so
  a path to a section reads like the file: `docs/cli.md#/CLI Reference/Run Modes`, not
  `docs/cli.md#/CLI%20Reference/Run%20Modes`. A space at the start or end of a key still shows as `%20`. In any file,
  an `affects` or `same-as` violation on a key with a space gets a new hash, so update any `--suppress` address with
  four parts that points at it.

### Fixed

- The skill that `blockwatch skill` prints no longer adds blocks to the project that saves it. Before, a saved skill
  added six named blocks, such as `validator-catalog` and `json-paths`, to `blockwatch list` and to the
  `--verbosity summary` counts. Save the skill again with `blockwatch skill` to remove them
  ([#174](https://github.com/mennanov/blockwatch/issues/174)).

## [0.12.0] - 2026-10-15

### Changed

- A `blockwatch-suppress:` line with no address now fails the run with `invalid suppression address`. Before,
  blockwatch ignored it.
- Messages now show a non-ASCII key in a symbol path as written, such as `data.toml#/täble/key`. Before, they showed
  `data.toml#/t%C3%A4ble/key`. An `affects` or `same-as` violation on such a key gets a new hash, so update any
  `--suppress` address with four parts that points at it.

### Fixed

- `--suppress-from` no longer crashes on a line with a non-ASCII character, such as `❌` or `—`, near its start.
  Before, such a line could make blockwatch exit with code 101, even when the code had no violations
  ([#172](https://github.com/mennanov/blockwatch/issues/172)).
- blockwatch no longer crashes on a file that holds a tag and one of these:
  - in Scala, a `/*` comment that is never closed;
  - in Markdown, a `[//]:` line with no title, such as `[//]: #`, or with a quote in its destination, such as
    `[//]: it's (text)`.
- In Markdown, a tag in a `[//]:` title that starts on the next line is now reported on that line. Before, it was
  reported on the `[//]:` line.
- A Lua error in a `check-lua` script now shows the script and the line, such as `check.lua:3:`. Before, it showed a
  file of blockwatch's own source code: `src/validators/check_lua.rs:309:3:`.
- `blockwatch list`, the JSON violations and the SARIF log now come out in the same order on every run. Files are
  sorted by path, and the violations in a file by line, column and validator. Before, the order changed from run to
  run.
- A pattern with its `value` group in one branch, such as `^(?:none|(?P<value>\w+))$`, now skips a match of the other
  branch, such as `none`. This applies to `keep-sorted-pattern`, `keep-unique`, `same-as-pattern`, `check-ai-pattern`
  and `check-lua-pattern`. Before, such a match gave its whole text as a value, so `keep-unique` could report a false
  duplicate ([#173](https://github.com/mennanov/blockwatch/issues/173)). A `target-pattern` match like that now stops
  the run. Before, the block's content was the whole match.

## [0.11.3] - 2026-10-15

### Fixed

- A block with `keep-unique-pattern` now fails the run with ``unrecognized attribute `keep-unique-pattern` ``. Before,
  blockwatch accepted the attribute and ignored it, so `keep-unique` compared whole lines. Put the regex in
  `keep-unique` itself: `keep-unique="(?P<value>\w+)"`.

## [0.11.2] - 2026-10-15

### Added

- blockwatch now supports Lean (`.lean`), OCaml (`.ml`, `.mli`) and MDX (`.mdx`) files. Before, it skipped them, so
  their tags were never checked. In MDX, put tags in JavaScript comments, such as `{/* <block> */}`.

### Fixed

- In JSX and TSX, the braces around a `{/* <block> */}` tag are no longer block content. Before, the `}` after a start
  tag and the `{` before an end tag were part of the block, so e.g. `keep-sorted` reported a correctly sorted list.

## [0.11.1] - 2026-10-14

### Added

- blockwatch is on PyPI, as `blockwatch-cli`: `pipx install blockwatch-cli` or `uv tool install blockwatch-cli`. On
  PyPI, `blockwatch` is a different project ([#170](https://github.com/mennanov/blockwatch/issues/170)).
- The pre-commit hooks pass their `args` to blockwatch. For example, `args: [ --only-changed ]` checks only the blocks
  that the commit changed. See [Checking Only Changed Blocks](docs/ci.md#checking-only-changed-blocks).

### Changed

- The pre-commit hooks now install a prebuilt blockwatch from PyPI, as `blockwatch-cli`. Before, pre-commit downloaded
  a Rust toolchain if needed and compiled blockwatch, so the first run took minutes. Now it takes seconds
  ([#170](https://github.com/mennanov/blockwatch/issues/170)).
- The skill that `blockwatch skill` prints now sets up the pre-commit hook from this repository, instead of a local
  hook. So contributors to a project don't need to install blockwatch.

## [0.11.0] - 2026-10-14

### Added

- `line-pattern-forbidden="<regex>"` fails a block when one of its lines matches the regex. For example,
  `line-pattern-forbidden="localhost"` keeps `localhost` out of a production config. Before, this needed a `check-lua`
  script, because the regex syntax has no look-ahead. See
  [Forbidden text](docs/validators/line-pattern.md#forbidden-text)
  ([#171](https://github.com/mennanov/blockwatch/issues/171)).

### Changed

- blockwatch now exits with `2`, not `1`, when the run can't finish. For example: a malformed tag, a missing config
  file, or `check-ai` without an API key. So `1` now means only that an `error` violation was found, and a script can
  tell the two apart. See [Exit Codes](docs/cli.md#exit-codes)
  ([#146](https://github.com/mennanov/blockwatch/issues/146)).

## [0.10.5] - 2026-10-13

### Added

- The `target` of a `[[block]]` entry in `blockwatch.toml` can now be a glob, such as
  `plugins/*/package.json#/version`. The entry then declares a block in each file that matches, so a plugin added later
  gets the rule too. A glob that matches no file stops the run. See [Glob targets](docs/cli.md#glob-targets)
  ([#167](https://github.com/mennanov/blockwatch/issues/167)).
- `same-as-format="flat"` compares names whose words break in different places, or not at all. It keeps only the
  lower-cased letters and digits, so `CronTab` equals `crontab`, `cron-tab` and `CRON_TAB`. See
  [Flat comparison](docs/validators/same-as.md#flat-comparison)
  ([#168](https://github.com/mennanov/blockwatch/issues/168)).
- blockwatch now checks more file types with the grammars it already has. Before, it skipped them, so their tags were
  never checked. A mapping set with `-E` or in `blockwatch.toml` still wins.
  - Bash: `.zsh`, `.bashrc`, `.bash_profile`, `.zshrc`, `.envrc`
  - C/C++: `.cxx`, `.hh`, `.hpp`, `.hxx`
  - GraphQL: `.graphqls`
  - HCL: `.tofu`
  - HTML: `.xhtml`
  - JavaScript: `.mjs`, `.cjs`
  - JSON: `.webmanifest`
  - Lua: `.rockspec`
  - Makefile: `GNUmakefile`, `.mak`
  - Python: `.pyw`
  - Ruby: `Gemfile`, `Rakefile`, `Podfile`, `Brewfile`, `Fastfile`, `Vagrantfile`, `.gemspec`, `.podspec`, `.rake`,
    `.ru`, `.builder`, `.jbuilder`
  - Starlark: `BUCK`, `Tiltfile`
  - TOML: `Pipfile`
  - TypeScript: `.mts`, `.cts`
  - XML: `.csproj`, `.fsproj`, `.vbproj`, `.vcxproj`, `.props`, `.targets`, `.xaml`, `.xsd`, `.xsl`, `.xslt`
  - YAML: `.cff`

  `Pipfile`, `.webmanifest` and `.cff` files also have [symbols](docs/symbols.md), such as `Pipfile#/packages/requests`.

## [0.10.4] - 2026-10-13

### Added

- A symbol path can pick a list item by the value of one of its keys, not only by its position:
  `#/services/~[name=web]/port`. So the path still points at the same item after someone adds an item above it.
  Exactly one item must match. Keys such as `[python]` read as before. See
  [Picking an item by a key's value](docs/symbols.md#picking-an-item-by-a-keys-value)
  ([#163](https://github.com/mennanov/blockwatch/issues/163)).

## [0.10.3] - 2026-10-13

### Added

- `same-as-paths="services/*/"` compares a block with the paths in the repository that match a glob. So a list in the
  docs fails the run when it misses a directory or a file, such as a new service. It needs `same-as-pattern`, which
  picks the names from both the block and the paths. See
  [Paths as targets](docs/validators/same-as.md#paths-as-targets)
  ([#161](https://github.com/mennanov/blockwatch/issues/161)).
- `same-as-format="identifier"` compares names written in different styles. So `PreExistingFailure` equals
  `pre-existing-failure`, `pre_existing_failure` and `PRE_EXISTING_FAILURE`. See
  [Identifier comparison](docs/validators/same-as.md#identifier-comparison)
  ([#164](https://github.com/mennanov/blockwatch/issues/164)).
- A `[[block]]` entry in `blockwatch.toml` can now wrap a whole file, or the text that a `target-pattern` regex
  matches in it, not only a symbol. So a file that must not hold a tag can still carry rules, such as a prompt or a
  module that a build copies as it is. This works even in a file that blockwatch has no grammar for, such as `.txt`.
  The pattern must match exactly once, or the run stops. See
  [Blocks in the Config File](docs/cli.md#blocks-in-the-config-file)
  ([#162](https://github.com/mennanov/blockwatch/issues/162)).

## [0.10.2] - 2026-10-12

### Added

- A quoted attribute value can now hold its own kind of quote, with a backslash before it:
  `keep-unique="\"(?P<value>[a-z]+)\""`. The backslash stays in the value, and a regex reads `\"` as `"`. Before, the
  value ended at that quote, and the run stopped with `Malformed block tag`. So a quoted value can no longer end in one
  backslash: `name="foo\"` now fails with `Malformed block tag`
  ([#158](https://github.com/mennanov/blockwatch/issues/158)).

### Fixed

- A tag that goes on over several `//` or `#` comment lines in a row no longer fails the run with
  `Malformed block tag`. rustfmt makes this shape when `wrap_comments` is on and a tag is longer than `comment_width`
  ([#153](https://github.com/mennanov/blockwatch/issues/153)).
- A pattern or a reference that a formatter split over two lines now fails the run with an error that says so. Before,
  a split `keep-sorted` or `keep-unique` pattern matched no line, and the rule passed without checking anything
  ([#154](https://github.com/mennanov/blockwatch/issues/154)).
- A symlink to a file is no longer checked as a second copy of that file. Before, when `CLAUDE.md` was a symlink to
  `AGENTS.md`, every violation in `AGENTS.md` was reported twice. A dangling symlink, or one that points outside the
  repository, no longer stops the run either ([#159](https://github.com/mennanov/blockwatch/issues/159)).
- With `--diff --only-changed`, a diff that adds or changes a symlink no longer marks the blocks of the file it points
  at as changed. Before, adding `CLAUDE.md` as a symlink to `AGENTS.md` could report an `affects` violation under
  `CLAUDE.md`. A diff that adds a dangling symlink no longer stops the run with `diff target ... does not exist`.
- An `affects` reference through a symlink now sees the changes to the file the link points at. Before, when
  `CLAUDE.md` was a symlink to `AGENTS.md`, `affects="CLAUDE.md:r"` reported `CLAUDE.md:r is not` modified, even when
  the diff changed the block `r` in `AGENTS.md`.
- `same-as` now reports a violation when the block's `same-as-pattern` finds no values and the target's finds some.
  Before, `same-as-mode="subset"` passed in this case, because an empty list is a subset of any list. So a typo in the
  pattern turned the rule into a check that could never fail
  ([#157](https://github.com/mennanov/blockwatch/issues/157)).
- A `same-as` violation in the `set` or `subset` mode now lists each value once, at its first position. Before, a value
  that repeated in a block repeated in the message too: `missing from target: ["beta", "beta", "beta"]`
  ([#160](https://github.com/mennanov/blockwatch/issues/160)).
- The prebuilt `x86_64-unknown-linux-gnu` binary now needs glibc 2.28 instead of 2.38. It starts on RHEL 8 and 9,
  Debian 11 and 12, and Ubuntu 20.04 and 22.04, and `blockwatch-installer.sh` installs it there. Before, it failed with
  ``version `GLIBC_2.38' not found``, and the installer stopped with `no compatible downloads were found`
  ([#156](https://github.com/mennanov/blockwatch/issues/156)).
- Tag text inside backticks in a comment, such as ``# checks the `<block>` rules``, is no longer read as a tag. Before,
  it opened a block that was never closed, so the run stopped with `Block at line N is not closed` and reported no
  violations. This error now shows the line and column of the start tag, instead of the first line of its comment. It
  and the other errors about a tag now say to put text that is not meant as a tag in backticks
  ([#155](https://github.com/mennanov/blockwatch/issues/155)).

## [0.10.1] - 2026-10-10

## [0.10.0] - 2026-10-07

### Added

- `--only-block FILE:BLOCK_NAME` checks only the listed blocks, and `--skip-block FILE:BLOCK_NAME` checks every block
  but those. Repeat a flag to list more blocks. A violation of a named block prints an address that starts with
  `FILE:BLOCK_NAME`, so you can copy it from there. The `only-blocks` and `skip-blocks` keys of `blockwatch.toml` set
  the same lists for a project, and a flag replaces them. `affects` and `same-as` can still refer to a skipped block,
  and `blockwatch list` still shows it. An address that matches no block fails the run, so a renamed block can't
  quietly turn its checks on or off. Before, a run could pick files and validators, but not single blocks
  ([#150](https://github.com/mennanov/blockwatch/issues/150)).

## [0.9.0] - 2026-10-07

### Added

- `blockwatch skill` prints the skill for AI agents as a complete `SKILL.md`, for the installed version. Save it with
  `blockwatch skill > .claude/skills/blockwatch/SKILL.md`, or into your agent's skills directory. The saved skill
  records its version, and after an upgrade it tells the agent to save it again. Before, the README had agents
  download the skill from GitHub, and the copy went stale. The Claude Code plugin now runs `blockwatch skill` each time
  it loads the skill.

### Changed

- The agent skill now loads whenever an agent writes or changes code, and the agent adds blocks as it writes, even in a
  project that has none yet. Before, the skill applied only to a project that already used blockwatch. The agent still
  annotates a whole project only when you ask.

- An argument that selects no file to check fails the run. Before, it checked nothing and passed. This happened with
  a typo such as `'scr/**/*.py'`, with `notes.txt`, whose extension is not supported, and with a file that
  `.gitignore` or `--ignore` leaves out. With `--only-changed`, an argument only has to select a file in the
  repository, not a changed one.
- An unknown `BLOCKWATCH_LUA_MODE` value, such as `Safe`, stops a run that checks a `check-lua` block. The error
  lists the valid values. Before, it quietly meant `sandboxed`, so a script lost `os` and `io` with an error that didn't
  mention the variable. An empty value still means `sandboxed`.
- `--diff` accepts an empty diff, which is what `git diff` prints when nothing changed. `--diff` then checks every
  block, and `--diff --only-changed` checks none. Before, the run failed with `diff in stdin is empty.` So
  `git diff --patch | blockwatch --diff`, as the README shows it, failed on a clean tree and after `git add`.

### Fixed

- A project that saved the agent skill in its tree failed every run with
  `failed to canonicalize path "docs/validators/README.md"`. The skill had block tags that point at files in the
  blockwatch repository. Upgrade, then save the skill again with `blockwatch skill`.
- The output of `blockwatch list` now ends with a newline. Before, it ended at the closing `}`, so the shell prompt
  started on the same line, and `while read` skipped the last line.
- `--help` recommended `--only-changed` for hooks and CI. It now recommends `--diff` alone, like the docs and the
  shipped hooks. Only a full scan catches a change that breaks a block in a file it never touched.
- The `--help` line for `-e`/`--enable` said "Enable a validator". It now says the flag runs only the validators it
  lists. So `-e check-ai` no longer reads like it adds `check-ai` to the ones that already run.
- A path argument selects the file or directory it points at. `./src/x.py`, `src`, `src/`, `.` and an absolute path
  used to match no file. A file whose name is also a glob, such as `app/[id].tsx`, is now checked itself, instead of
  `app/i.tsx`. Paths and globs still start from the repository root, from any directory.
- Some documented commands piped in the staged diff, but blockwatch reads the files on disk. With unstaged changes,
  the run checked other content than the diff showed. So a broken commit could pass, and a correct one could fail. The
  pre-commit framework hooks were not affected.
  - The plain Git hooks in [Plain Git Hook](docs/ci.md#plain-git-hook) and in the agent skill now stop, and ask you to
    stage or stash the unstaged changes.
  - The staged-diff examples in `--help`, the README, `docs/cli.md` and the agent skill now pipe
    `git diff --patch HEAD`. It covers staged and unstaged changes.
- `--verbosity summary` printed `1 blocks`, `1 checks`, `1 violations` and `2 needs --diff`. It now prints `1 block`,
  `1 check`, `1 violation` and `2 need --diff`. A script that looks for these words in the line must accept both
  forms ([#143](https://github.com/mennanov/blockwatch/issues/143)).
- When the program that reads the output stops early, such as `head`, blockwatch now stops writing without an error.
  Before, it printed `Broken pipe (os error 32)` and exited with 1. Now the exit code depends only on the violations.
  This covers `list`, `--verbosity` and the violations on stderr
  ([#142](https://github.com/mennanov/blockwatch/issues/142)).
- One file that is not valid UTF-8, such as a Latin-1 file, stopped the whole run with
  `stream did not contain valid UTF-8`. This happened even when the file had no blocks, and even with `--ignore` when
  a diff from `--diff` touched the file. Now such a file is skipped if it has no blocks. If it has blocks, the run
  fails with an error that shows the file and how to skip it
  ([#139](https://github.com/mennanov/blockwatch/issues/139)).

## [0.8.1] - 2026-10-05

### Changed

- `check-ai` uses `gpt-5.4-nano` by default, instead of `gpt-5-nano`. It costs more per token. To keep the old model,
  set `BLOCKWATCH_AI_MODEL=gpt-5-nano`.
- `blockwatch list --help` shows only the flags `list` takes: `--diff`, `--only-changed`, `--config`, `-E` and
  `--ignore`. `list` now rejects `--enable` and `--disable`, which it used to ignore.

## [0.8.0] - 2026-10-05

### Added

- A config file. `blockwatch.toml` at the repository root holds the settings that stay the same for a project:
  `ignore`, `extensions`, `enable` and `disable`, one for each flag. The file's ignore globs and extension mappings
  add to the flags', and a flag wins for the same extension. `--enable` or `--disable` on the command line replaces
  the file's selection. An unknown key or a bad value fails the run, and the error quotes it. `--config FILE` reads
  another file instead. See [Config File](docs/cli.md#config-file).
- Blocks in the config file. A `[[block]]` entry in `blockwatch.toml` declares a block around a symbol, such as
  `target = 'package.json#/version'`, with the attributes a tag would have. So `package.json`, which can't hold a
  comment, can have rules, and a key in a TOML or YAML file can have them without tags. A symbol can have one such
  block. Its content is what a reference to the symbol
  reads: a scalar's value, or the text of an object, a list or a table. Its violations are reported in that file. A
  named one is found by references such as `affects="package.json:react-version"`, as a tag is. It counts as changed
  when the diff touches the symbol or the entry, so `--diff --only-changed` checks a block whose entry you edited.
  `blockwatch list` shows the config line that declares it, as `config_line`. A target that does not resolve fails
  the run, and the error shows the entry's line. See
  [Blocks in the Config File](docs/cli.md#blocks-in-the-config-file).

### Changed

- **Breaking:** the pre-commit hooks `blockwatch` and `blockwatch-commit-msg` check every block in the repository, not
  only the blocks the staged diff touched. `affects` still checks the staged diff. A violation anywhere in the
  repository now fails the commit, so run `blockwatch` once before you bump `rev`. To check only the changed blocks, see
  [Checking Only Changed Blocks](docs/ci.md#checking-only-changed-blocks).
- A run over the whole repository is much faster. A file is parsed only when it contains `<block` or `</block`, and
  most files contain neither. On the kubernetes repository, a run takes about 1 s instead of 15 s. As a result, in a
  file without a start tag, an end tag with a space in it, such as `</ block>`, is no longer reported.

### Fixed

- The pre-commit hooks no longer fail when nothing is staged, as under `pre-commit run --all-files` or
  `git commit --amend`. They run `blockwatch` without `--diff` then.
- A comment such as `// only <block, filesystem> is tested` no longer fails the run with `Malformed block tag`.
  `<block` and `</block` start a tag only when whitespace follows them or the comment ends there.

## [0.7.0] - 2026-09-28

### Added

- Support for JSON (`.json`, `.jsonc`) files.
- Symbol references in `same-as` and `affects`. `same-as="package.json#/dependencies/inngest"` compares the block
  with the value at that path in a JSON, TOML or YAML file, and `same-as="#/version"` with one in the block's own
  file. A value that holds other values, such as an object, a table or a list, is compared as its source text.
  `affects="package.json#/version"` is satisfied only when the diff touches that key, not when anything else in the
  file changes, and a `check-lua` script sees that target in `ctx.affects`, named `#/version`, with its value as its
  content. A missing or ambiguous symbol is reported as a violation. A target file with a syntax error fails the run,
  and a JSON trailing comma counts as one.
  - In a TOML file, a path follows TOML's own keys, however they are written: `[tool.ruff]` with `line-length = 88`,
    and `tool.ruff.line-length = 88`, are both `#/tool/ruff/line-length`. The entries of an array of tables count from
    0, as in `#/bin/0/name`.
  - A TOML table covers every place it is written. `affects="Cargo.toml#/package"` is satisfied by a change under
    `[package.metadata.docs]` too, and `same-as` compares the text of every place, in order.
  - Invalid TOML fails the run, and a duplicate key counts as invalid.
  - In a YAML file, block and flow style give the same paths, and a string compares as the text YAML reads, `|` and
    `>` blocks included. An alias (`*name`) is not a symbol, so a path to it or through it is reported as not found.
    A file holding several documents fails the run, since a path cannot say which one it means.

### Changed

- **Breaking:** `#` is now reserved in target references to introduce symbol references (`file#/path` or `#/path`).
  Consequently, block names containing `#` (`file:block#name`) are rejected as invalid, and files with `#` in their
  path can no longer be addressed. Combining `#` and `:` in the same reference is prohibited.

## [0.6.0] - 2026-09-15

### Changed

- **Breaking:** the JSON diagnostic contract now defines `range.end.character` as exclusive (`[start, end)`,
  advancing it by one past the last highlighted character) to align with SARIF and LSP conventions.

### Fixed

- SARIF violation ranges are now half-open `[start, end)` (1-based, exclusive end character),
  fixing single-character highlights appearing as zero-width cursors and off-by-one under-highlighting in SARIF
  viewers.
- Unexpected closed block parser errors now report the 1-based character column (`column {}`)
  instead of a 0-based byte offset (`position {}`), matching malformed tag errors.

## [0.5.5] - 2026-09-12

### Fixed

- Deleting the lines immediately above a block no longer counts as a change to that block. `affects` reported the
  blocks it points at as out of date when nothing needed updating, and — the worse half — treated a target that had
  only lost lines above it as updated, silently dropping a violation that should have been reported. With
  `--only-changed`, a block left untouched this way is no longer pulled into the run at all, so its other rules stop
  re-running too. Deleting every line of a block's content still counts as a change to it.
- Rewriting a block's start tag across two or more extra lines no longer counts as a change to the block's content.
  `affects` reported the blocks such a block points at as out of date when nothing needed updating, and — the worse
  half — treated a target whose own tag had been rewritten this way as updated, silently dropping a violation that
  should have been reported. Reformatting a tag now leaves `is_content_modified` false, whichever language the file
  is in.

## [0.5.4] - 2026-09-10

### Added

- `--suppress-from FILE`, repeatable, reads suppression addresses from `blockwatch-suppress: ADDRESS` lines in a text
  file. The prefix is matched case-insensitively and every other line is ignored, so an ordinary commit message is
  valid input and a suppression can travel with the commit that needs it instead of living in the CI configuration.
  The path may point anywhere the run can read, so a `commit-msg` hook can pass the message file Git hands it even
  from a linked worktree, where that file sits outside the tree being checked.
- A second [pre-commit](https://pre-commit.com) hook id, `blockwatch-commit-msg`, runs the same check at the
  `commit-msg` stage and feeds the message being written to `--suppress-from`. The original `blockwatch` hook is
  unchanged, so an existing configuration keeps working; see [CI Integration](docs/ci.md) for which one to pick and for
  the extra install step a `commit-msg` hook needs.

### Fixed

- The `rev:` of the [pre-commit](https://pre-commit.com) snippets in the README and in
  [CI Integration](docs/ci.md) named releases that were stale or, in one case, had never been published. Both
  now name the current release, and the release process keeps them and the SARIF sample output in step from
  here on.

## [0.5.3] - 2026-09-05

### Added

- `--format sarif` writes the violations as a [SARIF 2.1.0](https://docs.oasis-open.org/sarif/sarif/v2.1.0/sarif-v2.1.0.html)
  log on stderr, in place of the JSON diagnostics, for GitHub code scanning and anything else that reads the format. A
  violation's address travels with it as a `partialFingerprints` entry, so a consumer can match it against the same
  violation in a later run, and a suppressed violation carries SARIF's own `"suppressions": [{"kind": "external"}]`.
  Unlike the JSON diagnostics, a SARIF log is written even by a run that found nothing.

## [0.5.2] - 2026-09-04

### Added

- `--suppress FILE[:BLOCK_NAME[:VALIDATOR[:HASH]]]`, repeatable, stops reported violations failing the run without
  editing the source it points at. Blocks with no `name` have no address of their own, so their violations can only be
  suppressed by a file-wide address.

### Changed

- Diagnostics carry two new fields: `address` (absent for an unnamed block) and `suppressed` (absent unless true).

## [0.5.1] - 2026-08-28

### Added

- `affects`, `same-as` and `check-lua`'s `ctx.affects` accept a whole file as a target, written without a `:`
  (`affects="config/schema.json"`). Nothing is parsed out of the file, so formats that cannot declare a block — JSON,
  `.env`, lockfiles, plain-text fixtures — can now be linked to. `affects` counts the target as modified when the diff
  touches the file at all; `same-as` compares against the file's entire content, read under the referencing block's
  `same-as-pattern`; a `ctx.affects` entry for a whole file carries the file's text and no `name`.

### Fixed

- A `<block>` tag written inside a string is no longer picked up as a real rule in GraphQL, nor in the JSON form of a
  Dockerfile instruction (`CMD ["# ..."]`).

### Changed

- A reference whose block name is empty (`affects="config.json:"`) is now rejected as an authoring error instead of
  being reported as a dangling reference to a block with no name.

## [0.5.0] - 2026-08-26

### Changed

- A `check-ai-pattern` that matches nothing in its block is now reported as a violation and no request is made. The
  model used to be sent an empty string, answer that it met the condition, and leave the block counted as checked
  without any of its content having been examined — so a pattern broken by a typo or by content that drifted passed
  quietly. `check-lua-pattern` is unchanged: its script still receives an empty array and decides for itself.

- **Breaking:** a `check-lua` script whose block sets `check-lua-pattern` now receives `content` as a 1-based array of
  the extracted values instead of a string. A script that expects a single value reads `content[1]`. The argument is an
  array whenever the attribute is present — a single match gives a one-element array and a pattern that matches nothing
  gives an empty array — so a script never has to branch on the type of its argument. Blocks without
  `check-lua-pattern` are unaffected: `content` is still the block's trimmed text.

### Fixed

- Use every match a `*-pattern` finds, in `check-ai`, `check-lua` and `same-as`. Each of them kept only the first match
  and silently ignored the rest. Now `check-ai` receives the values joined by newlines, `check-lua` receives them as an
  array, and `same-as` compares them as separate items. Matches whose value is empty are skipped everywhere. One
  consequence for `same-as`: because every line's matches now flow into one list, two blocks holding the same values
  across the lines now agree where they used to differ earlier. Fixes
  ([#125](https://github.com/mennanov/blockwatch/issues/125)).

- Scan dot-prefixed files and directories, such as `.github/`. The repository walk dropped them before the file patterns
  were applied, so blocks there were never validated and an explicit `blockwatch ".github/**"` reported nothing. The
  directories a version control system keeps its state in (`.git`, `.hg`, `.jj`, `.svn`) are still skipped, and
  `.gitignore` and `--ignore` still apply. Fixes ([#100](https://github.com/mennanov/blockwatch/issues/100)).

## [0.4.4] - 2026-08-25

### Added

- Accept `_` digit separators in `keep-sorted-format="numeric"` and `same-as-format="numeric"`, so long literals can keep
  the spelling their language gives them (`1_000_000`). A separator must sit between two digits.

### Fixed

- Apply the `keep-unique` and `keep-sorted-pattern` regexes to the trimmed line. A line whose match is empty is now
  skipped like any other unmatched line. Fixes ([#120](https://github.com/mennanov/blockwatch/issues/120)).
- Compare numbers exactly in `keep-sorted-format="numeric"` and `same-as-format="numeric"`. Values that exceed the
  precision or the range of a 64-bit float — long identifiers, for instance — no longer compare equal to each other.
  `inf` and `NaN` are no longer accepted as numbers. Fixes
  ([#103](https://github.com/mennanov/blockwatch/issues/103)).

## [0.4.3] - 2026-08-24

### Added

- Add a `check-lua-timeout` block attribute which limits how long a Lua script may run (default: 30 seconds). Fixes
  ([#107](https://github.com/mennanov/blockwatch/issues/107)).

### Fixed

- `-E` extension mappings now apply to the files `same-as` and `affects` read to resolve a reference, not only to the
  files the run scans. A referenced file the mapping made parseable was reported as an unsupported format by `same-as`,
  and treated as unchanged by `affects`. Fixes ([#105](https://github.com/mennanov/blockwatch/issues/105)).
- `same-as` now reports a violation when its `same-as-pattern` matches no lines on both the source and target sides,
  instead of treating the two empty results as trivially equal and passing. Fixes
  ([#102](https://github.com/mennanov/blockwatch/issues/102)).
- Duplicate blocks with the same name within the same file are rejected. Fixes
  ([#104](https://github.com/mennanov/blockwatch/issues/104)).
- A `<block>`/`</block>` tag that fails to parse (for example a missing closing `>`) now fails the whole run with
  `Malformed block tag at line N, column N`, instead of being silently skipped. Fixes
  ([#108](https://github.com/mennanov/blockwatch/issues/108)).
- `affects` now checks that each referenced block still exists, matching `same-as`. A reference to a renamed or deleted
  target block is reported as a violation (rather than passing silently, or reporting the misleading "is modified, but X
  is not"), and this check runs even without a diff; a reference to a missing target *file* fails the run. Fixes
  ([#109](https://github.com/mennanov/blockwatch/issues/109)).

## [0.4.2] - 2026-08-21

### Fixed

- A proper handling of non-ASCII chars. Fixes ([#127](https://github.com/mennanov/blockwatch/issues/127)).
- `line-pattern`, `keep-sorted` and `keep-unique` violations now point at the failing text in the source file. Fixes
  ([#123](https://github.com/mennanov/blockwatch/issues/123)).
- `check-lua` accepts scripts that start with a `#!` line or a UTF-8 byte order mark. Fixes
  ([#121](https://github.com/mennanov/blockwatch/issues/121)).
- Block markers written inside a Markdown table cell are now found. Fixes
  ([#116](https://github.com/mennanov/blockwatch/issues/116)).
- Marker text inside a string is no longer read as a block. An HTML attribute value and a quoted Dockerfile argument
  each invented a block the source never declared, which could also report a violation against a file nobody had
  tagged.

## [0.4.1] - 2026-08-20

### Breaking changes in v0.3.11

- **`check-lua` scripts can no longer read custom block attributes.** This changed in **0.3.11**, as a consequence of
  rejecting misspelled attribute names ([#97](https://github.com/mennanov/blockwatch/issues/97)).

### Fixed

- Added support for git worktrees and submodules ([#114](https://github.com/mennanov/blockwatch/issues/114)).
- A change to a block's content is no longer missed when the same edit also touched the block's start tag or the lines
  above it ([#106](https://github.com/mennanov/blockwatch/issues/106)).

## [0.4.0] - 2026-08-20

### Changed

- **Breaking:** the run mode is now chosen by flags rather than inferred from stdin. `--diff` supplies the diff and is
  the only thing that reads stdin; `--only-changed` narrows the run to the blocks the diff touched. A bare
  `git diff | blockwatch` now scans the whole repository instead of the diff — pass both flags for the previous
  behavior: `git diff | blockwatch --diff --only-changed`.
- **Breaking:** the `--verbosity summary` line and the JSON report now name the run mode in a `mode` field. Under
  `mode=all` they also report `blocks_needing_diff`: the number of blocks carrying a rule, such as `affects`, that
  cannot fire without a diff.
- `--diff` now rejects stdin that cannot be a diff — empty input, colorized diff, or text that is not a patch — instead
  of silently checking nothing. A valid diff that produces no line changes is still accepted.
- Positional globs now narrow the files a diff selects, so they restrict a run in every mode.

### Fixed

- `affects` resolves its reference targets even when they are excluded by the globs. An out-of-scope file is read only
  to answer the reference: it is never validated and never appears in a run report.
- A diff that does not contain a single valid path (likely a mistake) is now an error under
  `--diff`, which silently succeeded previously. A single unresolvable path among valid ones remains normal.
