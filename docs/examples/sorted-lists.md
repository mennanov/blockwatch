# Sorted and unique lists

Some lists must stay in order and hold each entry once: linters, plugins, packages to install. Others must name every
folder of a kind: the modules of a Go workspace, the packages that `tsc -b` checks. A new entry lands at the end of the
list, twice, or not at all. Nothing fails, so the list drifts.

| Example                                                       | Bug                                                                            | Stacks         |
|---------------------------------------------------------------|--------------------------------------------------------------------------------|----------------|
| [Linters](#linters)                                           | A new linter lands out of order or twice in `.golangci.yml`                    | Go             |
| [Registries](#registries)                                     | A new plugin lands out of order in a list that should stay sorted              | Go             |
| [Packages in a Dockerfile](#packages-in-a-dockerfile)         | The Dockerfile installs `curl` twice, in a list that Docker's docs say to sort | Docker         |
| [Lists that name every folder](#lists-that-name-every-folder) | A new module is missing from `go.work`, so `go test` skips it                  | Go, TypeScript |

## Linters

Keep the `enable` list in `.golangci.yml` sorted and free of repeats.

**.golangci.yml**:

```yaml
version: "2"
linters:
  enable:
    # <block keep-sorted keep-unique>
    - errcheck
    - gocritic
    - govet
    - misspell
    - gosec
    - staticcheck
    # </block>
```

Fails: `gosec` comes after `misspell`.

- `keep-unique` catches a linter listed twice.
- Use the same block on `disable` and on nested lists under `settings`, such as `gocritic`'s `enabled-checks`.

## Registries

Keep a central plugin registry sorted by package name. When two pull requests each add a plugin, they edit different
lines instead of colliding at the end of the slice.

**plugins/all/all.go**:

```go
package all

import (
    "github.com/acme/proxy/plugin"
    "github.com/acme/proxy/plugins/auth"
    "github.com/acme/proxy/plugins/cache"
    "github.com/acme/proxy/plugins/gzip"
    "github.com/acme/proxy/plugins/ratelimit"
)

// Plugins returns the built-in plugins.
func Plugins() []plugin.Plugin {
    return []plugin.Plugin{
        // <block keep-sorted keep-sorted-pattern="^&?(?P<value>\w+)\.">
        &cache.Plugin{},
        gzip.New(),
        &auth.Plugin{},
        ratelimit.New(),
        // </block>
    }
}
```

Fails: `auth` comes after `gzip`.

- The pattern reads the package name, so `&cache.Plugin{}` and `cache.New()` both sort under `cache`.
- For a map keyed by constants, such as feature gates or `types.KindUser: userHandler(),`, `keep-sorted` works
  without a pattern.
- `gofmt` sorts the `import` block, but it doesn't sort the slice.
- A comment such as "keep this list sorted" asks for the same thing, but nothing checks it. Replace it with the block.

## Packages in a Dockerfile

Docker's docs say to sort multi-line arguments, such as the packages that `apt-get install` gets. In a sorted list,
a package listed twice sits next to its copy, and a diff that adds a package is easy to review. Nothing checks the
order.

**Dockerfile**:

```dockerfile
FROM debian:bookworm-slim

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        # <block keep-sorted keep-unique>
        ca-certificates \
        curl \
        git \
        build-essential \
        curl \
        # </block>
    && rm -rf /var/lib/apt/lists/*
```

Fails: `build-essential` comes after `git`, and `curl` is there twice.

- Docker removes comment lines from a `RUN` before the shell runs it, so the tags don't change the command.
- The block compares whole lines. Each one ends with the same backslash, so the lines sort by package name. Keep the
  line that ends the list, such as `&& rm -rf`, outside the block.
- The rule works the same way for `apk add` and `dnf install`.

## Lists that name every folder

`go.work` must list every module in the repository. In workspace mode, `go test github.com/acme/conf/...` skips any
module that `use` lacks, and says nothing.

**go.work**:

```go-mod
go 1.27.3

use (
    // <block same-as-paths="{parsers,providers}/*/go.mod" same-as-pattern="(?P<value>\w[\w./-]*?)(?:/go\.mod)?$">
    .
    ./parsers/yaml
    ./providers/s3
    // </block>
)
```

Suppose the repository also has `providers/vault/go.mod`.

Fails: `go.work` lacks `./providers/vault`.

- The pattern runs on both sides. It reads `providers/vault` from both `./providers/vault` and
  `providers/vault/go.mod`, and it skips the root `.`.
- `go work use ./providers/vault` adds the new path inside the block.
- Limit the glob to folders that hold real modules. `**/go.mod` would also find fixtures under `testdata`, because
  `ignore` doesn't apply to `same-as-paths`.

### TypeScript project references

`tsc -b` checks only the projects that the root `tsconfig.json` refers to.

**tsconfig.json**:

```jsonc
{
  "files": [],
  "references": [
    // <block same-as-paths="packages/*/tsconfig.json" same-as-pattern="packages/(?P<value>[\w-]+)">
    { "path": "./packages/api" },
    { "path": "./packages/sdk" },
    { "path": "./packages/ui" }
    // </block>
  ]
}
```

Suppose the repository also has `packages/utils/tsconfig.json`.

Fails: `references` lacks `./packages/utils`, so `tsc -b` never type-checks it.

### Barrel exports

A package's `index.ts` exports every component folder, in order.

**packages/ui/src/index.ts**:

```ts
// <block keep-sorted same-as-paths="packages/ui/src/components/*/" same-as-pattern="components/(?P<value>\w+)">
export * from "./components/Button";
export * from "./components/Dialog";
export * from "./components/Tabs";
// </block>
```

Suppose the repository also has `packages/ui/src/components/Avatar/`.

Fails: `index.ts` doesn't export `Avatar`.

- `keep-sorted` also fails when a new export lands at the end, out of order.

---

← [Examples](README.md) · [README](../../README.md)
