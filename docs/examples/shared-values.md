# Shared values

| Example                                                                 | Catches                                                        | Stacks               |
|-------------------------------------------------------------------------|----------------------------------------------------------------|----------------------|
| [Types shared with the frontend](#types-shared-with-the-frontend)       | Go struct has `expires_at`, missing from TypeScript type       | Go, Rust, TypeScript |
| [Numbers that depend on each other](#numbers-that-depend-on-each-other) | Server needs 45 s to stop, Kubernetes kills pod after 30 s     | Go, Kubernetes       |
| [Constants](#constants)                                                 | Server allows 10 files per post, frontend caps at 5            | Go, Rust, TypeScript |
| [Tauri commands](#tauri-commands)                                       | Frontend invokes `pause_download`, not registered in Rust      | Rust, TypeScript     |
| [Linker flags](#linker-flags)                                           | Go `-X` flag uses old module path or missing variable name     | Go                   |

## Types shared with the frontend

Match hand-written TypeScript fields to Go JSON struct tags.

**server/model/upload.go**:

```go
package model

import "time"

type Upload struct {
    // <block name="upload" same-as-pattern='json:"(?P<value>\w+)'>
    ID        string     `json:"id"`
    Name      string     `json:"name"`
    SizeBytes int64      `json:"size_bytes"`
    ExpiresAt *time.Time `json:"expires_at,omitempty"`
    Owner     string     `json:"-"`
    // </block>
}
```

**webapp/src/types/upload.ts**:

```ts
export type Upload = {
    // <block same-as="server/model/upload.go:upload" same-as-pattern="^(?P<value>\w+)\??:">
    id: string;
    name: string;
    size_bytes: number;
    // </block>
};
```

Fails: TypeScript `Upload` is missing `expires_at`.

- `json:"-"` is skipped because `-` doesn't match `\w+`.
- `\??` matches optional TypeScript properties like `expires_at?: string`.
- Not needed if a generator like `tygo` writes the TypeScript types.

### Rust structs with `rename_all`

Match `snake_case` Rust fields with `camelCase` TypeScript fields.

**src-tauri/src/downloads.rs**:

```rust
use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Download {
    // <block name="download" same-as-pattern="^pub (?P<value>\w+):">
    pub id: String,
    pub file_name: String,
    pub total_bytes: u64,
    pub finished_at: Option<String>,
    // </block>
}
```

**src/types/download.ts**:

```ts
export interface Download {
  // <block same-as="src-tauri/src/downloads.rs:download" same-as-format="identifier" same-as-pattern="^(?P<value>\w+)\??:">
  id: string;
  fileName: string;
  totalBytes: number;
  // </block>
}
```

Fails: TypeScript `Download` is missing `finishedAt`.

- `same-as-format="identifier"` matches `file_name` with `fileName`.
- Keep `#[serde(skip)]` fields outside the block.
- Not needed if `ts-rs` or `specta` generates the types.

### String enums

Match a TypeScript string union to Go `const` values.

**server/model/job.go**:

```go
package model

type Status string

const (
    // <block name="statuses" same-as-pattern='= "(?P<value>[\w-]+)"'>
    StatusQueued   Status = "queued"
    StatusRunning  Status = "running"
    StatusFailed   Status = "failed"
    StatusCanceled Status = "canceled"
    // </block>
)
```

**webapp/src/types/job.ts**:

```ts
// <block same-as="server/model/job.go:statuses" same-as-pattern='^\| "(?P<value>[\w-]+)"'>
export type JobStatus =
  | "queued"
  | "running"
  | "failed";
// </block>
```

Fails: `JobStatus` is missing `"canceled"`.

## Numbers that depend on each other

Require Kubernetes `terminationGracePeriodSeconds` > Go `ShutdownTimeout`.

**internal/server/shutdown.go**:

```go
package server

import "time"

// <block check-lua="scripts/grace_period.lua" check-lua-pattern="= (?P<value>\d+) \* time\.Second" affects="deploy/deployment.yaml#/spec/template/spec/terminationGracePeriodSeconds">
const ShutdownTimeout = 45 * time.Second
// </block>
```

**deploy/deployment.yaml**:

```yaml
apiVersion: apps/v1
kind: Deployment
metadata:
  name: api
spec:
  template:
    spec:
      terminationGracePeriodSeconds: 30
      containers:
        - name: api
          image: ghcr.io/acme/api:1.4.0
```

**scripts/grace_period.lua**:

```lua
-- Kubernetes kills the container when the grace period ends, so it must outlast the shutdown timeout.
function validate(ctx, content)
    local timeout = tonumber(content[1])
    local grace = tonumber(ctx.affects[1].content)
    if grace <= timeout then
        return "terminationGracePeriodSeconds is " .. grace .. ", but the server needs up to " .. timeout
            .. " seconds to shut down"
    end
    return nil
end
```

Fails: `terminationGracePeriodSeconds` (30) <= `ShutdownTimeout` (45).

- `check-lua` reads `deployment.yaml` via `affects`. With `--diff`, editing the timeout also requires touching the
  manifest.
- Run `blockwatch` without `--only-changed` in CI so lowering `terminationGracePeriodSeconds` alone still runs this
  block.
- Set `terminationGracePeriodSeconds` explicitly in the manifest (even at the default `30`), or the symbol won't exist.
- Works for any ordered pair, such as client timeout < load balancer idle timeout.

## Constants

Keep shared numeric limits equal across Go and TypeScript.

**server/limits/limits.go**:

```go
package limits

const (
    // <block name="limits" same-as-pattern="^(?P<name>\w+) += (?P<value>[\d_]+)$">
    MaxUploadBytes  = 20_000_000
    MaxFilesPerPost = 10
    // </block>
)
```

**webapp/src/limits.ts**:

```ts
// <block same-as="server/limits/limits.go:limits" same-as-format="name:identifier,value:numeric" same-as-pattern="^export const (?P<name>\w+) = (?P<value>[\d_]+);">
export const MAX_UPLOAD_BYTES = 20000000;
export const MAX_FILES_PER_POST = 5;
// </block>
```

Fails: `MAX_FILES_PER_POST` is `5` in TypeScript and `10` in Go.

- `same-as-format="name:identifier,value:numeric"` matches `MaxUploadBytes` with `MAX_UPLOAD_BYTES` and `20_000_000`
  with `20000000`.
- Doesn't evaluate expressions like `20 << 20`; write literal numbers on both sides.
- In Rust, use `const (?P<name>\w+): \w+ = (?P<value>[\d_]+);`.

## Tauri commands

Check that every `invoke("...")` call in TypeScript is in `tauri::generate_handler!`.

**src-tauri/src/lib.rs**:

```rust
#[tauri::command]
fn list_downloads() -> Vec<String> {
    Vec::new()
}

#[tauri::command]
fn cancel_download(id: String) {
    println!("cancel {id}");
}

pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            // <block name="commands" same-as-pattern="^(?:\w+::)*(?P<value>\w+),?$">
            list_downloads,
            cancel_download,
            // </block>
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
```

**src/lib/api.ts**:

```ts
import { invoke } from "@tauri-apps/api/core";

// <block same-as="src-tauri/src/lib.rs:commands" same-as-mode="subset" same-as-pattern='invoke(?:<[^>]*>)?\("(?P<value>\w+)"'>
export const listDownloads = () => invoke<string[]>("list_downloads");
export const cancelDownload = (id: string) => invoke("cancel_download", { id });
export const pauseDownload = (id: string) => invoke("pause_download", { id });
// </block>
```

Fails: `src/lib/api.ts` invokes `pause_download`, which isn't in `generate_handler!`.

- `same-as-mode="subset"` allows Rust to register commands this file doesn't call.
- Pattern strips module prefixes (`commands::cancel_download` -> `cancel_download`).
- Command name must be on the same line as `invoke(`.
- Not needed with `tauri-specta`.

## Linker flags

Check Go `-X` linker flags against `go.mod` and `internal/version/version.go` (`-X` silently ignores missing vars).

**go.mod**:

```go-mod
// <block name="module" same-as-pattern="^module (?P<value>\S+)">
module github.com/acme/app/v2
// </block>

go 1.27.3
```

**internal/version/version.go**:

```go
package version

// Set at build time with -ldflags "-X".
var (
    // <block name="version-vars" same-as-pattern="^(?P<value>[A-Z]\w*) += ">
    Version = "dev"
    Commit  = "none"
    // </block>
)
```

**.goreleaser.yaml**:

```yaml
version: 2
builds:
  - main: ./cmd/app
    ldflags:
      - -s -w
      # <block same-as="go.mod:module" same-as-pattern="-X (?P<value>\S+)/internal/version\.">
      # <block same-as="internal/version/version.go:version-vars" same-as-mode="subset" same-as-pattern="/internal/version\.(?P<value>\w+)=">
      - -X github.com/acme/app/internal/version.Version={{.Version}}
      - -X github.com/acme/app/internal/version.Commit={{.Commit}}
      - -X github.com/acme/app/internal/version.Date={{.Date}}
      # </block>
      # </block>
```

Fails: `-X` flags are missing `/v2` in the module path, and `internal/version` has no `Date` variable.

- Two nested blocks check the module path and variable names separately.
- `go mod tidy` and `go mod edit` keep comments around `module`.
- In a `Makefile` with `-X $(PKG)/internal/version.Version=...`, wrap `PKG` with
  `same-as="go.mod:module" same-as-pattern="= (?P<value>\S+)"`.
- For `-X main.version=...`, wrap `version` in `package main`.

---

← [Examples](README.md) · [README](../../README.md)
