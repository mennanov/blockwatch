# Rust

| Recipe                                                            | Bug                                                                       |
|-------------------------------------------------------------------|---------------------------------------------------------------------------|
| [MSRV](#msrv)                                                     | `Cargo.toml` bumps the MSRV, but CI and `README.md` keep the old one      |
| [Version in README](#version-in-readme)                           | `README.md` says `mycrate = "0.3"` after 0.4 ships                        |
| [Feature flags](#feature-flags)                                   | A Cargo feature is missing from `README.md` or a facade crate             |
| [Default constants and docs](#default-constants-and-docs)         | `DEFAULT_TIMEOUT_MS` changes in code, but `docs/cli.md` keeps the old one |
| [Enums and docs](#enums-and-docs)                                 | A new enum variant is missing from the `README.md` list                   |
| [Wire structs and protocol docs](#wire-structs-and-protocol-docs) | A serialized wire struct changes without updating `docs/protocol.md`      |

## MSRV

`Cargo.toml`, the CI MSRV job and `README.md` show the same minimum Rust version.

**Cargo.toml**:

```toml
[package]
name = "mycrate"
version = "0.4.2"
rust-version = "1.85"
```

**.github/workflows/ci.yml**:

```yaml
jobs:
  msrv:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v5
      # <block same-as="Cargo.toml#/package/rust-version" same-as-mode="single" same-as-pattern="(?P<value>\d+\.\d+)">
      - uses: dtolnay/rust-toolchain@1.82
      # </block>
      - run: cargo check --all-features
```

**README.md**:

```markdown
<!-- <block same-as="Cargo.toml#/package/rust-version" same-as-mode="single" same-as-pattern="(?P<value>\d+\.\d+)"> -->
The minimum supported Rust version is 1.85.
<!-- </block> -->
```

Fails: the CI job installs Rust 1.82, but `rust-version` is 1.85.

- If `rust-toolchain.toml` pins the MSRV, wrap its `channel` line the same way.
- For a workspace, point at `Cargo.toml#/workspace/package/rust-version`.
- Not needed for a CI job that reads the MSRV from `Cargo.toml`, such as `cargo hack --rust-version`.

## Version in README

The install snippet in `README.md` shows the current version.

**README.md**:

````markdown
<!-- <block same-as="Cargo.toml#/package/version" same-as-mode="single" same-as-pattern='^(?:mycrate = ")?(?P<value>\d+\.\d+)'> -->
```toml
[dependencies]
mycrate = "0.3"
```
<!-- </block> -->
````

Fails: `README.md` shows 0.3, but `Cargo.toml` is 0.4.2.

- `Cargo.toml` is the one from [MSRV](#msrv).
- For a 1.x crate whose README shows `"1"`, compare the major version only: `(?P<value>\d+)`.
- Replaces the README check of the `version-sync` crate.

## Feature flags

### Features and README

Every feature in `Cargo.toml` (except `default`) is listed in `README.md`.

**Cargo.toml**:

```toml
[features]
default = ["json"]
json = ["dep:serde_json"]
tls = ["dep:rustls"]
metrics = ["dep:prometheus"]
```

**README.md**:

```markdown
# myapp

## Feature flags

- `json` — JSON output
- `tls` — TLS support
```

**blockwatch.toml**:

```toml
[[block]]
target = 'Cargo.toml#/features'
same-as = 'README.md:feature-flags'
same-as-pattern = '^default =|^(?P<value>[\w-]+) ='

[[block]]
target = 'README.md#/myapp/Feature flags'
name = 'feature-flags'
same-as-pattern = '^- `(?P<value>[\w-]+)`'
```

Fails: `README.md` doesn't list `metrics`.

- Not needed if the `document-features` crate writes the list.

### Facade and core crates

In a workspace where a facade crate re-exports a core crate's features, both `[features]` tables keep the same keys.

**crates/my-crate-core/Cargo.toml**:

```toml
[features]
default = ["json"]
json = ["dep:serde_json"]
tls = ["dep:rustls"]
```

**crates/my-crate/Cargo.toml**:

```toml
[features]
default = ["json"]
json = ["my-crate-core/json"]
```

**blockwatch.toml**:

```toml
[[block]]
target = 'crates/my-crate/Cargo.toml#/features'
same-as = 'crates/my-crate-core/Cargo.toml#/features'
same-as-symbols = 'paths'
```

Fails: `my-crate` lacks the `tls` feature.

- If the facade crate adds extra features of its own, flip `target` and `same-as` and add `same-as-mode = 'subset'`.

## Default constants and docs

The documented default matches the constant in code. `numeric` format treats `10_000` and `10000` as equal.

**src/config.rs**:

```rust
pub const DEFAULT_TIMEOUT_MS: u64 = 10_000;
```

**docs/cli.md**:

```markdown
- `--timeout-ms` — request timeout (default: `10000`)
```

**blockwatch.toml**:

```toml
[[block]]
target = 'docs/cli.md'
target-pattern = '`--timeout-ms`.*\(default: `(?P<value>\d+)`\)'
same-as = 'src/config.rs#/DEFAULT_TIMEOUT_MS'
same-as-mode = 'single'
same-as-format = 'numeric'
```

Fails when `DEFAULT_TIMEOUT_MS` changes but `docs/cli.md` keeps `10000`.

## Enums and docs

Every variant of a CLI enum is in the `README.md` list. `identifier` format matches `PascalCase` against `kebab-case`
and `snake_case`.

**src/cli.rs**:

```rust
pub enum OutputFormat {
    Json,
    Sarif,
    Text,
}
```

**README.md**:

```markdown
# myapp

## Output formats

- `json` — machine-readable
- `sarif` — static analysis
- `text` — human-readable
```

**blockwatch.toml**:

```toml
[[block]]
target = 'src/cli.rs#/OutputFormat'
same-as = 'README.md:output-formats'
same-as-format = 'identifier'
same-as-pattern = '^(?P<value>[A-Z]\w*)'

[[block]]
target = 'README.md#/myapp/Output formats'
name = 'output-formats'
same-as-pattern = '^- `(?P<value>[a-z-]+)`'
```

Fails when `OutputFormat` gets a variant that the `README.md` list lacks.

## Wire structs and protocol docs

Changing a serialized wire struct requires updating its section in `docs/protocol.md` in the same diff.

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

---

← [Recipes](README.md) · [README](../../README.md)
