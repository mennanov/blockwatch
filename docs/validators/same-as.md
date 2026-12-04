# `same-as`

Checks that two or more places hold the **same value**. [`affects`](affects.md) only checks that linked blocks were
edited together. `same-as` compares what they contain. Use it for constants, lists and versions that are copied in
several places.

It runs on every scan, with or without a diff.

## Syntax

| Attribute         | Value                                                                                | Default                                  |
|-------------------|--------------------------------------------------------------------------------------|------------------------------------------|
| `same-as`         | One or more [targets](#targets), comma-separated                                     | —                                        |
| `same-as-paths`   | A [glob](#paths-as-targets) of paths to compare                                      | —                                        |
| `same-as-pattern` | A regex that picks the values to compare                                             | each line                                |
| `same-as-symbols` | `paths` (see [Compare symbol paths](#compare-symbol-paths))                          | —                                        |
| `same-as-mode`    | `set`, `sequence`, `single` or `subset`                                              | [`sequence` or `set`](#comparison-modes) |
| `same-as-format`  | `numeric`, `identifier` or `flat`, or [one for each group](#a-format-for-each-group) | text                                     |

`same-as-mode` and `same-as-format` work only next to `same-as` or `same-as-paths`. `same-as-pattern` also works next
to `name`, because a block with a name can be a target. `same-as-symbols` works only next to `same-as` on a `[[block]]`
entry that wraps a file or symbol, and can't be combined with `same-as-paths` or a named block target (`file:name`). On
any other block, they stop the run, because they would do nothing there.

## Targets

| Target       | Compares against                                             |
|--------------|--------------------------------------------------------------|
| `file:name`  | the block called `name` in `file`                            |
| `:name`      | the block called `name` in the same file                     |
| `file`       | all of `file` (see [Whole files](#whole-files-as-targets))   |
| `file#/path` | one value inside `file` (see [Symbols](#symbols-as-targets)) |
| `#/path`     | one value inside the same file                               |

## Example

With no other attributes, both blocks must hold **identical** text: the same lines in the same order. Blank lines and
indentation don't count. This suits
text you can't share any other way, such as a command shown in two docs:

**README.md**:

```markdown
[//]: # (<block same-as="docs/ci.md:pre-commit">)

    git diff --patch --cached | blockwatch --diff --only-changed

[//]: # (</block>)
```

**docs/ci.md**:

```markdown
[//]: # (<block name="pre-commit">)

    git diff --patch --cached | blockwatch --diff --only-changed

[//]: # (</block>)
```

Usually, though, the two places don't hold the same text. Then each block says **which parts to compare**.

## Pick values with `same-as-pattern`

Each block has its own regex. Every match is a value: the `(?P<value>…)` group if the pattern has one, otherwise the
whole match. A pattern with [other named groups](#compare-several-groups) compares those too. A line can hold several
values. Lines without a match are skipped, and so are empty matches. So is a match of a branch without the `value`
group: `^(?:none|(?P<value>\w+))$` skips the line `none`. This lets you compare blocks written in different formats:

```rust
// <block same-as="README.md:supported-env-vars" same-as-pattern="BLOCKWATCH_AI_[A-Z_]+">
const API_KEY: &str = "BLOCKWATCH_AI_API_KEY";
const API_URL: &str = "BLOCKWATCH_AI_API_URL";
// </block>
```

```markdown
[//]: # (<block name="supported-env-vars" same-as-pattern="BLOCKWATCH_AI_[A-Z_]+">)

- `BLOCKWATCH_AI_API_KEY`: API key.
- `BLOCKWATCH_AI_API_URL`: API URL.

[//]: # (</block>)
```

### Compare several groups

A pattern can have several named groups, such as a code and its message. Then each match is one record, and the
records are compared whole. So a message that moves to another code fails, even though the messages alone still agree:

```rust
// <block same-as="docs/errors.md:errors" same-as-pattern='(?P<code>\d+) => "(?P<message>[^"]+)"'>
404 => "not found",
409 => "already exists",
// </block>
```

```markdown
<!-- <block name="errors" same-as-pattern="^- `(?P<code>\d+)`: (?P<message>.+)$"> -->
- `404`: already exists
- `409`: not found
<!-- </block> -->
```

The run reports:

```text
missing: [{code: "404", message: "already exists"}, {code: "409", message: "not found"}]; missing from target: [{code: "404", message: "not found"}, {code: "409", message: "already exists"}]
```

- **Groups match by name**, not by their place in the pattern. So one side can write the message before the code.
- **Both patterns need the same groups.** Otherwise the run reports
  `same-as-pattern groups differ: code, message != message`.
- **A pattern without named groups has one group, `value`.** So does a block without a pattern. Either can be compared
  with a pattern whose only group is `value`.
- **A match is skipped when one of its groups is not in the match, or is empty.**
- **A record must fit on one line,** because the pattern reads one line at a time.
- **`same-as-format` applies to every group,** unless you give [each group its own](#a-format-for-each-group).
- **To group part of a pattern without comparing it, use `(?:…)`.** It captures nothing.

### Lines are not part of the comparison

With a pattern, only the values count, not how they are split into lines. These two blocks agree, even in `sequence`
mode:

```rust
// <block same-as="b.md:letters" same-as-pattern="[A-Z]+" same-as-mode="sequence">
A, B
C, D
// </block>
```

```markdown
[//]: # (<block name="letters" same-as-pattern="[A-Z]+">)

A, B, C D

[//]: # (</block>)
```

If the layout matters, leave the pattern off. Without one, the content is compared line by line.

## Whole files as targets

A target without `:` or `#` is a whole file. The block is compared against the file's full text, and nothing in the
file is parsed. So any file can be a target, even one that can't hold a block, such as `.nvmrc` or a lockfile:

```rust
// <block same-as=".nvmrc" same-as-pattern="\d+\.\d+\.\d+">
pub const NODE_VERSION: &str = "20.11.1";
// </block>
```

The file has no block of its own, so the referencing block's pattern reads both sides. For anything longer than one
line, you will want a pattern: without one, the block must equal the entire file. Or add `same-as-mode="subset"`: then
each line of the block must be a line of the file.

## Symbols as targets

`file#/path` points at one value inside a file. That value is called a **symbol**. `#/path` points into the block's own
file. [Symbols](../symbols.md) lists the files that have symbols and explains how to write a path.

```rust
// <block same-as="package.json#/dependencies/inngest" same-as-pattern="\d+\.\d+\.\d+">
pub const INNGEST_VERSION: &str = "4.18.1";
// </block>
```

This compares only `/dependencies/inngest`. With `same-as="package.json"`, the pattern would pick up every version in
the file.

What a symbol compares as:

- **A string** compares as the text it holds, without its quotes.
- **Any other plain value** compares as written, so `1_000` stays `1_000`.
- **A value that holds other values**, such as an object, a table, a mapping or a list, compares as its text in the
  file.
- **A TOML table written in several places** compares as the text of each place, headers included, in the order they
  appear.

The referencing block's pattern reads the symbol, as it does a whole file.

## Compare symbol paths

`same-as-symbols="paths"` compares the nested leaf symbol paths of files and `#/path` subtrees while ignoring values.
Both sides use `[[block]]` file or symbol targets (no comment tags, `target-pattern`, or `file:name` blocks).

Check every locale file against the canonical catalog in `blockwatch.toml`:

```toml
[[block]]
target = 'locales/*.json'
same-as = 'locales/en.json'
same-as-symbols = 'paths'
```

Given `locales/en.json` with `/auth/signIn/title` and `/auth/signUp/description`, and `locales/fr.json` missing
`signUp.description`:

```text
Block locales/fr.json:(unnamed) at line 1 of "blockwatch.toml" disagrees with locales/en.json: missing: ["/auth/signUp/description"]
```

You can also compare nested subtrees across different paths or allow missing keys in `subset` mode:

```toml
[[block]]
target = 'deploy/staging.yaml#/data'
same-as = 'deploy/prod.yaml#/data'
same-as-symbols = 'paths'
same-as-mode = 'subset'
```

Combine `same-as-pattern` and `same-as-format` to filter paths and normalize naming across formats (for example,
TypeScript camelCase keys against snake_case JSON):

```toml
[[block]]
target = 'locales/fr.json'
same-as = 'locales/en.ts#/messages'
same-as-symbols = 'paths'
same-as-pattern = '^/auth/.+'
same-as-format = 'identifier'
```

- **Relative leaf paths:** Paths start with `/` and use RFC 6901 escaping (`~1` for `/`, `~0` for `~`), relative to
  each side's file root or `#/path` symbol.
- **Filtering with `same-as-pattern`:** The referencing block's pattern runs on each extracted leaf path on both sides,
  keeping matching paths (or named capture groups) and skipping paths that do not match.
- **Per-segment `same-as-format`:** Formats (`identifier`, `flat`, and `numeric`) normalize each `/`-separated path
  segment on its own while keeping `/` separators intact. For example, `/auth/signIn/title` becomes
  `/auth/sign_in/title` under `identifier`, while `/a/b_c` and `/a_b/c` stay distinct. Formatting runs on the encoded
  path text, so escapes such as `~1`, `~0`, and `%2C` are formatted as part of the segment.
- **Lists stop descent:** JSON arrays, YAML sequences, TOML arrays, and TOML `[[array_of_tables]]` yield only their
  own path, such as `/allowed_ips`. Pointing a root at a specific list item, such as `#/services/0` or
  `#/services/~[name=web]`, descends into that item's keys. A whole-file list or list target reports a violation.
- **Empty containers stay leaves:** `{ "a": {} }` yields `/a`, and fails `subset` against `{ "a": { "b": "x" } }`. An
  empty root object (`{}`) yields no paths and reports a violation.
- **Default mode and ordering:** Defaults `same-as-mode` to `set` (order and repeated paths ignored). Add
  `same-as-mode = 'sequence'` to check document order, or `'subset'` when one side can hold fewer keys.
- **Multi-document YAML:** Document roots index each non-empty document (`/0/...`, `/1/...`). Filter by document field,
  such as `#/~[kind=ConfigMap]/data`, when document order can differ. YAML aliases (`*base`) and merge keys
  (`<<: *base`) are not expanded (see [YAML](../symbols.md#yaml)).
- **Repeated paths:** Repeated sibling paths in XML, HCL, or YAML are kept in document order and ignored as repeats in
  `set` mode. TOML still rejects duplicate keys when parsing.

## Paths as targets

`same-as-paths` compares the block with the paths in the repository that match a glob. Use it for a list that must
show every entry of a directory, such as the services in a README:

```markdown
<!-- <block same-as-paths="services/*/" same-as-pattern="services/(?P<value>[a-z-]+)"> -->
- [billing](services/billing)
- [search](services/search)
<!-- </block> -->
```

The glob lists `services/auth/`, `services/billing/` and `services/search/`. The pattern picks `auth`, `billing` and
`search` from them, and `billing` and `search` from the block. So the run reports that `auth` is missing.

- **The block's `same-as-pattern` reads both the block and the paths.** Without a pattern, each line of the block must
  be a path, such as `services/billing/`.
- **The paths are sorted, and each one is listed once.** Without a pattern, or with `same-as-mode="sequence"`, the
  block must list them in that order. To allow any order, add `same-as-mode="set"`.
- **A trailing `/` lists directories.** A directory is listed when it holds a file, and `services/billing/` is listed
  once however many files it holds. Without the `/`, the glob lists files: `crates/*/AGENTS.md`.
- **`*` stops at `/`.** `services/*/` lists `services/billing/`, but not `services/billing/src/`. `**` matches any
  number of directories: `docs/**/*.md`. This differs from path arguments and the `ignore` setting, where `*` also
  matches `/`.
- **It takes one glob.** To list several directories, use braces: `{services,workers}/*/`.
- **Files that `.gitignore` leaves out are not listed,** and neither are symlinks. The `ignore` setting does not apply:
  it chooses which blocks to check, not what a target holds.
- **A glob that matches nothing is a violation,** so a typo in it can't pass.

A block can have both `same-as` and `same-as-paths`. Each target is compared with the block on its own.

## Comparison modes

| `same-as-mode` | Passes when                                                     |
|----------------|-----------------------------------------------------------------|
| `set`          | both sides hold the same values, in any order, ignoring repeats |
| `sequence`     | both sides hold the same values in the same order               |
| `single`       | each side holds exactly one value, and the two are equal        |
| `subset`       | every value in this block also appears in the target            |

Without `same-as-mode`, the mode depends on the block's own attributes. A target's pattern doesn't change it.

- **The block has no `same-as-pattern` or `same-as-symbols`:** `sequence`. Each line that isn't blank is a value, so
  the two sides must hold the same lines in the same order, as in the [example](#example).
- **The block has `same-as-pattern` or `same-as-symbols`:** `set`.

So adding a pattern stops order from mattering. To keep the order, add `same-as-mode="sequence"` too. And a block
without a pattern fails when its target's pattern finds a value twice: `["1.2.3"] != ["1.2.3", "1.2.3"]`. To allow
repeats, add `same-as-mode="set"` or `same-as-mode="subset"`.

When a `set` comparison fails, the message lists only the values that differ: `missing` for values in the target that
this block lacks, and `missing from target` for values in this block that the target lacks.

`subset` checks one direction only. Use it when one side should hold part of the other, like a test that uses only
some of the environment variables:

```rust
// <block same-as="src/config.rs:env-vars" same-as-mode="subset" same-as-pattern="BLOCKWATCH_AI_[A-Z_]+">
const API_KEY: &str = "BLOCKWATCH_AI_API_KEY";
// </block>
```

## Numeric comparison

`same-as-format="numeric"` reads each value as a number, so `60` and `60.0` are equal.

This helps when one value lives in two languages that write it differently. Here a timeout lives in Rust and in
TypeScript. The tags sit right around the number, so each block holds only the number and needs no pattern:

**src/backend.rs**:

```rust
const TIMEOUT: Duration = Duration::from_secs_f64(/* <block same-as="app/config.ts:timeout" same-as-format="numeric"> */ 60.0 /* </block> */);
```

**app/config.ts**:

```typescript
export const timeout = /* <block name="timeout"> */ 60 /* </block> */; // seconds
```

Rust writes `60.0` and TypeScript writes `60`. As numbers they are equal. As text they would not be.

- Numbers are compared exactly, however long they are. Two large IDs never match because of rounding.
- A number can have a sign, a fraction and an exponent: `-1`, `.5`, `1e9`. `inf` and `NaN` are not numbers here.
- `_` can separate digits, so Rust's `1_000_000` equals JSON's `1000000`. It must sit between two digits: `_1`, `1_`,
  `1__0` and `1_.0` are not numbers.

## Identifier comparison

`same-as-format="identifier"` splits each value into words and compares the words. So `PreExistingFailure`,
`pre-existing-failure`, `pre_existing_failure` and `PRE_EXISTING_FAILURE` are equal.

This helps when one name is written in a different style on each side. Here a Rust enum is sent as kebab-case, and the
docs list the values it sends:

**src/report.rs**:

```rust
#[derive(serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Category {
    // <block same-as="docs/report.md:categories" same-as-format="identifier" same-as-pattern="^(?P<value>\w+),$">
    PreExistingFailure,
    ToolBlocked,
    // </block>
}
```

**docs/report.md**:

```markdown
<!-- <block name="categories" same-as-pattern="`(?P<value>[a-z-]+)`"> -->
- `pre-existing-failure`
- `tool-blocked`
<!-- </block> -->
```

- **Words break at a change from lower case to upper case,** and at any character that is not a letter or a digit,
  such as `_`, `-`, `.` or a space.
- **A run of capitals is one word.** `HTTPServer` is `http server`, so it equals `http-server`. serde writes
  `HTTPServer` as `h-t-t-p-server`, and that does not equal `HTTPServer`. Write `HttpServer` instead.
- **A digit stays in the word before it.** `Version2` equals `version2`, but not `version_2`.
- **Where the words break counts.** `Signin` and `sign-in` are not equal. To ignore it, use
  [`flat`](#flat-comparison).
- **The style itself is not checked.** If the docs said `pre_existing_failure`, the words would still match. To catch
  that, let the pattern match only one style. Above, `[a-z-]+` doesn't match `_`, so that value would be missing.
- **Messages show each value in snake_case,** such as `pre_existing_failure`, because that is what is compared.

## Flat comparison

`same-as-format="flat"` lower-cases each value and drops every character that is not a letter or a digit. So
`CronTab`, `cron-tab`, `CRON_TAB` and `crontab` all compare as `crontab`.

This helps when one side writes a name with no word breaks at all. Here a list of Kubernetes kinds is in CamelCase, and
the manifest files that define them use the lower-case plural:

**src/kinds.rs**:

```rust
pub const KINDS: &[&str] = &[
    // <block same-as="deploy/kustomization.yaml:crds" same-as-format="flat" same-as-pattern='"(?P<value>\w+)"'>
    "CronTab",
    "DataSource",
    // </block>
];
```

**deploy/kustomization.yaml**:

```yaml
resources:
  # <block name="crds" same-as-pattern="crds/(?P<value>[a-z]+?)s?\.yaml">
  - crds/crontabs.yaml
  - crds/datasources.yaml
  # </block>
```

The YAML pattern drops the plural `s`: `[a-z]+?` takes as few letters as it can, so `s?` gets the `s`. It only drops a
plain `s`, so `policies.yaml` gives `policie`, which doesn't equal `Policy`.

- **Where the words break doesn't count.** `Signin` equals `sign-in`. When both sides write the word breaks, use
  [`identifier`](#identifier-comparison), which catches `Signin` against `sign-in`.
- **Digits and accents count.** `Version2` equals `version-2`, but not `version`. `CAFÉ` equals `café`, but not `cafe`.
- **Messages show each value as it is compared,** such as `crontab`.

## A format for each group

With [several groups](#compare-several-groups), each group can have its own format. Write `group:format` entries,
separated by commas. Here the names differ in style and the numbers differ in spelling:

```rust
// <block same-as="docs/config.md:defaults" same-as-format="name:identifier,value:numeric" same-as-pattern="const (?P<name>\w+): \w+ = (?P<value>[\d.]+);">
const MAX_RETRIES: u32 = 3;
const TIMEOUT_SECS: f64 = 2.0;
// </block>
```

```markdown
<!-- <block name="defaults" same-as-pattern="^- `(?P<name>[a-z-]+)`: (?P<value>[\d.]+)$"> -->
- `max-retries`: 3
- `timeout-secs`: 2
<!-- </block> -->
```

- **A group without an entry is compared as written.** With `same-as-format="value:numeric"`, `MAX_RETRIES` and
  `max-retries` differ.
- **A format without a group applies to every group.** With `same-as-format="numeric"`, the run reports that
  `MAX_RETRIES` is not a number.
- **The two forms don't mix.** `identifier,value:numeric` is an error.
- **Each group must be a group of this block's pattern.** Otherwise the run stops, so a typo can't go unnoticed. A
  block without a pattern, or a pattern without named groups, has the one group `value`. So `value:numeric` works
  there too.

## Notes

- **Which block's attributes count.** The referencing block's `same-as-mode` and `same-as-format` decide how to compare.
  On a target, or any block without `same-as` or `same-as-paths`, they stop the run, because they would do nothing
  there. Each block's `same-as-pattern` reads only that block. A whole file, a symbol or a list of paths has no block,
  so the referencing block's pattern reads it too. Only a block with a name can be a target, so `same-as-pattern` on a
  block without `same-as`, `same-as-paths` or `name` stops the run.
- **Violations:** a missing block, a missing or repeated key, a value that is not a number under `numeric`, a `single`
  side without exactly one value, a side with no values (such as an empty block, an empty root mapping, or a pattern
  that matches nothing), two patterns with different groups, a `same-as-paths` glob that matches no path, and a
  `same-as-symbols` side pointing at a root list, a list symbol, or a scalar symbol. Two empty sides do not count as
  equal.
- **Errors that stop the run:** an unknown `same-as-mode`, `same-as-format`, or `same-as-symbols`, any of them without
  `same-as` (or `same-as-paths` for mode/format), `same-as-pattern` on a block without `same-as`, `same-as-paths` or
  `name`, `same-as-symbols` with `same-as-paths`, in comment tags, with `target-pattern`, or with a named block target,
  a `same-as-format` entry for a group that the pattern doesn't have, an invalid regex or glob, a missing target file,
  and a symbol or `same-as-symbols` file without a grammar, without symbols, or with a syntax error.
- **Run it on the whole tree now and then.** `same-as` needs no diff, so a plain `blockwatch` run catches drift that
  `--only-changed` misses. See [CI integration](../ci.md).
- **A rename alone goes unnoticed in a diff.** Renaming a target file without changing it (a plain `git mv`) gives
  `--only-changed` nothing to check. A full run catches it, because the old path no longer exists.
- **A new path alone goes unnoticed in a diff.** Adding `services/payments/` doesn't touch the block that lists the
  services, so `--only-changed` doesn't check it. A full run catches it.
- **Targets are checked but not listed.** Under `--only-changed`, a target the diff did not touch is still compared, but
  it does not appear in the `--verbosity` report. See [Reports Under a Diff](../cli.md#reports-under-a-diff).

---

← [Validators](README.md) · [README](../../README.md)
