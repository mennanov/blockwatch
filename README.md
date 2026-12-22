# <img src="https://blockwatch.sh/favicon.svg" alt="" width="32" height="32" align="absmiddle"> blockwatch

[![Website](https://img.shields.io/badge/docs-blockwatch.sh-f5a524)](https://blockwatch.sh)
[![Build Status](https://github.com/mennanov/blockwatch/actions/workflows/rust.yml/badge.svg)](https://github.com/mennanov/blockwatch/actions)
[![codecov](https://codecov.io/gh/mennanov/blockwatch/graph/badge.svg?token=LwUfGTZ551)](https://codecov.io/gh/mennanov/blockwatch)
[![Crates.io](https://img.shields.io/crates/v/blockwatch)](https://crates.io/crates/blockwatch)
[![Downloads](https://img.shields.io/crates/d/blockwatch)](https://crates.io/crates/blockwatch)

[//]: # (<block name="pitch" affects="site/public/social-preview.png">)
Cross-file drift checker and codebase hygiene linter. Keeps code, configs, and documentation in sync.

Annotate your code with rules (or declare them in `blockwatch.toml`) and catch documentation and config drift on
pre-commit or in CI.

Supports [39 languages](#supported-languages).

[//]: # (</block>)

## Quick Start

Install (for Windows and other methods, see [Installation](#installation)):

```shell
brew install mennanov/blockwatch/blockwatch
```

Paste this prompt into your coding agent:

<!-- <block name="agent-prompt"> -->

```text
Run `blockwatch skill` and follow it to add `<block>` tags, plus `blockwatch.toml` if needed.
Verify your blocks with `blockwatch`, then list each block you added and the mistake it catches.
```

<!-- </block> -->

Review and commit the blocks, then add blockwatch to [pre-commit or CI](#ci-integration). Optionally
[install the skill](#ai-agents) for future agent sessions.

## How it works

Wrap lines in comment tags with rules in the start tag, or declare blocks in `blockwatch.toml` for files without
comments (like JSON).

Example: keep port `8080` equal across three files.

**app/settings.py** (referenced by symbol `app/settings.py#/PORT`, no tags needed):

```python
PORT = 8080
```

**Dockerfile** (regex `\d+` extracts `8080` from `EXPOSE 8080`):

```dockerfile
FROM python:3.13-slim
# <block name="port" same-as="app/settings.py#/PORT" same-as-pattern="\d+">
EXPOSE 8080
# </block>
```

**deploy.json** (JSON has no comments, so declare the block in `blockwatch.toml`):

```json
{
  "name": "web",
  "port": 8080
}
```

**blockwatch.toml**:

```toml
[[block]]
target = 'deploy.json#/port'
same-as = 'app/settings.py#/PORT'
```

Change `PORT` to `9090` without updating the other files, and `blockwatch` exits with `1`:

```text
Block Dockerfile:port at line 2 disagrees with app/settings.py#/PORT: ["8080"] != ["9090"]
Block deploy.json:(unnamed) at line 1 of "blockwatch.toml" disagrees with app/settings.py#/PORT: ["8080"] != ["9090"]
```

Names after `#` target [symbols](https://blockwatch.sh/docs/symbols/) (code constants, JSON/TOML/YAML keys, Markdown
sections, etc.). `same-as` checks values directly with no diff needed. See [Validators](#validators) for diff-based and
single-block rules.

## Examples

See [Examples](https://blockwatch.sh/docs/examples/) for copy-paste rules:

- [Folder map in `AGENTS.md`](https://blockwatch.sh/docs/examples/ai-agents/#folder-map) out of sync with `src/*/`.
- [`CLAUDE.md` over 200 lines](https://blockwatch.sh/docs/examples/ai-agents/#size-limits).
- [UI code changed without updating its screenshot](https://blockwatch.sh/docs/examples/docs/#screenshots).
- [Kubernetes grace period](https://blockwatch.sh/docs/examples/shared-values/#numbers-that-depend-on-each-other)
  shorter than the server's shutdown timeout.

## Validators

Cross-file validators (`affects`, `same-as`) can target another block, a file, or a
[symbol](https://blockwatch.sh/docs/symbols/) (such as `package.json#/version`, a Markdown heading, or a code constant).
All other validators check a single block.

<!-- <block name="available-validators" same-as-pattern='^\|\s*\[`(?P<value>[a-z-]+)`\]'> -->

| Validator                                                             | Description                                                         | Attributes                                                                                         |
|-----------------------------------------------------------------------|---------------------------------------------------------------------|----------------------------------------------------------------------------------------------------|
| [`affects`](https://blockwatch.sh/docs/validators/affects/)           | Requires linked blocks to change together in a diff                 | `affects`                                                                                          |
| [`same-as`](https://blockwatch.sh/docs/validators/same-as/)           | Checks that two or more targets hold the same value; no diff needed | `same-as`, `same-as-paths`, `same-as-pattern`, `same-as-symbols`, `same-as-mode`, `same-as-format` |
| [`keep-sorted`](https://blockwatch.sh/docs/validators/keep-sorted/)   | Requires list items to be sorted alphabetically or numerically      | `keep-sorted`, `keep-sorted-pattern`, `keep-sorted-format`                                         |
| [`keep-unique`](https://blockwatch.sh/docs/validators/keep-unique/)   | Rejects duplicate lines in a block                                  | `keep-unique`                                                                                      |
| [`line-pattern`](https://blockwatch.sh/docs/validators/line-pattern/) | Requires every line to match a regex, or forbids lines matching one | `line-pattern`, `line-pattern-forbidden`                                                           |
| [`line-count`](https://blockwatch.sh/docs/validators/line-count/)     | Sets min or max line count on a block                               | `line-count`, `line-count-pattern`                                                                 |
| [`check-ai`](https://blockwatch.sh/docs/validators/check-ai/)         | Checks content against a plain-English rule using an LLM            | `check-ai`, `check-ai-pattern`                                                                     |
| [`check-lua`](https://blockwatch.sh/docs/validators/check-lua/)       | Runs custom validation in Lua                                       | `check-lua`, `check-lua-pattern`, `check-lua-timeout`                                              |

<!-- </block> -->

Every block also accepts `name` and [`severity`](https://blockwatch.sh/docs/validators/#severity) (default: `error`;
only `error` fails the run). See [Validators Reference](https://blockwatch.sh/docs/validators/).

See [Comparisons](https://blockwatch.sh/docs/comparisons/) for how blockwatch compares to `LINT.IfChange`/`ThenChange`
tools, Google's `keep-sorted`, and doc-drift linters.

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

Signed prebuilt binaries are on [Releases](https://github.com/mennanov/blockwatch/releases)
([verify a download](https://github.com/mennanov/blockwatch/blob/main/SECURITY.md#verifying-a-download)).

## AI Agents

Run `blockwatch skill` to print the [agent skill](https://github.com/mennanov/blockwatch/blob/main/src/skill.md). To
install it globally in Claude Code:

<!-- <block name="plugin-install"> -->

```text
/plugin marketplace add mennanov/blockwatch
/plugin install blockwatch@blockwatch
```

<!-- </block> -->

See [the AI agents guide](https://blockwatch.sh/docs/agents/) for per-project setup and Cursor, Copilot, Codex, or other
tools.

## Usage

`blockwatch` checks every block in the repository. Pass `--diff` with a unified diff on stdin for diff-based rules like
`affects`, and add `--only-changed` to limit checks to modified blocks:

```shell
# Check every block in the repository
blockwatch

# Check specific files, directories or globs
blockwatch src/main.rs docs "**/*.md"

# Check every block, and enforce diff-based rules like `affects`
git diff --patch | blockwatch --diff

# Check only blocks touched by the diff
git diff --patch | blockwatch --diff --only-changed

# Same, for staged and unstaged changes
git diff --patch HEAD | blockwatch --diff --only-changed

# Dump all discovered blocks as JSON
blockwatch list

# Show what each validator of one named block read
blockwatch explain Dockerfile:port
```

Project-wide settings and [virtual blocks](https://blockwatch.sh/docs/cli/#blocks-in-the-config-file) (for files without
comments) go in `blockwatch.toml` at the repository root:

```toml
ignore = ['**/generated/**']
disable = ['check-ai']

[extensions]
ino = 'cpp'
```

- **Suppress a violation:** pass its `address` (or a shorter prefix like `src/lib.rs`) to `--suppress`
  (e.g. `blockwatch --suppress Dockerfile:port:same-as:1037fd9c`). See
  [Suppressing a Violation](https://blockwatch.sh/docs/cli/#suppressing-a-violation).
- **Filter blocks:** use `--only-block` / `--skip-block` with `FILE:BLOCK_NAME`, or `only-blocks` / `skip-blocks` in
  `blockwatch.toml`. See [Selecting Blocks](https://blockwatch.sh/docs/cli/#selecting-blocks).
- **Full CLI & config reference:** see [the CLI reference](https://blockwatch.sh/docs/cli/).

## CI Integration

**pre-commit** (`.pre-commit-config.yaml`):

<!-- <block name="pre-commit-rev" same-as-pattern='rev: v(?P<value>\d+\.\d+\.\d+)'> -->

```yaml
- repo: https://github.com/mennanov/blockwatch
  rev: v0.23.4  # Use latest release
  hooks:
    - id: blockwatch
```

<!-- </block> -->

**GitHub Actions** ([pin to a commit](https://blockwatch.sh/docs/ci/#pinning-the-action) to avoid moving `v1` tags):

```yaml
- uses: mennanov/blockwatch-action@v1
```

- **Exit codes:** `0` = pass (warnings/info/hints don't fail), `1` = `error` violations found, `2` = run error (e.g.
  malformed tag). See [Exit Codes](https://blockwatch.sh/docs/cli/#exit-codes).
- **SARIF:** use `blockwatch --format sarif` for GitHub code scanning
  ([SARIF Output](https://blockwatch.sh/docs/cli/#sarif-output)).
- **More setups:** plain git hooks, local pre-commit, and Lua sandboxing in
  [the CI guide](https://blockwatch.sh/docs/ci/).

## Supported Languages

See [Language detection](https://blockwatch.sh/docs/cli/#language-detection) for exact file names (like `Gemfile`),
variants (`Dockerfile.ci`), and copy suffixes (`config.toml.example`).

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

Unknown extensions are skipped. Map them to a supported language with `-E` or `[extensions]` in `blockwatch.toml`:

```shell
blockwatch -E cu=cpp -E cuh=cpp
```

## Known Limitations

- **Deleting a block removes its rule silently.** Other blocks pointing at it fail as missing references, but standalone
  rules disappear without warning.
- **Files with blocks must be UTF-8.** Non-UTF-8 files with tags (like Latin-1) fail the run; UTF-16 files are skipped
  even if they contain tags.
- **Unsupported extensions are skipped silently.** Run `blockwatch --verbosity summary` to see how many files were
  checked.

## Contributing

PRs and issues are welcome!

To run tests locally:

```shell
cargo test
```
