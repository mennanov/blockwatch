# CLI Reference

Run `blockwatch --help` for terminal flag help.

## Quick Options Reference

<!-- <block name="cli-docs" same-as-pattern='git diff --patch|--(?P<value>[a-z-]+)'> -->

- **Select Files**: `blockwatch src/main.rs docs "**/*.md"` checks only those files, directories, and globs (fails if an
  argument selects no checkable file).
- **Read a Diff**: `git diff --patch | blockwatch --diff` marks which blocks the diff changed.
- **Only Changed Blocks**: `git diff --patch | blockwatch --diff --only-changed` checks only touched blocks.
- **List Blocks**: `blockwatch list` prints discovered blocks as JSON (accepts `--diff`, `--only-changed`, `--config`,
  `-E`, `--ignore`).
- **Explain a Block**: `blockwatch explain FILE:BLOCK_NAME` checks one named block and prints what each validator read
  as JSON ([The `explain` Command](#the-explain-command)).
- **Print the Agent Skill**: `blockwatch skill` prints the [AI agent skill](#the-skill-command) as `SKILL.md`.
- **Config File**: `blockwatch --config FILE` reads settings from `FILE` instead of `blockwatch.toml`.
- **Custom Extensions**: `blockwatch -E cu=cpp` / `--extension` maps an extension or file name to a supported language
  (config: `extensions`).
- **Disable Validators**: `blockwatch -d check-ai` / `--disable` (config: `disable`).
- **Enable Validators**: `blockwatch -e keep-sorted` / `--enable` runs only listed validators (config: `enable`).
- **Check Only Some Blocks**: `blockwatch --only-block FILE:BLOCK_NAME` (config: `only-blocks`).
- **Skip Blocks**: `blockwatch --skip-block FILE:BLOCK_NAME` (config: `skip-blocks`).
- **Ignore Files**: `blockwatch --ignore "**/generated/**"` (config: `ignore`).
- **Report What Ran**: `blockwatch --verbosity summary` (or `full` for JSON on stdout).
- **Suppress Violations**: `blockwatch --suppress FILE[:BLOCK[:VALIDATOR[:HASH]]]` reports violations without failing.
- **Suppress From File**: `blockwatch --suppress-from FILE` reads suppressions from a text file (e.g. commit message).
- **Violation Format**: `blockwatch --format sarif` writes SARIF instead of JSON diagnostics.

<!-- </block> -->

## Selecting Files

By default, `blockwatch` scans all non-ignored files in the repo (respecting `.gitignore`), reporting paths relative to
the repo root regardless of working directory. Linked worktrees and submodules check only their own repo.

VCS directories like `.git`, `.hg`, `.jj` and `.svn` are skipped.

```shell
# Check everything in the repository
blockwatch

# Check one file and one directory
blockwatch src/main.rs docs

# Restrict checks to specific glob patterns
blockwatch "src/**/*.rs" "**/*.md"

# Exclude specific paths
blockwatch "**/*.rs" --ignore "**/generated/**"
```

Quote globs so the shell doesn't expand them.

- **Argument resolution (relative to repo root, or absolute):**
  - Existing file path -> checks that file (even with glob chars like `app/[id].tsx`).
  - Existing directory -> checks all files under it (`.` = whole repo).
  - Anything else -> glob.
- **Empty match fails:** an argument that selects no checkable file (filtered by `.gitignore`/`--ignore`, unknown
  language with no `[[block]]` entry) errors. With `--only-changed`, the argument only needs to match a repo file, not a
  changed one.
- **Symlinks:** skipped during scans and diffs. Target files are checked under their own path. An `affects` reference
  through a symlink (`affects="CLAUDE.md:r"`) counts as changed when the target (`AGENTS.md`) changes.
- **Intersection:** paths and globs only narrow the current run mode; they never add unchanged files back under
  `--only-changed`.
- **References ignore filters:** `affects` and `same-as` still read target files excluded by paths, globs, or
  `--ignore` (those files aren't validated or shown in run reports).
- Put project-wide exclusions in `ignore` in the [config file](#config-file).

## Run Modes

| Invocation                         | Files parsed               | Blocks validated                                     |
|------------------------------------|----------------------------|------------------------------------------------------|
| `blockwatch`                       | Every file in scope        | Every block found; none counts as changed            |
| `blockwatch --diff`                | Every file in scope        | Every block found; the diff marks which ones changed |
| `blockwatch --diff --only-changed` | Only the files in the diff | Only the blocks the diff touched                     |

```shell
# Check every block in the repository
blockwatch

# Check every block, and enforce the rules that need a diff
git diff --patch | blockwatch --diff

# Check only the blocks the diff changed
git diff --patch --unified=0 | blockwatch --diff --only-changed

# The same, for staged and unstaged changes
git diff --patch --unified=0 HEAD | blockwatch --diff --only-changed

# Changed blocks under specific paths or globs only
git diff --patch | blockwatch --diff --only-changed src "**/*.md"
```

A block counts as changed when the diff touches its content or start tag (`blockwatch list --diff` shows which ones).
Hooks and CI default to `--diff` (full scan + diff rules). See
[Checking Only Changed Blocks](ci.md#checking-only-changed-blocks) for `--only-changed`.

### Rules of the Modes

- **stdin is ignored without `--diff`.**
- **`--only-changed` requires `--diff`.**
- **`--diff` with a TTY on stdin fails.**
- **Empty diff under `--diff` = no changes** (`--diff` checks all blocks; `--diff --only-changed` checks none).
- **Non-diff or colorized stdin fails** (pass `--color=never` if color is forced).
- **Unresolved diff paths fail:** under `--only-changed`, any parseable diff path missing on disk fails; under `--diff`,
  it fails if *no* path resolves (e.g. `diff.relative=true` or wrong `-p` level).
- **[`affects`](validators/affects.md) requires `--diff`.** Without it, `affects` doesn't run (`--verbosity summary`
  counts those blocks; see [Run Reports](#run-reports)).

### Supported Diff Input

- **Path prefixes required:** Git's `a/` and `b/`, or `i/`, `w/`, `c/`, and `o/` (`diff.mnemonicPrefix`). One prefix is
  stripped, so repo dirs like top-level `b/` stay intact. Mercurial binary lines (`Binary file path has changed`) have
  no prefix and resolve from the repo root.
- **Quoted paths decoded:** Git's escaped `core.quotePath` names (e.g. `"b/caf\303\251.py"`) are unescaped.
- **Unprefixed and relative diffs rejected:** `--no-prefix`, `diff.noprefix=true`, custom
  `diff.srcPrefix`/`diff.dstPrefix`, and `diff.relative=true` fail rather than guess paths.
- **Same-side prefix check:** headers using the same prefix on both sides are treated as unprefixed. For added files
  (`/dev/null` source), both stripped and unstripped paths are checked; if both exist on disk, it fails as ambiguous.
- **Missing files:** parseable diff targets missing on disk fail; unsupported files (like images) are skipped.

```console
$ git diff --no-prefix | blockwatch --diff
Error: diff target "rules.py" has no recognized path prefix (a/, b/, i/, w/, c/, o/)
```

Override global Git diff settings with:

```shell
git diff --patch --default-prefix --no-relative | blockwatch --diff
```

(`--default-prefix` needs Git 2.41+; on older Git, use `git -c diff.mnemonicPrefix=false -c diff.noprefix=false diff --patch`.)

## Language detection

Languages are detected from file names only (case-sensitive, directories ignored). First match wins; unmatched files are
skipped:

<!-- <block name="detection-rules"> -->

1. **Extension / file name:** longest matching suffix after `.` (or full name) wins: `CMakeLists.txt` -> CMake,
   `index.d.ts` -> TypeScript, `Dockerfile.ci.yml` -> YAML. Middle extensions don't match (`a.rs.unknown` -> skipped).
2. **Copy suffix:** A name that ends in `.example`, `.sample`, `.dist`, `.template` or `.in` is a copy and uses the
   remaining name (`config.toml.example` -> TOML, `config.h.in` -> C++). Template extensions like `.j2` and `.tmpl`
   aren't stripped.
3. **Variant:** `.env`, `Dockerfile`, `dockerfile`, `Containerfile`, `containerfile`, `Jenkinsfile`, `jenkinsfile`,
   `Makefile`, `makefile`, and `GNUmakefile` followed by `.`, `-`, or `_` keep their language (`.env.local`,
   `Dockerfile.ci`, `Dockerfile-dev`, `Makefile.am`). No `.` may follow `-` or `_` (`Dockerfile-logo.png` is skipped).
   Skipped variants:
   - Dockerfile variants with `dockerignore` (e.g. `Dockerfile.dockerignore`).
   - Makefile variants with `PL`, `SH`, `bat`, or `cmd` (e.g. `Makefile.PL`).

<!-- </block> -->

`*.json` matches extensions; names without `*` (like `.babelrc`, `Cargo.lock`) match exact file names.

<!-- <block name="language-table" same-as="src/languages/file_names.rs:language-names"
     same-as-pattern="`(?:\*\.)?(?P<value>[^`]+)`"> -->

| Language | Names |
| -------- | ----- |
| Bash | `.bash_aliases`, `.bash_functions`, `.bash_logout`, `.flaskenv`, `.kshrc`, `.profile`, `.xinitrc`, `.xsession`, `PKGBUILD`, `gradlew`, `mvnw`, `*.bash`, `*.bash_profile`, `*.bashrc`, `*.bats`, `*.envrc`, `*.ksh`, `*.pacscript`, `*.sbatch`, `*.sh`, `*.slurm` |
| C | `*.c`, `*.cats`, `*.idc` |
| C# | `*.cs`, `*.cs.pp`, `*.csx`, `*.linq` |
| C++ | `*.c++`, `*.cc`, `*.cpp`, `*.cppm`, `*.cxx`, `*.h`, `*.h++`, `*.hh`, `*.hpp`, `*.hxx`, `*.inl`, `*.ino`, `*.ipp`, `*.ixx`, `*.tcc`, `*.tpp`, `*.txx` |
| CMake | `CMakeLists.txt`, `*.cmake` |
| CSS | `*.css` |
| Dart | `*.dart` |
| Dockerfile | `Containerfile`, `Dockerfile`, `*.containerfile`, `*.dockerfile` |
| Dotenv | `*.env` |
| Elixir | `mix.lock`, `*.ex`, `*.exs` |
| Go | `*.go` |
| Go checksums and workspaces | `go.sum`, `go.work`, `go.work.sum` |
| Go modules | `go.mod` |
| GraphQL | `*.gql`, `*.graphql`, `*.graphqls` |
| Groovy | `Jenkinsfile`, `*.gradle`, `*.groovy`, `*.grt`, `*.gtpl`, `*.gvy`, `*.jenkinsfile` |
| HCL | `*.hcl`, `*.nomad`, `*.tf`, `*.tfvars`, `*.tofu` |
| HTML | `*.hta`, `*.htm`, `*.html`, `*.html.hl`, `*.xht`, `*.xhtml` |
| Java | `*.jav`, `*.java`, `*.jsh` |
| JavaScript | `Jakefile`, `*._js`, `*.bones`, `*.cjs`, `*.es6`, `*.jake`, `*.javascript`, `*.js`, `*.jsb`, `*.jscad`, `*.jsfl`, `*.jslib`, `*.jsm`, `*.jspre`, `*.jss`, `*.jsx`, `*.mjs`, `*.njs`, `*.pac`, `*.sjs`, `*.ssjs`, `*.xsjs`, `*.xsjslib` |
| JSON | `.all-contributorsrc`, `.arcconfig`, `.auto-changelog`, `.autorc`, `.babelrc`, `.c8rc`, `.htmlhintrc`, `.imgbotconfig`, `.jscsrc`, `.jshintrc`, `.jslintrc`, `.nycrc`, `.secrets.baseline`, `.swcrc`, `.tern-config`, `.tern-project`, `.watchmanconfig`, `MODULE.bazel.lock`, `Package.resolved`, `Pipfile.lock`, `composer.lock`, `deno.lock`, `flake.lock`, `mcmod.info`, `*.4DForm`, `*.4DProject`, `*.avsc`, `*.code-snippets`, `*.code-workspace`, `*.hujson`, `*.json`, `*.JSON-tmLanguage`, `*.json5`, `*.jsonc`, `*.mcmeta`, `*.slnlaunch`, `*.sublime-build`, `*.sublime-color-scheme`, `*.sublime-commands`, `*.sublime-completions`, `*.sublime-keymap`, `*.sublime-macro`, `*.sublime-menu`, `*.sublime-mousemap`, `*.sublime-project`, `*.sublime-settings`, `*.sublime-theme`, `*.sublime-workspace`, `*.sublime_metrics`, `*.sublime_session`, `*.webapp`, `*.webmanifest`, `*.yyp` |
| Kotlin | `*.kt`, `*.ktm`, `*.kts` |
| Lean | `*.hlean`, `*.lean` |
| Lua | `.luacheckrc`, `*.lua`, `*.nse`, `*.p8`, `*.pd_lua`, `*.rbxs`, `*.rockspec`, `*.wlua` |
| Makefile | `BSDmakefile`, `GNUmakefile`, `Kbuild`, `Makefile`, `mkfile`, `*.mak`, `*.makefile`, `*.mk` |
| Markdown | `contents.lr`, `*.livemd`, `*.markdown`, `*.md`, `*.mdown`, `*.mdwn`, `*.mkd`, `*.mkdn`, `*.mkdown`, `*.ronn` |
| MDX | `*.mdx` |
| Nix | `*.nix` |
| OCaml | `*.eliom`, `*.eliomi`, `*.ml`, `*.ml4`, `*.mli` |
| PHP | `.php_cs`, `.php_cs.dist`, `Phakefile`, `*.aw`, `*.ctp`, `*.php`, `*.php3`, `*.php4`, `*.php5`, `*.phps`, `*.phpt`, `*.phtml` |
| Prisma | `*.prisma` |
| Protocol Buffers | `*.proto` |
| Python | `.gclient`, `DEPS`, `SConscript`, `SConstruct`, `wscript`, `*.gyp`, `*.gypi`, `*.lmi`, `*.py`, `*.py3`, `*.pyde`, `*.pyi`, `*.pyp`, `*.pyt`, `*.pyw`, `*.tac`, `*.vpy`, `*.wsgi`, `*.xpy` |
| Ruby | `.irbrc`, `.pryrc`, `.simplecov`, `Appraisals`, `Berksfile`, `Brewfile`, `Buildfile`, `Capfile`, `Dangerfile`, `Deliverfile`, `Fastfile`, `Gemfile`, `Guardfile`, `Jarfile`, `Mavenfile`, `Podfile`, `Puppetfile`, `Rakefile`, `Snapfile`, `Steepfile`, `Thorfile`, `Vagrantfile`, `buildfile`, `*.builder`, `*.eye`, `*.gemspec`, `*.god`, `*.jbuilder`, `*.mspec`, `*.podspec`, `*.prawn`, `*.rabl`, `*.rake`, `*.rb`, `*.rbi`, `*.rbuild`, `*.rbw`, `*.rbx`, `*.ru`, `*.ruby`, `*.thor`, `*.watchr` |
| Rust | `*.rs` |
| Scala | `*.kojo`, `*.sbt`, `*.scala` |
| SQL | `*.mysql`, `*.sql`, `*.udf`, `*.viw` |
| Starlark | `BUCK`, `BUILD`, `Tiltfile`, `WORKSPACE`, `*.bazel`, `*.bzl`, `*.bzlmod`, `*.star` |
| Swift | `*.swift` |
| TOML | `Cargo.lock`, `Cargo.toml.orig`, `Gopkg.lock`, `Pipfile`, `mise.local.lock`, `mise.lock`, `pdm.lock`, `poetry.lock`, `uv.lock`, `*.toml` |
| TypeScript | `*.cts`, `*.d.ts`, `*.mts`, `*.ts`, `*.tsx` |
| XML | `.classpath`, `.project`, `App.config`, `NuGet.config`, `Settings.StyleCop`, `Web.Debug.config`, `Web.Release.config`, `Web.config`, `packages.config`, `*.adml`, `*.admx`, `*.axaml`, `*.axml`, `*.ccproj`, `*.ccxml`, `*.clixml`, `*.cproject`, `*.cscfg`, `*.csdef`, `*.csproj`, `*.ct`, `*.depproj`, `*.dita`, `*.ditamap`, `*.ditaval`, `*.dll.config`, `*.dotsettings`, `*.fsproj`, `*.fxml`, `*.glade`, `*.gmx`, `*.grxml`, `*.hzp`, `*.icls`, `*.iml`, `*.ivy`, `*.jelly`, `*.jsproj`, `*.mdpolicy`, `*.meta4`, `*.mjml`, `*.mxml`, `*.natvis`, `*.ndproj`, `*.nproj`, `*.nuspec`, `*.odd`, `*.pkgproj`, `*.props`, `*.ps1xml`, `*.psc1`, `*.pubxml`, `*.qhelp`, `*.rbxmx`, `*.rdf`, `*.resx`, `*.rss`, `*.scxml`, `*.sfproj`, `*.shproj`, `*.slnx`, `*.srdf`, `*.storyboard`, `*.stTheme`, `*.sublime-snippet`, `*.targets`, `*.tmCommand`, `*.tml`, `*.tmLanguage`, `*.tmPreferences`, `*.tmSnippet`, `*.tmTheme`, `*.urdf`, `*.ux`, `*.vbproj`, `*.vcxproj`, `*.vsixmanifest`, `*.vssettings`, `*.vstemplate`, `*.vxml`, `*.wixproj`, `*.wsdl`, `*.wsf`, `*.wxi`, `*.wxl`, `*.wxs`, `*.x3d`, `*.xacro`, `*.xaml`, `*.xib`, `*.xlf`, `*.xliff`, `*.xmi`, `*.xml`, `*.xproj`, `*.xsd`, `*.xsl`, `*.xslt`, `*.xspec`, `*.xul`, `*.zcml` |
| YAML | `.clang-format`, `.clang-tidy`, `.clangd`, `.gemrc`, `glide.lock`, `pixi.lock`, `*.cff`, `*.mir`, `*.reek`, `*.rviz`, `*.sublime-syntax`, `*.yaml`, `*.yaml-tmlanguage`, `*.yml` |
| Zsh | `.zlogin`, `.zlogout`, `.zprofile`, `.zshenv`, `*.zsh`, `*.zsh-theme`, `*.zshrc` |

<!-- </block> -->

### Extension mappings

Map an extension, multi-part suffix (`y.rs`), or full file name (`Earthfile`) with `-E` (or `[extensions]` in
[Config File](#config-file)):

```shell
blockwatch -E cu=cpp -E cuh=cpp
```

Mappings apply in rules 1 and 2 and override defaults for the same key. Longest suffix still wins:

- `-E txt=md` maps `notes.txt` to Markdown, but `CMakeLists.txt` stays CMake (override with `-E CMakeLists.txt=md`).
- `-E Earthfile=Dockerfile` doesn't cover variants like `Earthfile.ci` (map `-E Earthfile.ci=Dockerfile` too).

## Enabling and Disabling Validators

Use `-e` (run only these) or `-d` (skip these); can't be combined. Set project defaults with `enable` / `disable` in
[Config File](#config-file).

```shell
# Run all validators except check-ai
blockwatch -d check-ai

# Run only keep-sorted and keep-unique
blockwatch -e keep-sorted -e keep-unique
```

## Selecting Blocks

`--only-block` and `--skip-block` filter by named block address (`FILE:BLOCK_NAME`):

```shell
# Check only the cli-docs block
blockwatch --only-block docs/cli.md:cli-docs

# Check every block but these two
blockwatch --skip-block docs/cli.md:cli-docs --skip-block src/cli/flags.rs:cli-flags
```

- Repeatable; `--only-block` and `--skip-block` can't be combined.
- Unnamed blocks can't be selected (give them a `name`, or use paths / `--ignore` for whole files).
- Unknown addresses (missing file, unsupported file, or missing block name) fail the run.
- Addressing a block excluded by paths, `--ignore`, or `--only-changed` is allowed.
- Filters intersect: a block runs only if all active filters allow it.
- Skipped blocks still work as `affects`/`same-as` targets and appear in `blockwatch list`; no validator runs on them and
  `--verbosity` doesn't count them.

Set project defaults with `only-blocks` / `skip-blocks` in [Config File](#config-file). CLI flags override config, e.g.
skip a network block by default and run it in a scheduled job:

```toml
skip-blocks = ['src/models.rs:latest-model']
```

```shell
blockwatch --only-block src/models.rs:latest-model
```

## Config File

Project-wide settings live in `blockwatch.toml` at the repo root:

```toml
ignore = ['**/generated/**', 'tests/testdata/**']
disable = ['check-ai']

[extensions]
cu = 'cpp'
sarif = 'json'
```

- Always loaded from the repo root regardless of working directory (optional; omitted = flags only).
- `--config FILE` loads another file instead (path relative to cwd; must exist).
- Applies to `list` too, except `only-blocks` and `skip-blocks`.
- Use single quotes for globs so TOML doesn't escape backslashes.

<!-- <block name="config-keys" same-as="src/config.rs:config-keys" same-as-format="identifier"
     same-as-pattern="^\|\s*`(?P<value>[a-z-]+)`"> -->

| Key           | Flag           | When the flag is given too                        |
|---------------|----------------|---------------------------------------------------|
| `ignore`      | `--ignore`     | Both lists apply.                                 |
| `extensions`  | `-E`           | Both apply. The flag wins for the same extension. |
| `enable`      | `--enable`     | The flags' selection replaces the config's.       |
| `disable`     | `--disable`    | The flags' selection replaces the config's.       |
| `only-blocks` | `--only-block` | The flags' selection replaces the config's.       |
| `skip-blocks` | `--skip-block` | The flags' selection replaces the config's.       |

<!-- </block> -->

Invalid values, conflicting keys (`enable` + `disable`, or `only-blocks` + `skip-blocks`), and unknown keys fail the
run:

<!-- <block name="config-key-error" same-as-pattern="`(?P<value>[a-z-]+)`"> -->

```text
Error: invalid config file "blockwatch.toml"

Caused by:
    TOML parse error at line 1, column 1
      |
    1 | ignor = ['x']
      | ^^^^^
    unknown field `ignor`, expected one of `ignore`, `extensions`, `enable`, `disable`, `only-blocks`, `skip-blocks`, `block`
```

<!-- </block> -->

Not configurable in `blockwatch.toml`:

- Per-run flags: paths/globs, `--diff`, `--only-changed`, `--suppress`, `--suppress-from`.
- Output flags: `--format`, `--verbosity`.
- `check-ai` / `check-lua` env vars (kept out of repo files so fork PRs can't enable unsafe Lua or redirect API keys).

### Blocks in the Config File

`[[block]]` declares a **virtual block** without comment tags — useful for comment-free formats (`package.json`),
immutable files (migrations, prompts), single values, or centralized rules.

| `target`                | `target-pattern`                | The block wraps                   |
|-------------------------|---------------------------------|-----------------------------------|
| `package.json#/version` | not allowed                     | the [symbol](symbols.md)          |
| `settings.py`           | `'^MODEL = "(?P<value>[^"]+)"'` | the text that the pattern matches |
| `settings.py`           | none                            | the whole file                    |

```toml
# When the React version changes, the install guide must change too.
[[block]]
target = 'package.json#/dependencies/react'
name = 'react-version'
affects = 'docs/install.md:react-version'

# A scalar is checked as its value, without the key and the quotes.
[[block]]
target = 'package.json#/version'
line-pattern = '^\d+\.\d+\.\d+$'

[[block]]
target = 'package.json#/keywords'
keep-sorted = true
keep-sorted-pattern = '^"(?P<value>[^"]+)",?$'

# A build copies settings.py as it is, so it can't hold a tag. The block is just `model-b` in `MODEL = "model-b"`.
[[block]]
target = 'settings.py'
target-pattern = '^MODEL = "(?P<value>[^"]+)"'
name = 'model'
same-as = 'config/models.json#/default'

# Every environment variable the worker reads must be one that src/config.rs lists.
[[block]]
target = 'worker/env.py'
same-as = 'src/config.rs:env-vars'
same-as-mode = 'subset'
same-as-pattern = 'os\.environ\["(?P<value>[A-Z_]+)"\]'
```

- `target` (required): file path, glob ([Glob targets](#glob-targets)), or symbol (`package.json#/version`). Named block
  targets fail.
- `target-pattern`: regex selecting text inside a file target ([Target patterns](#target-patterns)).
- `target-if`: filters files matched by a glob `target` ([Glob targets](#glob-targets)).
- All other keys are standard block attributes; unknown attributes fail.
- Types: strings, `true` for valueless attributes (`keep-unique = true`), integers (`check-lua-timeout = 30`), or
  non-empty string lists for `affects`/`same-as` (each list item is one reference, so commas inside titles like
  `'README.md#/Install, upgrade'` stay intact; plain strings split on commas).
- Multiple entries can target the same file; block `name` values must stay unique per file.

#### Target patterns

- **Must match once:** 0 or >1 matches in the file fail the run (error lists match lines).
- **Line anchors:** `^` and `$` match line boundaries (`\r\n` supported); `.` doesn't match newlines.
- **Multi-line matches:** use `(?s)` with lazy quantifiers, e.g. `(?s)^CREATE TABLE users \(.*?^\);` (`.*` is greedy).
- **`value` group:** if present, selects the block content (matching a branch without `value` fails); otherwise the whole
  match is used.

Virtual block behavior:

- **Any text file works** for pattern or whole-file blocks (`.txt`, `.csv`, etc.); symbol targets require a language
  with [symbols](symbols.md).
- **Symlinks resolve to their target file** (violations report under the target path).
- **Content:** scalars yield decoded value (`1.2.3`); objects/arrays/tables yield source text with key; patterns yield
  `value` group or full match; whole files yield full text.
- **Reporting & naming:** violations report in the wrapped file; `name` shares the file's block namespace and works with
  `affects` / `same-as`.
- **Filtering:** path/glob/`--ignore`/`.gitignore` filters apply to the wrapped file; references still resolve.
- **Change detection:** counts as changed when the diff touches the wrapped region *or* the `[[block]]` entry in
  `blockwatch.toml`.
- **Resolution errors** (missing file/symbol, syntax error, split TOML table, 0 or >1 regex matches) stop the run and
  show the config line:

```text
Error: invalid block at line 7 of "blockwatch.toml"

Caused by:
    0: target package.json#/versoin does not resolve
    1: symbol not found; did you mean: /version
```

[`blockwatch list`](#the-list-command) reports virtual blocks under their wrapped file.

#### Glob targets

A glob in `target` creates one virtual block per matching file (including new files added later):

```toml
# Every plugin has the version of the root package.
[[block]]
target = 'plugins/*/package.json#/version'
same-as = 'package.json#/version'

# Every module uses the Go version of the root module.
[[block]]
target = 'modules/*/go.mod#/go'
same-as = 'go.mod#/go'
```

- Uses the same glob syntax as [`same-as-paths`](validators/same-as.md#paths-as-targets) (`*`, `**`, `{a,b}`).
- Skips `.gitignore`d files and symlinks.
- Existing paths (`app/[id]/meta.json`) are treated literally, not as globs.
- A glob matching zero files fails the run.
- Editing the `[[block]]` entry marks every block it generates as changed.
- **`target-if`** keeps only glob matches passing all listed conditions (others are skipped):

  | Key        | Each item                            | A file passes when                       |
  |------------|--------------------------------------|------------------------------------------|
  | `symbols`  | A symbol path, written like `#/path` | the file has that symbol                 |
  | `patterns` | A regex                              | the regex matches the file at least once |

  ```toml
  # Check PR path filters on workflows that filter push paths and also run on pull_request.
  [[block]]
  target = '.github/workflows/*.yml#/on/push/paths'
  target-if = { symbols = ['#/on/push/paths', '#/on/pull_request'] }
  same-as = '#/on/pull_request/paths'

  # Check the database URL only in the services that use Postgres.
  [[block]]
  target = 'services/*/.env'
  target-pattern = '^DB_URL=(?P<value>.+)$'
  target-if = { patterns = ['^DB_DRIVER=postgres$'] }
  line-pattern = '^postgres://'
  ```

  - With `symbols` or a symbol `target`, every glob-matched file must support [symbols](symbols.md) and parse cleanly,
    even if it fails `patterns`.
  - `symbols` passes even on duplicate matches; if a filter like `~[name=a]` matches several items, the remaining path
    must exist under at least one.
  - `patterns` matches line anchors (`^`, `$`), must match >= 1 character (no empty matches like `^$`), and forbids a
    `value` group.
  - Passing files must still resolve `target`, or the run fails.
  - Diffing a `target-if` symbol or pattern marks the entry changed (`--only-changed` runs it; `affects` doesn't fire).
  - Fails if zero glob-matched files pass `target-if` (skipped on partial runs: path args, `--ignore`, `explain`, or
    `--only-changed` unless the `[[block]]` entry changed).

## Suppressing a Violation

`--suppress` (repeatable) keeps matching violations from failing the exit code. They still appear in output at their
original severity with `"suppressed": true`.

```shell
blockwatch --suppress docs/cli.md:cli-docs:keep-sorted
```

### The Address of a Violation

```text
FILE[:BLOCK_NAME[:VALIDATOR[:HASH]]]
```

Copy full addresses directly from diagnostic output:

- `FILE:BLOCK_NAME` identifies one block (paths containing `:` can't be addressed).
- `VALIDATOR` matches the `-d` / `-e` validator name.
- `HASH` distinguishes sibling violations for `keep-sorted`, `keep-unique`, `line-pattern`, `affects`, and `same-as`.

Shorter prefixes match wider scopes (only `FILE` is required):

| Address                          | Suppresses                                          |
|----------------------------------|-----------------------------------------------------|
| `FILE`                           | every violation in that file, named blocks or not   |
| `FILE:BLOCK_NAME`                | every violation of that block                       |
| `FILE:BLOCK_NAME:VALIDATOR`      | every violation that validator reports on the block |
| `FILE:BLOCK_NAME:VALIDATOR:HASH` | exactly one violation                               |

Unnamed blocks have no `address` field and can only be suppressed by `FILE`. Unmatched addresses are ignored.

### Suppressing from a File

`--suppress-from <FILE>` (repeatable) applies every matching line in `FILE` as `--suppress` (case-insensitive; other
lines are ignored):

```text
blockwatch-suppress: api.md:handler:affects
```

Works with commit messages in a [`commit-msg` hook](ci.md#plain-git-hook) or across a PR range:

```shell
git log --format=%B "$BASE..$HEAD" > msgs
git diff --patch "$BASE...$HEAD" | blockwatch --diff --suppress-from msgs
```

`FILE` may live outside the repo. See [Suppressing Violations From a Job](ci.md#suppressing-violations-from-a-job) for
trust considerations on PR ranges.

## SARIF Output

`--format sarif` writes [SARIF 2.1.0](https://docs.oasis-open.org/sarif/sarif/v2.1.0/sarif-v2.1.0.html) to **stderr**
(stdout stays free for run reports):

```shell
blockwatch --format sarif 2> blockwatch.sarif
```

<!-- <block name="sarif-example" same-as-pattern='\d+\.\d+\.\d+'> -->

```json
{
  "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
  "version": "2.1.0",
  "runs": [
    {
      "tool": {
        "driver": {
          "name": "blockwatch",
          "version": "0.23.4",
          "semanticVersion": "0.23.4",
          "informationUri": "https://github.com/mennanov/blockwatch",
          "rules": [
            {
              "id": "keep-sorted",
              "name": "keep-sorted",
              "shortDescription": { "text": "Requires the lines of a block to stay in order." },
              "helpUri": "https://github.com/mennanov/blockwatch/blob/v0.23.4/docs/validators/keep-sorted.md"
            }
          ]
        }
      },
      "columnKind": "unicodeCodePoints",
      "results": [
        {
          "ruleId": "keep-sorted",
          "ruleIndex": 0,
          "level": "error",
          "message": { "text": "Block fruits.py:fruits at line 2 has an out-of-order line 4 (asc)" },
          "locations": [
            {
              "physicalLocation": {
                "artifactLocation": { "uri": "fruits.py" },
                "region": { "startLine": 4, "startColumn": 5, "endLine": 4, "endColumn": 13 }
              }
            }
          ],
          "partialFingerprints": { "blockwatchAddress/v1": "fruits.py:fruits:keep-sorted:bbd61689" },
          "properties": {
            "address": "fruits.py:fruits:keep-sorted:bbd61689",
            "data": { "order_by": "asc" }
          }
        }
      ]
    }
  ]
}
```

<!-- </block> -->

- Clean runs emit an empty `results` array.
- Only fired rules appear in `rules`, with `helpUri` pinned to the running version.
- `level` maps [severity](validators/README.md#severity): `error` -> `error`, `warning` -> `warning`, `info`/`hint` ->
  `note`.
- [Suppressed](#suppressing-a-violation) violations include `"suppressions": [{"kind": "external"}]`.
- `partialFingerprints` and `properties.address` hold the violation [address](#the-address-of-a-violation) (omitted for
  unnamed blocks).
- Paths are repo-relative and percent-encoded as URIs.
- Lines and columns are 1-based (`columnKind: "unicodeCodePoints"`, exclusive end column).
- Incompatible with `list` and `explain`. See [CI Integration](ci.md#github-code-scanning) for GitHub upload.

## The `list` Command

Prints all discovered blocks as JSON without validating. Uses the same [run modes](#run-modes) and stdin rules as the
default command (safe to pipe like `blockwatch list "src/**/*.ts" | jq`).

```shell
# List all blocks in the repository
blockwatch list

# Restrict block listing to specific paths or globs
blockwatch list src "**/*.md"

# List all blocks, marking the ones the diff changed
git diff --patch | blockwatch list --diff

# List only the blocks the diff changed
git diff --patch | blockwatch list --diff --only-changed
```

- `is_content_modified` is `true` only for blocks touched under `--diff`.
- [Virtual blocks](#blocks-in-the-config-file) add `config_line`; `line` and `column` point to the wrapped target.
- Lines and columns are 1-based Unicode character counts, half-open `[start, end)`.

### Output Example

```json
{
  "src/lib.rs": [
    {
      "attributes": {
        "affects": ["README.md:supported-langs"],
        "name": "languages-code"
      },
      "column": 4,
      "is_content_modified": false,
      "line": 12,
      "name": "languages-code"
    },
    {
      "attributes": {
        "keep-sorted": "asc"
      },
      "column": 8,
      "is_content_modified": false,
      "line": 40,
      "name": "(unnamed)"
    }
  ],
  "package.json": [
    {
      "attributes": {
        "line-pattern": "^\\d+\\.\\d+\\.\\d+$",
        "same-as": ["README.md:version", "docs/install.md"]
      },
      "column": 3,
      "config_line": 7,
      "is_content_modified": false,
      "line": 3,
      "name": "(unnamed)"
    }
  ]
}
```

Unnamed blocks appear as `(unnamed)`. `affects` and `same-as` are string arrays; other attributes are normalized strings
(`"asc"`, `"<=50"`). Blocks are in source order and attributes are sorted by key; file keys are unordered (use
[`--verbosity full`](#full-reports) for deterministic file ordering).

## The `explain` Command

Checks one named block (`FILE:BLOCK_NAME`) and prints what each validator extracted as JSON. Useful to verify regexes
match what you intended.

```shell
blockwatch explain src/colors.py:colors
blockwatch explain package.json:version                              # a block from blockwatch.toml
git diff --patch | blockwatch explain --diff src/colors.py:colors   # affects needs the diff
```

- Requires a named block. Accepts `--diff`, `--config`, `-E`, and `--ignore` only.
- Ignores `only-blocks` / `skip-blocks` from config; still respects `enable` / `disable`.
- Explanation goes to stdout; violations go to stderr; [exit codes](#exit-codes) match normal runs (`check-ai` still
  calls the API).

### Explain Output Example

```python
COLORS = [
    # <block name="colors" keep-sorted="asc" keep-sorted-pattern='"(?P<value>\w+)"'>
    "blue",
    "red",
    # </block>
]
```

`blockwatch explain src/colors.py:colors`:

```json
{
  "block": {
    "attributes": {
      "keep-sorted": "asc",
      "keep-sorted-pattern": "\"(?P<value>\\w+)\"",
      "name": "colors"
    },
    "column": 7,
    "is_content_modified": false,
    "line": 2,
    "name": "colors"
  },
  "checks": {
    "keep-sorted": {
      "format": "lexicographic",
      "lines": [
        { "line": 3, "text": "\"blue\",", "value": "blue" },
        { "line": 4, "text": "\"red\",", "value": "red" }
      ],
      "order": "asc"
    }
  },
  "content": {
    "start": { "line": 2, "character": 85 },
    "end": { "line": 5, "character": 5 },
    "text": "\n    \"blue\",\n    \"red\",\n    "
  },
  "disabled": [],
  "file": "src/colors.py",
  "with_diff": false
}
```

| Key         | Meaning                                                                                                                                      |
|-------------|----------------------------------------------------------------------------------------------------------------------------------------------|
| `block`     | Block metadata, same shape as [`list`](#the-list-command).                                                                                   |
| `checks`    | Per-validator trace ([What Each Validator Shows](#what-each-validator-shows)).                                                               |
| `content`   | Text passed to validators (`start` inclusive, `end` exclusive, 1-based character columns; decoded value for quoted/escaped virtual scalars). |
| `disabled`  | Block validators turned off by config (omitted from `checks`).                                                                               |
| `file`      | Block's file path.                                                                                                                           |
| `with_diff` | Whether `--diff` was passed.                                                                                                                 |

### What Each Validator Shows

Traces stop where the validator stops (e.g. first out-of-order line). `line` is the file line number; `text` is the
trimmed line.

| Validator      | Fields                                                                                                                                                                                                         |
|----------------|----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|
| `same-as`      | `records` (`line`, `match`, formatted `groups`), `mode`, `symbol_paths` (with `same-as-symbols`), `targets` (`records`, `symbol_paths`, `reason` or `null`), `paths` (`glob`, `matched`, `records`, `reason`). |
| `keep-sorted`  | `lines` (`line`, `text`, `value` or `null` if skipped by pattern), `format`, `order`.                                                                                                                          |
| `keep-unique`  | Same `lines` shape; duplicates add `duplicate_of` (first line).                                                                                                                                                |
| `line-pattern` | `lines` (`match`, `fails` on failure, `forbidden_match`).                                                                                                                                                      |
| `line-count`   | Same `lines` shape (`value != null` counts), `actual`, `op`, `expected`.                                                                                                                                       |
| `affects`      | `block_changed`; per target: `changed` or `reason`.                                                                                                                                                            |
| `check-lua`    | `content`, `affects` (without target content), `lua_error` or `null`.                                                                                                                                          |
| `check-ai`     | `model`, `prompt`, `response` (`null` when `check-ai-pattern` matches nothing).                                                                                                                                |

## Run Reports

Default runs print nothing on success. Use `--verbosity` to print a report to **stdout** (violations stay on **stderr**):

| Level            | Output                                                           |
|------------------|------------------------------------------------------------------|
| `none` (default) | Nothing.                                                         |
| `summary`        | One line of counts.                                              |
| `full`           | A JSON report of every block and the validators that checked it. |

```shell
blockwatch --verbosity summary
blockwatch: mode=all, 34/240 files, 61 blocks (3 unchecked, 2 need --diff), 73 checks, 0 violations
```

- `mode=all` — [run mode](#run-modes): `all`, `all+diff`, or `only-changed`.
- `34/240 files` — 34 of 240 read files contained blocks.
- `61 blocks (3 unchecked, 2 need --diff)` — `need --diff` appears only in `mode=all` (read `mode=` first if parsing).
- `73 checks` — total validator executions across blocks.
- `0 violations` — total violations found.

Why a block is counted as `unchecked`:

- **Target-only block:** only has `name` so other blocks can point to it.
- **Diff-only rule without `--diff`:** e.g. `affects` in `mode=all` (counted in `need --diff`).
- **Orphan modifier:** e.g. `keep-sorted-pattern` without `keep-sorted` (check `--verbosity full` attributes).

### Reports Under a Diff

Under `--diff --only-changed`, the report lists only touched blocks (matching `blockwatch list --diff --only-changed`).
Referenced targets outside the diff are still read to validate, but don't appear in the report unless also modified:

```shell
git diff --patch | blockwatch --diff --only-changed --verbosity summary
blockwatch: mode=only-changed, 1/1 files, 1 block (0 unchecked), 1 check, 1 violation
```

Violations go to stderr as JSON keyed by file:

```json
{
  "fileA.py": [
    {
      "address": "fileA.py:a:affects:1d7a4c02",
      "code": "affects",
      "data": {
        "affected_block_file_path": "fileB.py",
        "affected_block_name": "b"
      },
      "message": "Block fileA.py:a at line 1 is modified, but fileB.py:b is not",
      "range": {
        "end": {
          "character": 40,
          "line": 1
        },
        "start": {
          "character": 3,
          "line": 1
        }
      },
      "severity": 1
    }
  ]
}
```

- `severity` uses [LSP numbers](validators/README.md#severity): `1` error, `2` warning, `3` info, `4` hint.
- `address` is omitted for unnamed blocks (see [Suppressing a Violation](#suppressing-a-violation)).
- Suppressed violations add `"suppressed": true` and keep their original `severity`; consumers checking `severity` must
  skip suppressed items.

When the diff touches the target too, it appears in the report (with empty `checks` if it only has `name`):

```shell
git diff --patch | blockwatch --diff --only-changed --verbosity summary
blockwatch: mode=only-changed, 2/2 files, 2 blocks (1 unchecked), 1 check, 0 violations
```

### Full Reports

`--verbosity full` outputs `summary` plus `files` (like `blockwatch list`, adding `checks` per block).
`blocks_needing_diff` is present only in `mode=all`.

```json
{
  "summary": {
    "mode": "all",
    "files_scanned": 240,
    "files_with_blocks": 34,
    "files_skipped": 179,
    "blocks": 61,
    "blocks_unchecked": 3,
    "blocks_needing_diff": 2,
    "checks": 73,
    "violations": 0,
    "validators": {
      "affects": 41,
      "check-lua": 12,
      "keep-sorted": 20
    }
  },
  "files": {
    "src/validators/check_ai.rs": [
      {
        "attributes": {
          "affects": ["docs/validators/check-ai.md:check-ai-env-vars"],
          "name": "check-ai-env-vars",
          "same-as": ["docs/validators/check-ai.md:check-ai-env-vars"],
          "same-as-pattern": "BLOCKWATCH_AI_[A-Z_]+"
        },
        "checks": [
          "affects",
          "same-as"
        ],
        "column": 4,
        "is_content_modified": true,
        "line": 31,
        "name": "check-ai-env-vars"
      }
    ]
  }
}
```

- Deterministic: files are sorted by path and `checks` by validator name.
- Violations stay on stderr; they aren't duplicated here.
- Incompatible with `list`.

## The `skill` Command

`blockwatch skill` prints the built-in AI agent `SKILL.md` for the installed version (works outside a repo too). Don't
commit its output — save the stub from [Installing this skill](../src/skill.md#installing-this-skill) instead. See
[Annotating Codebases with AI Agents](agents.md).

## Exit Codes

| Code | Description                                                                                                                                         |
|------|-----------------------------------------------------------------------------------------------------------------------------------------------------|
| `0`  | Pass. No unsuppressed `error` violations (non-`error` [severity](validators/README.md#severity) or [suppressed](#suppressing-a-violation) allowed). |
| `1`  | Fail. At least one unsuppressed `error` violation found.                                                                                            |
| `2`  | Error. Run couldn't finish (bad flag, config, or tag, unreadable file, missing API key, etc.); details on stderr.                                   |

---

[← Return to README](../README.md)
