# Docs

Docs repeat what the code says: the flags, the features, the values an option takes and the props of a component.
Change the code, and the docs keep the old text. The build still passes, and readers see the error only when they
follow the docs.

| Example                                             | Bug                                                                  | Stacks   |
|-----------------------------------------------------|----------------------------------------------------------------------|----------|
| [CLI flags](#cli-flags)                             | `README.md` lacks the new `--proxy` flag, or shows an old default    | Go, Rust |
| [Screenshots](#screenshots)                         | The settings page changes, but its screenshot doesn't                | Any      |
| [Changelog entries](#changelog-entries)             | An API change lands without a line under `## Unreleased`             | Any      |
| [Feature flags](#feature-flags)                     | `README.md` lists a feature that `Cargo.toml` no longer has          | Rust     |
| [Option values](#option-values)                     | The docs list 3 of the 4 values that `--format` takes                | Rust     |
| [Component props](#component-props)                 | The props table lacks a new prop, or shows one under an old name     | Vue      |
| [Docs navigation](#docs-navigation)                 | `SUMMARY.md` doesn't list a new page, so the book doesn't include it | mdBook   |
| [Docs that describe code](#docs-that-describe-code) | A wire struct changes, but `docs/protocol.md` doesn't                | Rust     |

## CLI flags

A README often shows the `--help` output. A new flag or a new default changes the help, but not the README. This
example uses cobra.

**cmd/flags.go**:

```go
package cmd

import "github.com/spf13/cobra"

func addFlags(cmd *cobra.Command, o *options) {
    // <block name="flags" same-as-pattern='Var\(&[\w.]+, "(?P<value>[\w-]+)"'>
    // <block name="flag-defaults" same-as-pattern='IntVar\(&[\w.]+, "(?P<flag>[\w-]+)", (?P<default>\d+),'>
    cmd.Flags().IntVar(&o.Retries, "retries", 3, "number of retries")
    cmd.Flags().IntVar(&o.MaxDepth, "max-depth", 255, "maximum recursion depth")
    cmd.Flags().StringVar(&o.Proxy, "proxy", "", "HTTP proxy URL")
    // </block>
    // </block>
}
```

**README.md**:

````markdown
# scan

## Usage

<!-- <block same-as="cmd/flags.go:flags" same-as-pattern="^(?:-h, --help|(?:-\w, )?--(?P<value>[\w-]+))"> -->
<!-- <block same-as="cmd/flags.go:flag-defaults" same-as-pattern="--(?P<flag>[\w-]+) int .*\(default (?P<default>\d+)\)"> -->

```text
Usage:
  scan [flags]

Flags:
  -h, --help            help for scan
      --max-depth int   maximum recursion depth (default 32767)
      --retries int     number of retries (default 3)
```

<!-- </block> -->
<!-- </block> -->
````

Fails: `README.md` lacks `--proxy`, and it shows `32767` as the default for `--max-depth` instead of `255`.

- Two nested blocks wrap the same lines on both sides: one compares flag names, and the other compares `int` flag
  defaults.
- The `-h, --help` branch has no `value` group, so the rule skips `--help`. Cobra adds it without a flag call in code.
- The defaults rule expects a flag and its default on the same line, which is how `pflag` formats help text. The
  standard `flag` package puts the default on the next line.
- `cobra/doc` writes a page for each command, but it doesn't update a README. Use this rule when the README shows the
  help itself.

### A default in a Rust constant

A clap flag can take its default from a constant, and the docs show the same number.

**src/cli.rs**:

```rust
use clap::Parser;

// <block same-as="docs/cli.md:timeout-default" same-as-format="numeric" same-as-pattern="= (?P<value>[\d_]+);">
const DEFAULT_TIMEOUT_MS: u64 = 5_000;
// </block>

#[derive(Parser)]
pub struct Args {
    /// Request timeout in milliseconds.
    #[arg(long, default_value_t = DEFAULT_TIMEOUT_MS)]
    pub timeout_ms: u64,
}
```

**docs/cli.md**:

```markdown
# CLI

<!-- <block name="timeout-default" same-as-pattern="\(default: `(?P<value>\d+)`\)"> -->
- `--timeout-ms`: request timeout (default: `10000`)
<!-- </block> -->
```

Fails: `docs/cli.md` shows `10000`, but `DEFAULT_TIMEOUT_MS` is `5_000`.

- `same-as-format="numeric"` reads `10_000` and `10000` as the same number.

## Screenshots

The docs show screenshots of the app. Change a page, and its screenshot still shows the old one. Nothing can compare
an image with code, but a diff can require both to change together.

**src/SettingsPage.tsx**:

```tsx
export function SettingsPage() {
  return (
    // <block affects="docs/images/settings.png">
    <form>
      <h1>Settings</h1>
      <label>Theme <select name="theme" /></label>
      <label>Language <select name="language" /></label>
    </form>
    // </block>
  );
}
```

Fails when a diff adds the `Language` field but doesn't change `docs/images/settings.png`.

- `affects` runs only when given a diff (`git diff --patch | blockwatch --diff`).
- Any change to the image passes, so a new screenshot is enough.

## Changelog entries

A change to the public API needs a line in the changelog. A rule for every pull request is too broad: most changes
need no entry. A rule that points at the `Unreleased` section asks for one only when the API changes.

**api/openapi.yaml**:

```yaml
openapi: 3.1.0
info:
  title: Acme API
  version: 2.3.0
paths:
  /uploads:
    get:
      summary: List uploads
```

**CHANGELOG.md**:

```markdown
# Changelog

## Unreleased

## 2.3.0

- Added `GET /uploads`.
```

**blockwatch.toml**:

```toml
[[block]]
target = 'api/openapi.yaml#/paths'
affects = 'CHANGELOG.md#/Changelog/Unreleased'
```

Fails when a diff adds a path to `api/openapi.yaml` but nothing under `## Unreleased`. A new line under `## 2.3.0`
fails too, because the rule points at `Unreleased`.

- `affects` runs only when given a diff (`git diff --patch | blockwatch --diff`).
- `#/paths` limits the rule to the endpoints, so a change to `info` needs no entry.
- For a library, point `target` at the file that lists the public API, such as `src/lib.rs` or `src/index.ts`.

## Feature flags

A crate's README lists its Cargo features. Rename or remove a feature, and the README still tells users to enable it.
Their build then stops with "package `app` depends on `mycrate` with feature `yaml` but `mycrate` does not have that
feature".

**Cargo.toml**:

```toml
[package]
name = "mycrate"
version = "0.4.2"
edition = "2024"

[features]
default = ["json"]
# <block name="features" same-as-pattern="^(?P<value>[\w-]+) =">
json = ["dep:serde_json"]
tls = ["dep:rustls"]
metrics = ["dep:prometheus"]
# </block>

[dependencies]
prometheus = { version = "0.14", optional = true }
rustls = { version = "0.23", optional = true }
serde_json = { version = "1", optional = true }
```

**README.md**:

```markdown
# mycrate

## Features

<!-- <block same-as="Cargo.toml:features" same-as-pattern="^- `(?P<value>[\w-]+)`"> -->
- `json` (default): JSON output
- `tls`: HTTPS support
- `yaml`: YAML output
<!-- </block> -->
```

Fails: `README.md` lists `yaml`, which `Cargo.toml` doesn't have, and it lacks `metrics`.

- If the README lists only the main features, add `same-as-mode="subset"` to its block. It then fails only on a
  feature that `Cargo.toml` doesn't have.
- `default` stays outside the block, because nobody enables it by name. Put features that only tests use outside the
  block too.
- Not needed if `document-features` writes the list from comments in `Cargo.toml`.

## Option values

The docs list the values that an option takes. A new enum variant adds a value, but the list stays the same. This
example uses a clap `ValueEnum`.

**src/cli.rs**:

```rust
use clap::ValueEnum;

#[derive(Clone, Copy, ValueEnum)]
pub enum Format {
    // <block same-as="docs/output.md:formats" same-as-format="identifier" same-as-pattern="^(?P<value>[A-Z]\w*)">
    /// Plain text for people.
    Text,
    Json,
    Sarif,
    JunitXml,
    // </block>
}
```

**docs/output.md**:

```markdown
# Output

`--format` takes one of these values:

<!-- <block name="formats" same-as-pattern="^- `(?P<value>[\w-]+)`"> -->
- `text`: plain text for people (default)
- `json`: one JSON object for each finding
- `sarif`: for GitHub code scanning
<!-- </block> -->
```

Fails: `docs/output.md` lacks `junit-xml`.

- `same-as-format="identifier"` reads `JunitXml` and `junit-xml` as the same name.
- Put a variant that `--help` hides, with `#[value(skip)]` or `hide = true`, outside the block.
- In Go, wrap the `const` block and read each value with `= "(?P<value>[\w-]+)"`.

## Component props

A component library lists each prop in a table. A new prop or a rename changes the code, but not the table. Vue
templates write props in kebab-case, so the table does too.

**src/overlay/Overlay.ts**:

```ts
import { defineComponent, type PropType, type StyleValue } from "vue";

export const overlayProps = {
  // <block name="overlay-props" same-as-pattern="^(?P<value>\w+):">
  show: Boolean,
  zIndex: Number,
  duration: Number,
  className: String,
  customStyle: Object as PropType<StyleValue>,
  lockScroll: { type: Boolean, default: true },
  // </block>
};

export default defineComponent({
  name: "Overlay",
  props: overlayProps,
});
```

**src/overlay/README.md**:

```markdown
# Overlay

## Props

<!-- <block same-as="src/overlay/Overlay.ts:overlay-props" same-as-format="identifier" same-as-pattern="^\| (?P<value>[a-z][\w-]*) +\|"> -->
| Attribute    | Description                       | Type      | Default |
|--------------|-----------------------------------|-----------|---------|
| show         | Whether to show the overlay       | _boolean_ | `false` |
| z-index      | z-index of the overlay            | _number_  | `1`     |
| duration     | Animation duration, in seconds    | _number_  | `0.3`   |
| class-name   | Custom class name                 | _string_  | -       |
| custom-class | Custom style                      | _object_  | -       |
| lock-scroll  | Whether to lock background scroll | _boolean_ | `true`  |
<!-- </block> -->
```

Fails: the table lists `custom-class`, which isn't a prop, and it lacks `custom-style`.

- `same-as-format="identifier"` reads `customStyle` and `custom-style` as the same name.
- Keep each prop on one line. A multi-line `{ type, default }` object also matches `type` and `default` as prop names,
  because `same-as-pattern` trims each line. A TypeScript interface with `defineProps<OverlayProps>()` avoids that.
- The pattern starts with a lowercase letter, so it skips the header row.
- React libraries usually build this table from the props type, with Storybook's autodocs. Use the rule when you
  write the table by hand.

## Docs navigation

mdBook builds only the pages that `SUMMARY.md` lists. The book doesn't include a new page that `SUMMARY.md` doesn't
list, and the build says nothing.

**book/src/SUMMARY.md**:

```markdown
# Summary

<!-- <block same-as-paths="book/src/**/*.md" same-as-pattern="^book/src/SUMMARY\.md$|(?:^book/src/|\]\((?:\./)?)(?P<value>[^)#]+)\.md"> -->
[Introduction](README.md)

- [Installation](installation.md)
- [Configuration](config/README.md)
  - [Themes](config/themes.md)
- [FAQ](faq.md)
<!-- </block> -->
```

Suppose `book/src/config/layouts.md` also exists.

Fails: `SUMMARY.md` doesn't list `config/layouts`.

- The pattern reads `config/layouts` from both `book/src/config/layouts.md` and `(config/layouts.md)`. Its first
  branch has no `value` group, so the rule skips `SUMMARY.md` itself.
- A file that pages include with `{{#include}}` would fail too. Keep such files outside `book/src`.
- MkDocs checks this itself. Set `validation: nav: omitted_files: warn` in `mkdocs.yml`, and build with
  `mkdocs build --strict`.

## Docs that describe code

Some docs explain a type in words: a protocol, a file format, a state machine. Nothing ties them to the code, so they
become stale.

**src/protocol.rs**:

```rust
use serde::{Deserialize, Serialize};

// <block affects="docs/protocol.md#/Protocol/Event">
#[derive(Serialize, Deserialize)]
pub struct Event {
    pub id: u64,
    pub kind: String,
}
// </block>
```

**docs/protocol.md**:

```markdown
# Protocol

## Event

`Event` carries a numeric `id` and a `kind` string.
```

Fails when a diff changes `Event` but not the `## Event` section of `docs/protocol.md`.

- `affects` runs only when given a diff (`git diff --patch | blockwatch --diff`).
- A code comment such as "if you change this, update the diagram in `docs/`" asks for the same thing. Replace it with
  a block that has `affects`.

---

← [Examples](README.md) · [README](../../README.md)
