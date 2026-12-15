# Versions and dependencies

| Example                                                     | Catches                                                       | Stacks            |
|-------------------------------------------------------------|---------------------------------------------------------------|-------------------|
| [Language version](#language-version)                       | `go.mod` is Go 1.27, Dockerfile still builds with 1.26        | Go, Rust, Node.js |
| [Packages released together](#packages-released-together)   | `k8s.io/apimachinery` is v0.35.0, `k8s.io/api` is v0.34.1     | Go, Node.js       |
| [Supported versions](#supported-versions)                   | `SECURITY.md` only marks 5.x supported after 6.0 ships        | Node.js, Rust     |
| [Oldest supported version](#oldest-supported-version)       | `Cargo.toml` sets MSRV 1.85, CI only tests 1.88               | Rust, Go          |
| [Tool versions](#tool-versions)                             | `Makefile` runs golangci-lint v1, CI runs v2                  | Go                |
| [Your own version](#your-own-version)                       | `README.md` shows `mycrate = "0.3"` after 0.4 ships           | Rust              |
| [Forks that break go install](#forks-that-break-go-install) | `replace` or `exclude` in `go.mod` breaks `go install`        | Go                |

## Language version

Match Go major.minor across `go.mod`, `Dockerfile`, `.golangci.yml`, and `README.md`.

**go.mod**:

```go-mod
module github.com/acme/app

go 1.27.3
```

**Dockerfile**:

```dockerfile
# <block same-as="go.mod#/go" same-as-mode="single" same-as-pattern="(?P<value>\d+\.\d+)">
FROM golang:1.26-alpine AS builder
# </block>
WORKDIR /src
COPY . .
RUN go build -o /app ./cmd/app
```

**.golangci.yml**:

```yaml
version: "2"
run:
  # <block same-as="go.mod#/go" same-as-mode="single" same-as-pattern="(?P<value>\d+\.\d+)">
  go: "1.26"
  # </block>
```

**README.md**:

```markdown
# app

<!-- <block same-as="go.mod#/go" same-as-mode="single" same-as-pattern="(?P<value>\d+\.\d+)"> -->
Building from source requires Go 1.26 or later.
<!-- </block> -->
```

Fails: `Dockerfile`, `.golangci.yml`, and `README.md` say `1.26`, `go.mod` is `1.27` (`golang` images set
`GOTOOLCHAIN=local`, so `docker build` fails).

- Pattern extracts `1.27` from `1.27.3` in `go.mod`.
- If an image tag has a second version (e.g. `golang:1.26-alpine3.22`), use
  `same-as-pattern="(?:^|golang:)(?P<value>\d+\.\d+)"`.
- Or delete `go:` from `.golangci.yml` so golangci-lint reads `go.mod` directly.
- For `.go-version` (no comments allowed), add a `[[block]]` in `blockwatch.toml` with `target = '.go-version'`.
- Not needed for CI if `actions/setup-go` uses `go-version-file: go.mod`.

### Every go.mod in a repository

Match every `go.mod` to the root `go.mod` version.

**go.mod**:

```go-mod
module github.com/acme/conf

go 1.24.4
```

**providers/vault/go.mod**:

```go-mod
module github.com/acme/conf/providers/vault

go 1.23.0
```

**blockwatch.toml**:

```toml
[[block]]
target = '**/go.mod#/go'
same-as = 'go.mod#/go'
```

Fails: `providers/vault/go.mod` is `1.23.0`, root `go.mod` is `1.24.4`.

- Add `ignore = ['**/testdata/**']` in `blockwatch.toml` to skip test fixtures.
- Add a second block with `target = '**/go.mod#/toolchain'` to sync `toolchain` lines too.

### Rust toolchain

Match the Dockerfile Rust version to `rust-toolchain.toml`.

**rust-toolchain.toml**:

```toml
[toolchain]
channel = "1.95.0"
components = ["clippy", "rustfmt"]
```

**Dockerfile**:

```dockerfile
# <block same-as="rust-toolchain.toml#/toolchain/channel" same-as-mode="single" same-as-pattern="(?P<value>\d+\.\d+)">
FROM rust:1.86-slim-bookworm AS builder
# </block>
WORKDIR /src
COPY . .
RUN cargo build --release --locked
```

Fails: Dockerfile uses `1.86`, `rust-toolchain.toml` pins `1.95.0`.

- If the image tag has a second version (e.g. `rust:1.95-alpine3.22`), use
  `same-as-pattern="(?:^|rust:)(?P<value>\d+\.\d+)"`.
- CI needs no rule if rustup reads `rust-toolchain.toml` from the checkout.
- For MSRV checks, see [Oldest supported version](#oldest-supported-version).

### Node.js version

Match the Dockerfile Node.js major version to `.nvmrc`.

**.nvmrc**:

```text
22
```

**Dockerfile**:

```dockerfile
# <block same-as=".nvmrc" same-as-mode="single" same-as-pattern="(?:^|node:)v?(?P<value>\d+)">
FROM node:20-alpine AS builder
# </block>
WORKDIR /app
COPY . .
RUN npm ci && npm run build
```

Fails: Dockerfile uses Node.js 20, `.nvmrc` is 22.

- Compares major version only (`22`, `v22`, and `22.11.0` all match).
- Unlike `engine-strict=true` + `engines`, this also catches a Dockerfile image newer than `.nvmrc`.
- Not needed for CI if `actions/setup-node` uses `node-version-file: .nvmrc`.

## Packages released together

Keep `k8s.io/*` module versions equal in `go.mod`.

**go.mod**:

```go-mod
module github.com/acme/operator

go 1.27.3

require (
    k8s.io/api v0.34.1
    k8s.io/apimachinery v0.35.0
    k8s.io/client-go v0.34.1
    sigs.k8s.io/controller-runtime v0.22.3
)
```

**blockwatch.toml**:

```toml
[[block]]
target = 'go.mod#/require/k8s.io~1apimachinery'
same-as = 'go.mod#/require/k8s.io~1api'

[[block]]
target = 'go.mod#/require/k8s.io~1client-go'
same-as = 'go.mod#/require/k8s.io~1api'
```

Fails: `k8s.io/apimachinery` is `v0.35.0`, `k8s.io/api` is `v0.34.1`.

- Put these rules in `blockwatch.toml`: `go mod tidy` reorders `require` lines and can break inline block tags.
- Add one `[[block]]` per additional `k8s.io/*` dependency.
- Pairs with Dependabot groups to catch manual `go get` edits.

### React types

Match `@types/react` and `@types/react-dom` major versions to `react` and `react-dom`.

**package.json**:

```json
{
  "dependencies": {
    "react": "^18.3.1",
    "react-dom": "^18.3.1"
  },
  "devDependencies": {
    "@types/react": "^19.1.0",
    "@types/react-dom": "^18.3.0"
  }
}
```

**blockwatch.toml**:

```toml
[[block]]
target = 'package.json#/devDependencies/@types~1react'
same-as = '#/dependencies/react'
same-as-pattern = '^\D*(?P<value>\d+)'

[[block]]
target = 'package.json#/devDependencies/@types~1react-dom'
same-as = '#/dependencies/react-dom'
same-as-pattern = '^\D*(?P<value>\d+)'
```

Fails: `@types/react` is `19`, `react` is `18`.

- `same-as` starting with `#` targets the same file.
- Compares major version only (`^18.3.0` matches `^18.3.1`).
- Pairs with Renovate's `group:react` to catch manual edits.

### Same version in every package

Keep `react` at the root `package.json` version across workspace packages.

**package.json**:

```json
{
  "dependencies": {
    "react": "19.1.0"
  }
}
```

**apps/admin/package.json**:

```json
{
  "dependencies": {
    "react": "19.0.0"
  }
}
```

**blockwatch.toml**:

```toml
[[block]]
target = '{apps,packages}/*/package.json#/dependencies/react'
target-if = { symbols = ['#/dependencies/react'] }
same-as = 'package.json#/dependencies/react'
```

Fails: `apps/admin` uses `19.0.0`, root uses `19.1.0`.

- `target-if` skips packages that don't depend on `react`.
- Not needed with pnpm catalogs, `syncpack`, or `sherif`.

## Supported versions

Check that `SECURITY.md` marks the current major version in `package.json` as supported.

**package.json**:

```json
{
  "name": "app",
  "version": "6.1.2"
}
```

**SECURITY.md**:

```markdown
# Security Policy

## Supported versions

<!-- <block name="supported" same-as-pattern="^\| (?P<value>\d+)\.\S* +\| :white_check_mark:"> -->
| Version | Supported          |
|---------|--------------------|
| 5.x     | :white_check_mark: |
| 4.x     | :x:                |
<!-- </block> -->
```

**blockwatch.toml**:

```toml
[[block]]
target = 'package.json#/version'
same-as = 'SECURITY.md:supported'
same-as-mode = 'subset'
same-as-pattern = '^(?P<value>\d+)\.'
```

Fails: `SECURITY.md` doesn't mark `6.x` as supported while `package.json` is `6.1.2`.

- Named block pattern matches only `:white_check_mark:` rows.
- `same-as-mode = 'subset'` allows older supported versions in the table.
- For `major.minor` tables (e.g. `5.1.x`), use `(?P<value>\d+\.\d+)` on both sides.
- For Rust crates, use `target = 'Cargo.toml#/package/version'`.

## Oldest supported version

Match CI's MSRV job and `README.md` to `Cargo.toml#/package/rust-version`.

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
      - uses: dtolnay/rust-toolchain@1.88
      # </block>
      - run: cargo check --all-features
```

**README.md**:

```markdown
<!-- <block same-as="Cargo.toml#/package/rust-version" same-as-mode="single" same-as-pattern="(?P<value>\d+\.\d+)"> -->
The minimum supported Rust version is 1.82.
<!-- </block> -->
```

Fails: CI uses `1.88` and `README.md` says `1.82`, `Cargo.toml` is `1.85`.

- Wrap an MSRV badge (e.g. shields.io `rustc-1.85+`) in its own block with the same attributes (`same-as-mode="single"`
  expects one version per block).
- In a workspace, target `Cargo.toml#/workspace/package/rust-version`.
- Not needed for CI if you use `cargo hack check --rust-version`.

### Go test matrix

Match the oldest Go version in CI's test matrix to `go.mod#/go`.

**go.mod**:

```go-mod
module github.com/acme/lib

go 1.27.3
```

**.github/workflows/test.yml**:

```yaml
jobs:
  test:
    strategy:
      matrix:
        go:
          # <block same-as="go.mod#/go" same-as-mode="single" same-as-pattern="(?P<value>\d+\.\d+)">
          - "1.25"
          # </block>
          - "1.26"
          - "1.27"
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v5
      - uses: actions/setup-go@v6
        with:
          go-version: ${{ matrix.go }}
      - run: go test ./...
```

Fails: matrix starts at `1.25`, `go.mod` requires `1.27`.

- Wrap only the oldest version in the matrix.

## Tool versions

Match `golangci-lint` version across CI, `Makefile`, `.pre-commit-config.yaml`, and `CONTRIBUTING.md`.

**.github/workflows/lint.yml**:

```yaml
jobs:
  lint:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v5
      - uses: actions/setup-go@v6
        with:
          go-version-file: go.mod
      - uses: golangci/golangci-lint-action@v8
        with:
          # <block name="golangci-lint" same-as-pattern="v\d+\.\d+\.\d+">
          version: v2.4.0
          # </block>
```

**Makefile**:

```make
# <block same-as=".github/workflows/lint.yml:golangci-lint" same-as-pattern="v\d+\.\d+\.\d+">
GOLANGCI_LINT_VERSION ?= v1.64.8
# </block>

lint:
	curl -sSfL https://golangci-lint.run/install.sh | sh -s -- -b bin $(GOLANGCI_LINT_VERSION)
	bin/golangci-lint run
```

**.pre-commit-config.yaml**:

```yaml
repos:
  - repo: https://github.com/golangci/golangci-lint
    # <block same-as=".github/workflows/lint.yml:golangci-lint" same-as-pattern="v\d+\.\d+\.\d+">
    rev: v2.4.0
    # </block>
    hooks:
      - id: golangci-lint
```

**CONTRIBUTING.md**:

```markdown
# Contributing

Install golangci-lint:

<!-- <block same-as=".github/workflows/lint.yml:golangci-lint" same-as-pattern="v\d+\.\d+\.\d+"> -->
    curl -sSfL https://golangci-lint.run/install.sh | sh -s -- -b $(go env GOPATH)/bin v2.1.6
<!-- </block> -->
```

Fails: `Makefile` uses `v1.64.8` and `CONTRIBUTING.md` uses `v2.1.6`, CI uses `v2.4.0`.

- Without a `value` capture group, the whole match is compared.
- For `major.minor` matching (e.g. `v2.4` vs `v2.4.0`), use `same-as-pattern="v\d+\.\d+"`.

## Your own version

Match the `Cargo.toml` snippet in `README.md` to `Cargo.toml#/package/version`.

**Cargo.toml**:

```toml
[package]
name = "mycrate"
version = "0.4.2"
rust-version = "1.85"
```

**README.md**:

````markdown
<!-- <block same-as="Cargo.toml#/package/version" same-as-mode="single" same-as-pattern='^(?:mycrate = ")?(?P<value>\d+\.\d+)'> -->
```toml
[dependencies]
mycrate = "0.3"
```
<!-- </block> -->
````

Fails: `README.md` shows `0.3`, `Cargo.toml` is `0.4.2`.

- For a `1.x` crate showing `"1"`, use `^(?:mycrate = ")?(?P<value>\d+)`.
- For `version.workspace = true`, target `Cargo.toml#/workspace/package/version`.
- Replaces the `version-sync` crate's README check.

## Forks that break go install

Forbid `replace` and `exclude` directives in `go.mod` (they break `go install module@version`).

**go.mod**:

```go-mod
module github.com/acme/tool

go 1.27.3

require github.com/miekg/dns v1.1.68

replace github.com/miekg/dns => github.com/acme/dns v1.1.69-0.20261201120000-0f78013a0ade
```

**README.md**:

```markdown
# tool

Install:

    go install github.com/acme/tool@latest
```

**blockwatch.toml**:

```toml
[[block]]
target = 'go.mod'
line-pattern-forbidden = '^(?:replace|exclude)\b|=>'
```

Fails: `go.mod` has a `replace` directive.

- Put this rule in `blockwatch.toml`: `go mod edit -replace` appends at the end of `go.mod`, below any inline end tag.
- Matching `=>` also catches lines inside `replace (...)` blocks.
- Not needed if golangci-lint's `gomoddirectives` linter is enabled with `exclude-forbidden: true` (by default it
  allows `exclude`).

---

← [Examples](README.md) · [README](../../README.md)
