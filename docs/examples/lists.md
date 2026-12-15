# Lists and registries

| Example                                                       | Catches                                                    | Stacks         |
|---------------------------------------------------------------|------------------------------------------------------------|----------------|
| [Lists that name every folder](#lists-that-name-every-folder) | A new module is missing from `go.work`                     | Go, TypeScript |
| [Packages in a Dockerfile](#packages-in-a-dockerfile)         | `apt-get install` lists `curl` twice or out of order       | Docker         |
| [Registries](#registries)                                     | Plugin list is out of order                                | Go             |
| [Linters](#linters)                                           | `.golangci.yml` linter list is unsorted or has duplicates  | Go             |

## Lists that name every folder

Match `go.work` `use` entries to Go modules on disk.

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

With `providers/vault/go.mod` on disk: fails because `go.work` is missing `./providers/vault`.

- Pattern strips `/go.mod` and skips `.`, so both sides compare `providers/vault`.
- `go work use ./providers/vault` inserts inside the block.
- Narrow the glob instead of `**/go.mod`: `ignore` doesn't apply to `same-as-paths`, so fixtures under `testdata/`
  would match.

### TypeScript project references

Match root `tsconfig.json` `references` to `packages/*`.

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

With `packages/utils/tsconfig.json` on disk: fails because `references` is missing `./packages/utils`.

### Barrel exports

Export every folder in `components/*/` from `index.ts`, sorted.

**packages/ui/src/index.ts**:

```ts
// <block keep-sorted same-as-paths="packages/ui/src/components/*/" same-as-pattern="components/(?P<value>\w+)">
export * from "./components/Button";
export * from "./components/Dialog";
export * from "./components/Tabs";
// </block>
```

With `packages/ui/src/components/Avatar/` on disk: fails because `Avatar` isn't exported.

- `keep-sorted` also fails when exports are out of order.

## Packages in a Dockerfile

Keep `apt-get install` packages sorted and unique.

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

Fails: `build-essential` is after `git`, and `curl` appears twice.

- Docker strips `#` comment lines inside `RUN`, so the tags don't affect the command.
- Keep the final `&& rm -rf ...` line outside the block.
- Works the same for `apk add` and `dnf install`.

## Registries

Keep a Go plugin slice sorted by package name.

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

Fails: `auth` is after `gzip`.

- Pattern extracts the package name, so `&cache.Plugin{}` and `cache.New()` both sort as `cache`.
- For maps keyed by constants (such as `types.KindUser: ...`), `keep-sorted` needs no pattern.

## Linters

Keep `.golangci.yml` linters sorted and unique.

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

Fails: `gosec` is after `govet` and `misspell`.

- Works the same on `disable` and nested lists like `gocritic`'s `enabled-checks`.

---

← [Examples](README.md) · [README](../../README.md)
