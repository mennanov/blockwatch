# Keep docs in sync with code

Catch documentation drift and doc rot in CI by linking README sections, CLI flags, enum tables, and screenshots to code.

| Example                                             | Catches                                                     |
|-----------------------------------------------------|-------------------------------------------------------------|
| [CLI flags](#cli-flags)                             | `README.md` is missing `--proxy` or has an old default      |
| [Screenshots](#screenshots)                         | Settings page changes without updating its screenshot       |
| [Changelog entries](#changelog-entries)             | OpenAPI paths change without an entry under `## Unreleased` |
| [Feature flags](#feature-flags)                     | `README.md` lists a feature removed from `Cargo.toml`       |
| [Option values](#option-values)                     | Docs list 3 of 4 `--format` enum values                     |
| [Component props](#component-props)                 | Props table is missing a prop or uses an old name           |
| [Docs navigation](#docs-navigation)                 | New mdBook page is missing from `SUMMARY.md`                |
| [Docs that describe code](#docs-that-describe-code) | Wire struct changes without updating `docs/protocol.md`     |

## CLI flags

Match cobra flag names and `int` defaults in `README.md` to code.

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

Fails: `README.md` is missing `--proxy` and shows `32767` for `--max-depth` instead of `255`.

- Two nested blocks check names and `int` defaults separately.
- `-h, --help` has no `value` group, so cobra's built-in `--help` is skipped.
- Assumes flag and default are on one line (`pflag` style; Go's stdlib `flag` puts defaults on the next line).

### A default in a Rust constant

Match a documented clap default to its Rust constant.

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

Fails: `docs/cli.md` says `10000`, `DEFAULT_TIMEOUT_MS` is `5_000`.

- `same-as-format="numeric"` treats `10_000` and `10000` as equal.

## Screenshots

Require `docs/images/settings.png` to change whenever the settings form changes.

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

Fails when a diff edits `<form>` without touching `docs/images/settings.png`.

- Needs `--diff` (`git diff --patch | blockwatch --diff`).
- Any change to the image file passes.

## Changelog entries

Require an entry under `## Unreleased` in `CHANGELOG.md` when OpenAPI endpoints change.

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

Fails when a diff edits `paths` in `api/openapi.yaml` without adding to `## Unreleased`.

- Needs `--diff` (`git diff --patch | blockwatch --diff`).
- `#/paths` ignores edits to `info` or other top-level keys.
- For a library, set `target` to your public entry point, such as `src/lib.rs` or `src/index.ts`.

## Feature flags

Match Cargo features in `README.md` to `Cargo.toml`.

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

Fails: `README.md` lists `yaml` (not in `Cargo.toml`) and is missing `metrics`.

- Add `same-as-mode="subset"` to `README.md` if it only lists main features.
- Keep `default` and test-only features outside the block.
- Not needed if `document-features` generates the list.

## Option values

Match documented `--format` values to a clap `ValueEnum`.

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

Fails: `docs/output.md` is missing `junit-xml`.

- `same-as-format="identifier"` matches `JunitXml` with `junit-xml`.
- Keep hidden variants (`#[value(skip)]`, `hide = true`) outside the block.
- In Go, wrap the `const` block with `same-as-pattern='= "(?P<value>[\w-]+)"'`.

## Component props

Match a hand-written Vue props table to component props.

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

Fails: the table lists `custom-class` instead of `custom-style`.

- `same-as-format="identifier"` matches `customStyle` with `custom-style`.
- Keep each prop on one line; a multi-line `{ type, default }` matches `type` and `default` too.
  `defineProps<OverlayProps>()` avoids this, with `^(?P<value>\w+)\??:` to read optional props like `show?: boolean`.
- Pattern starts with `[a-z]` to skip the table header.
- Not needed if Storybook autodocs generates the table.

## Docs navigation

Check that `SUMMARY.md` lists every Markdown page under `book/src/`.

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

With `book/src/config/layouts.md` on disk: fails because `SUMMARY.md` is missing `config/layouts`.

- `^book/src/SUMMARY\.md$` has no `value` group, so `SUMMARY.md` itself is skipped.
- Keep `{{#include}}` snippets outside `book/src/`.
- For MkDocs, use `validation: nav: omitted_files: warn` with `mkdocs build --strict`.

## Docs that describe code

Require `## Event` in `docs/protocol.md` to change when `Event` changes.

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

Fails when a diff changes `Event` without editing `## Event` in `docs/protocol.md`.

- Needs `--diff` (`git diff --patch | blockwatch --diff`).

---

← [Examples](README.md) · [README](../../README.md)
