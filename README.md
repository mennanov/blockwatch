# <img src="site/src/assets/logo.svg" alt="" width="32" height="32" align="absmiddle"> blockwatch

[![Build Status](https://github.com/mennanov/blockwatch/actions/workflows/rust.yml/badge.svg)](https://github.com/mennanov/blockwatch/actions)
[![codecov](https://codecov.io/gh/mennanov/blockwatch/graph/badge.svg?token=LwUfGTZ551)](https://codecov.io/gh/mennanov/blockwatch)
[![Crates.io](https://img.shields.io/crates/v/blockwatch)](https://crates.io/crates/blockwatch)
[![Downloads](https://img.shields.io/crates/d/blockwatch)](https://crates.io/crates/blockwatch)

[//]: # (<block name="pitch">)
Some parts of a codebase have to change together: a function and its docs, or a value duplicated across configs. Others
are codebase hygiene: keeping lists sorted, `CLAUDE.md` short, or `replace` lines out of `go.mod`. Write those rules in
comments or in `blockwatch.toml`, and your pre-commit hook or CI fails when a change breaks them.

Supports [39 languages](#supported-languages).

[//]: # (</block>)

## Quick Start

Install blockwatch:

```shell
brew install mennanov/blockwatch/blockwatch
```

For Windows and other ways to install, see [Installation](#installation).

Then paste this prompt into your AI coding agent:

<!-- <block name="agent-prompt"> -->

```text
Run `blockwatch skill` and follow it to add `<block>` tags, plus `blockwatch.toml` if needed.
Verify your blocks with `blockwatch`, then list each block you added and the mistake it catches.
```

<!-- </block> -->

Review the blocks it adds and commit them. To check every future change, add blockwatch to your
[pre-commit hook or CI](#ci-integration). You can also [install the skill](#ai-agents) so future agent runs know the
rules too.

## How it works

A block is a pair of tags inside comments around some lines of code. The rules go in the start tag. A file that can't
hold a comment, such as JSON, gets its rules from `blockwatch.toml` instead.

In this example, a web service listens on port 8080, and three files must agree on that number.

**app/settings.py** holds the value. It needs no tag, because the other files point at the constant by its name,
`app/settings.py#/PORT`:

```python
PORT = 8080
```

**Dockerfile** wraps the line in a block. The pattern `\d+` picks `8080` out of `EXPOSE 8080`:

```dockerfile
FROM python:3.13-slim
# <block name="port" same-as="app/settings.py#/PORT" same-as-pattern="\d+">
EXPOSE 8080
# </block>
```

**deploy.json** can't hold a comment:

```json
{
  "name": "web",
  "port": 8080
}
```

So **blockwatch.toml** declares its block, around the `port` key:

```toml
[[block]]
target = 'deploy.json#/port'
same-as = 'app/settings.py#/PORT'
```

If you change `PORT` to `9090` and forget the other two files, `blockwatch` fails with exit code 1 and these messages:

```text
Block Dockerfile:port at line 2 disagrees with app/settings.py#/PORT: ["8080"] != ["9090"]
Block deploy.json:(unnamed) at line 1 of "blockwatch.toml" disagrees with app/settings.py#/PORT: ["8080"] != ["9090"]
```

The output shows the values on each side. Update both files, and the run passes.

A name after `#` points at a [symbol](docs/symbols.md): a constant in code, a key in JSON, TOML or YAML, a Markdown
section, and more. Because `same-as` compares values directly, it doesn't need a diff. Running `blockwatch` on its own
finds mismatches anywhere in the repository. The [other validators](#validators) make code and docs change together,
keep lists sorted, and more.

## Examples

The [examples](docs/examples/README.md) are ready rules for bugs that projects get again and again: a version bumped in
one file only, an environment variable missing from `.env.example`, a key missing from `fr.json`. Some check things
that no tool checked before. Each of these fails the run:

- [The folder map in `AGENTS.md`](docs/examples/ai-agents.md#folder-map) lists a folder that is gone.
- [`CLAUDE.md` grows past 200 lines](docs/examples/ai-agents.md#size-limits), the limit in Claude Code's docs.
- [A page of the app changes](docs/examples/docs.md#screenshots), but its screenshot in the docs doesn't.
- [The Kubernetes grace period](docs/examples/shared-values.md#numbers-that-depend-on-each-other) is shorter than the
  server's shutdown timeout.

## Validators

Two validators work across files:

- `affects` fails when a diff touches a block without also changing what it points to.
- `same-as` fails when a block and its target hold different values. It needs no diff.

Both can point to a block, a whole file, a specific value in a file like `package.json#/version`, a section of a
Markdown file, an element or attribute in an XML file such as `pom.xml` or a `.csproj`, a declaration in a CSS file,
a constant in a Go, C, C++, Python, Rust, TypeScript, JavaScript, Java, C#, Kotlin, Swift, PHP or Dart file, a
variable in a `.env` file, shell script or Makefile, a field in a Protocol Buffers or Prisma file, or a value in a
Terraform or other HCL file (see [Symbols](docs/symbols.md)). The other validators check a single block on their own:
the things you'd otherwise have to nitpick in code review.

<!-- <block name="available-validators" same-as-pattern='^\|\s*\[`(?P<value>[a-z-]+)`\]'> -->

| Validator                                         | Description                                                                                  | Attributes                                                                                         |
|---------------------------------------------------|----------------------------------------------------------------------------------------------|----------------------------------------------------------------------------------------------------|
| [`affects`](docs/validators/affects.md)           | Forces linked blocks to be edited together (e.g. code and its docs); needs a diff            | `affects`                                                                                          |
| [`same-as`](docs/validators/same-as.md)           | Asserts two or more blocks hold the same value, across languages and formats; no diff needed | `same-as`, `same-as-paths`, `same-as-pattern`, `same-as-symbols`, `same-as-mode`, `same-as-format` |
| [`keep-sorted`](docs/validators/keep-sorted.md)   | Enforces alphabetical or numerical ordering on list items                                    | `keep-sorted`, `keep-sorted-pattern`, `keep-sorted-format`                                         |
| [`keep-unique`](docs/validators/keep-unique.md)   | Prevents duplicate lines within a block                                                      | `keep-unique`                                                                                      |
| [`line-pattern`](docs/validators/line-pattern.md) | Enforces that every line matches a regex, or that no line matches a forbidden one            | `line-pattern`, `line-pattern-forbidden`                                                           |
| [`line-count`](docs/validators/line-count.md)     | Enforces lower or upper bounds on the number of lines in a block                             | `line-count`, `line-count-pattern`                                                                 |
| [`check-ai`](docs/validators/check-ai.md)         | Validates content against natural language rules using an LLM                                | `check-ai`, `check-ai-pattern`                                                                     |
| [`check-lua`](docs/validators/check-lua.md)       | Runs custom validation logic written in Lua                                                  | `check-lua`, `check-lua-pattern`, `check-lua-timeout`                                              |

<!-- </block> -->

Every block can also take an optional `name` so other blocks can point to it, and a
[`severity`](docs/validators/README.md#severity). Only `error`, the default, fails the run.

See the [Validators Reference](docs/validators/README.md) for full details.

## Installation

<!-- <block name="install"> -->

```shell
# macOS and Linux, with Homebrew
brew install mennanov/blockwatch/blockwatch

# macOS and Linux, without Homebrew
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/mennanov/blockwatch/releases/latest/download/blockwatch-installer.sh | sh

# Windows
powershell -ExecutionPolicy Bypass -c "irm https://github.com/mennanov/blockwatch/releases/latest/download/blockwatch-installer.ps1 | iex"

# With Python. On PyPI, `blockwatch` is a different project.
pipx install blockwatch-cli  # or: uv tool install blockwatch-cli

# From source, with Rust
cargo install blockwatch
```

<!-- </block> -->

Prebuilt binaries are on the [Releases](https://github.com/mennanov/blockwatch/releases) page. Each archive is signed.
See [Verifying a Download](SECURITY.md#verifying-a-download).

## AI Agents

The [skill](src/skill.md) tells an agent where blocks make sense, how to format them, and how to check its own work.
`blockwatch skill` prints it. To install it globally for every project in Claude Code:

<!-- <block name="plugin-install"> -->

```text
/plugin marketplace add mennanov/blockwatch
/plugin install blockwatch@blockwatch
```

<!-- </block> -->

See [docs/agents.md](docs/agents.md) to set up the skill per project or for Cursor, Copilot, Codex, and other tools.

## Usage

Running `blockwatch` on its own checks every block in the repository. With `--diff`, blockwatch reads a unified diff
from stdin to enforce rules that need one, like `affects`. Adding `--only-changed` limits the check to only the blocks
touched by that diff:

```shell
# Check every block in the repository
blockwatch

# Check specific files, directories or globs
blockwatch src/main.rs docs "**/*.md"

# Check every block, and enforce the rules that need a diff, such as `affects`
git diff --patch | blockwatch --diff

# Check only the blocks the diff changed
git diff --patch | blockwatch --diff --only-changed

# The same, for staged and unstaged changes
git diff --patch HEAD | blockwatch --diff --only-changed

# Dump all discovered blocks as JSON
blockwatch list

# Show what each validator of one named block read
blockwatch explain Dockerfile:port
```

Rules live in comments, next to the code they describe. Settings that apply to the whole project, such as ignored
paths, extension mappings, disabled validators, and skipped blocks, go into `blockwatch.toml` at the repository root:

```toml
ignore = ['**/generated/**']
disable = ['check-ai']

[extensions]
ino = 'cpp'
```

The config file can also declare [blocks](docs/cli.md#blocks-in-the-config-file), as in [How it works](#how-it-works):
around a symbol, around the text a regex matches, or around a whole file. That is how a file that can't hold a tag gets
rules, such as `package.json`, a prompt, or a module that a build copies as it is.

To keep a known violation from failing the run without editing the source, pass its `address` from the output to
`--suppress`. The violation is still reported. For the `Dockerfile` failure in [How it works](#how-it-works):

```shell
blockwatch --suppress Dockerfile:port:same-as:1037fd9c
```

A shorter address like `src/lib.rs` covers more violations. See
[Suppressing a Violation](docs/cli.md#suppressing-a-violation).

To check only some blocks, or to skip some, pass `FILE:BLOCK_NAME` to `--only-block` or `--skip-block`. The
`only-blocks` and `skip-blocks` keys of `blockwatch.toml` do the same for every run. See
[Selecting Blocks](docs/cli.md#selecting-blocks).

See [docs/cli.md](docs/cli.md) for all CLI flags, execution modes, the [config file](docs/cli.md#config-file), path
exclusions, and custom extension mappings.

## CI Integration

**pre-commit** (`.pre-commit-config.yaml`):

<!-- <block name="pre-commit-rev" same-as-pattern='rev: v(?P<value>\d+\.\d+\.\d+)'> -->

```yaml
- repo: https://github.com/mennanov/blockwatch
  rev: v0.23.3  # Use latest release
  hooks:
    - id: blockwatch
```

<!-- </block> -->

**GitHub Actions**:

```yaml
- uses: mennanov/blockwatch-action@v1
```

The `v1` tag moves to each new release of the action. To run only a release you chose, pin the action to a commit. See
[Pinning the action](docs/ci.md#pinning-the-action).

blockwatch exits with `1` when it finds at least one `error` violation, and with `2` when it can't finish the run, such
as for a malformed tag. Otherwise it exits with `0`. Warnings, info, and hints are printed, but won't fail the run. See
[Exit Codes](docs/cli.md#exit-codes).

For GitHub code scanning, `blockwatch --format sarif` writes violations as a SARIF log instead of JSON. See
[SARIF Output](docs/cli.md#sarif-output).

For plain git hooks, local pre-commit setups, and sandboxing untrusted Lua scripts in fork pull requests, see
[docs/ci.md](docs/ci.md).

## Supported Languages

blockwatch reads blocks in these languages. [Language detection](docs/cli.md#language-detection) lists the file names
of each, such as `Gemfile` for Ruby. It also says how variants such as `Dockerfile.ci` are read, and copies such as
`config.toml.example`.

<!-- <block name="supported-grammar" keep-sorted="asc" affects=":pitch"
     same-as-pattern="^- (?P<value>[^(]+?)(?: \(|$)"
     check-lua="scripts/check_language_count.lua" check-lua-pattern="(?m)^- .+"> -->

- Bash (with Zsh)
- C#
- C/C++
- CMake
- CSS
- Dart
- Dockerfile
- Dotenv
- Elixir
- Go
- GraphQL
- Groovy
- HCL (Terraform, OpenTofu and Nomad)
- HTML (comments inside `<script>` and `<style>` are not read)
- JSON
- Java
- JavaScript
- Kotlin
- Lean
- Lua
- MDX
- Makefile
- Markdown
- Nix
- OCaml
- PHP (comments inside `<script>` and `<style>` are not read)
- Prisma
- Protocol Buffers
- Python
- Ruby
- Rust
- SQL
- Scala
- Starlark (Bazel, Buck and Tilt)
- Swift
- TOML
- TypeScript
- XML
- YAML

<!-- </block> -->

A file whose name has no language, such as `.cu` or `.cuh`, is skipped. To check it too, map it to a supported
extension with `-E` or in the `extensions` table of `blockwatch.toml`:

```shell
blockwatch -E cu=cpp -E cuh=cpp
```

## Known Limitations

- **Deleting a block deletes its rule, quietly.** If you delete a file or strip its tags, its rules are gone. The run
  passes without warning you that a rule disappeared. Blocks still *pointing* at the deleted one do fail, as a missing
  reference.
- **A file with blocks must be UTF-8.** A file in another encoding, such as Latin-1, is skipped if it has no blocks. If
  it has blocks, the run fails and shows the file. A UTF-16 file is skipped even when it has tags, because blockwatch
  can't find them.
- **Unsupported extensions are skipped silently.** A run that read nothing looks identical to a run that found no
  problems. Run `blockwatch --verbosity summary` to see how many files were actually checked.

## Contributing

PRs and issues are welcome!

To run tests locally:

```shell
cargo test
```
