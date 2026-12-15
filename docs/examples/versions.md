# Versions and dependencies

A version often sits in several files: the manifest, the Dockerfile, CI and the README. A bump changes one of them,
and the others keep the old version. You learn about it when `docker build` fails, or when someone follows an old
README.

| Example                                                     | Bug                                                                           | Stacks            |
|-------------------------------------------------------------|-------------------------------------------------------------------------------|-------------------|
| [Language version](#language-version)                       | `go.mod` moves to Go 1.27, but the Dockerfile still builds with 1.26          | Go, Rust, Node.js |
| [Packages released together](#packages-released-together)   | `k8s.io/apimachinery` is on v0.35.0, while `k8s.io/api` is on v0.34.1         | Go, Node.js       |
| [Supported versions](#supported-versions)                   | `SECURITY.md` marks only 5.x as supported after 6.0 ships                     | Node.js, Rust     |
| [Oldest supported version](#oldest-supported-version)       | `Cargo.toml` promises Rust 1.85, but CI tests only 1.88                       | Rust, Go          |
| [Tool versions](#tool-versions)                             | `make lint` runs golangci-lint v1, while CI runs v2                           | Go                |
| [Your own version](#your-own-version)                       | `README.md` says `mycrate = "0.3"` after 0.4 ships                            | Rust              |
| [Forks that break go install](#forks-that-break-go-install) | A `replace` directive in `go.mod` breaks the `go install` line in `README.md` | Go                |

## Language version

The manifest says which version of the language builds the code. The Dockerfile, the linter config and the docs copy
it. The rules compare only the major and minor numbers, so `1.27.3` matches `1.27`.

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

Fails: the Dockerfile, `.golangci.yml` and `README.md` say `1.26`, while `go.mod` requires `1.27`. The official
`golang` image sets `GOTOOLCHAIN=local`, so `go build` fails inside Docker instead of downloading Go 1.27.

- The same pattern reads `go.mod` and takes `1.27` from `1.27.3`.
- Wrap the same note in `CONTRIBUTING.md` and `AGENTS.md`. Coding agents read `AGENTS.md` to learn how to build your code.
- If the image tag has a second version, like `golang:1.26-alpine3.22`, use
  `same-as-pattern="(?:^|golang:)(?P<value>\d+\.\d+)"` so that it skips `3.22`.
- Or delete `go` from `.golangci.yml`. golangci-lint then reads the version from `go.mod`.
- A `.go-version` file can't hold comments. Add a `[[block]]` to `blockwatch.toml` with `target = '.go-version'` and
  the same `same-as` settings.
- CI needs no rule if `actions/setup-go` uses `go-version-file: go.mod`.

### Every go.mod in a repository

A repository with several Go modules can keep all of them on the root's Go version.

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

Fails: `providers/vault/go.mod` is on `go 1.23.0`, while the root `go.mod` is on `1.24.4`.

- One glob checks every `go.mod` in the repository, so a new module needs no comment.
- Add `ignore = ['**/testdata/**']` at the top of `blockwatch.toml` to skip test fixtures.
- To keep the `toolchain` line equal too, add a second entry with `target = '**/go.mod#/toolchain'`.
- Skip this rule if your modules use different Go versions on purpose.

### Rust toolchain

`rust-toolchain.toml` pins the Rust that builds and tests the code. The Dockerfile copies that version.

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

Fails: the image has Rust 1.86, while `rust-toolchain.toml` pins 1.95.0. `COPY . .` also copies
`rust-toolchain.toml`. So rustup downloads Rust 1.95.0 in every build that misses the cache, and nothing uses the
image's own Rust. A Dockerfile that doesn't copy `rust-toolchain.toml` builds with 1.86, so the release uses a different
Rust than the one CI tests.

- If the image tag has a second version, like `rust:1.95-alpine3.22`, use
  `same-as-pattern="(?:^|rust:)(?P<value>\d+\.\d+)"` so that it skips `3.22`.
- CI needs no rule if it doesn't pick a version itself: rustup reads `rust-toolchain.toml` in the checkout.
- The Dockerfile should build with the Rust you test with, which is often newer than the MSRV. For the MSRV, see
  [Oldest supported version](#oldest-supported-version).

### Node.js version

`.nvmrc` holds the Node.js version for development, and CI reads it too. The Dockerfile copies it.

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

Fails: the Dockerfile builds with Node.js 20, while `.nvmrc` says 22. Production runs a Node.js that CI never tested.

- The rule compares the major version only, so `.nvmrc` can hold `22`, `v22` or `22.11.0`.
- If `engines` in `package.json` asks for a newer Node.js than the image has, `engine-strict=true` in `.npmrc` makes
  `npm ci` fail. The rule also catches an image that is newer than `.nvmrc`, which `engines` allows.
- CI needs no rule if `actions/setup-node` uses `node-version-file: .nvmrc`.

## Packages released together

Some packages ship as a set, and their versions must stay together. A routine update moves one of them, and the rest
keep the old version.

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

Fails: `k8s.io/apimachinery` is on `v0.35.0`, while `k8s.io/api` is on `v0.34.1`.

- These rules go in `blockwatch.toml`. `go mod tidy` sorts the `require` lines with their comments, which can move a
  start tag below its end tag.
- Add an entry for each other `k8s.io` module you import, such as `k8s.io/apiextensions-apiserver`.
- A Dependabot group for `k8s.io/*` keeps routine updates together. This rule catches a stray `go get`.

### React types

`@types/react` must have the same major version as `react`. Otherwise TypeScript checks your code against the types of
another React, and accepts calls that your React doesn't have.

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

Fails: `@types/react` is 19, while `react` is 18. Code that calls `use` type-checks, then fails in the browser, because
React 18 has no `use`.

- A `same-as` that starts with `#` points into the same file.
- The pattern compares the major version only, so `^18.3.0` matches `^18.3.1`.
- Renovate's `group:react` preset updates `react` and its types in one pull request. The rule also catches a change
  made by hand.

### Same version in every package

In a monorepo, every app that depends on React can use the root's version.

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

Fails: `apps/admin` uses React 19.0.0, while the root uses 19.1.0.

- `target-if` skips packages that don't depend on React.
- Not needed with pnpm catalogs, or if `syncpack` or `sherif` already checks your versions.

## Supported versions

`SECURITY.md` tells people which versions still get security fixes. After a major release, the table often still
marks only the old major as supported. Users of the new version read that it gets no fixes. Someone who finds a bug
in it doesn't know whether to report it.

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

Fails: `SECURITY.md` doesn't mark 6.x as supported, but the current version is 6.1.2.

- The pattern of the named block reads only the rows marked `:white_check_mark:`.
- `same-as-mode = 'subset'` lets the table support older versions too.
- To compare major and minor versions, such as a table with `5.1.x`, read `(?P<value>\d+\.\d+)` on both sides.
- For a crate, use `target = 'Cargo.toml#/package/version'`.

## Oldest supported version

A library promises to build on an old compiler. Rust calls this the MSRV and keeps it in `rust-version` in
`Cargo.toml`. The README repeats it, and a CI job builds the code with it.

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

Fails: the CI job builds with Rust 1.88 and `README.md` says 1.82, while `rust-version` is 1.85. The job passes even
when the code needs 1.88, so users on 1.85 get the build errors that CI never saw.

- Wrap an MSRV badge, such as `rustc-1.85+` on shields.io, in its own block with the same attributes.
  `same-as-mode="single"` allows exactly one version in each block.
- In a workspace, point at `Cargo.toml#/workspace/package/rust-version`.
- A job older than `rust-version` fails on its own: Cargo stops with "rustc 1.82.0 is not supported by the following
  package".
- Not needed for a CI job that reads the MSRV from `Cargo.toml`, such as `cargo hack check --rust-version`.

### Go test matrix

A Go library's CI matrix should test the oldest version it supports: the `go` line in `go.mod`.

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

Fails: the first job installs Go 1.25, while `go.mod` requires 1.27. Go then downloads 1.27 on its own, so the job
tests 1.27 a second time and 1.25 never runs.

- Wrap only the oldest version in the matrix.

## Tool versions

CI pins a linter or code generator to a version, and so do the Makefile, the pre-commit config and the contributor
docs. A bump in one place leaves the others on the old version.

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
	go run github.com/golangci/golangci-lint/cmd/golangci-lint@$(GOLANGCI_LINT_VERSION) run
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

Fails: the `Makefile` runs `v1.64.8` and `CONTRIBUTING.md` installs `v2.1.6`, while CI runs `v2.4.0`.

- A pattern without a `value` group compares the whole match.
- Wrap the install command in `AGENTS.md` and `.github/copilot-instructions.md` the same way.
- To compare only the major and minor versions, such as `v2.4` in CI against `v2.4.0` locally, change every block to
  `same-as-pattern="v\d+\.\d+"`.

## Your own version

A crate's README shows how to add it to `Cargo.toml`. After a release, the snippet still shows the old version, and
people copy it.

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

Fails: `README.md` shows 0.3, while `Cargo.toml` is on 0.4.2.

- For a 1.x crate whose README shows `"1"`, compare the major version only with `^(?:mycrate = ")?(?P<value>\d+)`.
- For a crate with `version.workspace = true`, point at `Cargo.toml#/workspace/package/version` in the workspace root.
- Replaces the README check of the `version-sync` crate.

## Forks that break go install

`go install module@version` refuses a module whose `go.mod` has a `replace` or `exclude` directive. A `replace` that
points at a fork keeps local builds green, but the install command in `README.md` stops working.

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

Fails: `go.mod` has a `replace` directive, so `go install github.com/acme/tool@latest` fails with "The go.mod file for
the module providing named packages contains one or more replace directives".

- This rule goes in `blockwatch.toml`. `go mod edit -replace` adds the line at the end of `go.mod`, below any end tag.
- Matching `=>` also catches the lines inside a `replace (...)` block.
- Not needed for a module that nobody installs with `go install`, such as a service shipped as a container image.
- Not needed if golangci-lint runs with `gomoddirectives` enabled. It reports every `replace` by default.

---

← [Examples](README.md) · [README](../../README.md)
