# Shared values

A backend and its frontend repeat each other: the fields of an API type, a size limit, the name of a command. So do Go
code and its build config, and a server and its Kubernetes manifest. Change one side, and the other side still
compiles against the old copy. The bug appears at run time.

| Example                                                                 | Bug                                                                 | Stacks               |
|-------------------------------------------------------------------------|---------------------------------------------------------------------|----------------------|
| [Types shared with the frontend](#types-shared-with-the-frontend)       | The Go struct has `expires_at`, but the TypeScript type doesn't     | Go, Rust, TypeScript |
| [Numbers that depend on each other](#numbers-that-depend-on-each-other) | The server needs 45 s to stop, but Kubernetes kills it after 30     | Go, Kubernetes       |
| [Constants](#constants)                                                 | The server allows 10 files in a post, but the frontend stops at 5   | Go, Rust, TypeScript |
| [Tauri commands](#tauri-commands)                                       | The frontend calls `pause_download`, which Rust doesn't register    | Rust, TypeScript     |
| [Linker flags](#linker-flags)                                           | A `-X` flag targets a renamed variable, so the binary reports `dev` | Go                   |

## Types shared with the frontend

When a frontend has hand-written TypeScript types for a Go backend, every JSON field of the Go struct must be on the
TypeScript side.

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

Fails: the TypeScript `Upload` type lacks `expires_at`.

- `json:"-"` gives no match, because `-` isn't a word character. `encoding/json` skips that field too.
- `\??` reads optional TypeScript properties, such as `expires_at?: string` for an `omitempty` field.
- A comment such as "Mirrors server/model/upload.go" asks for the same thing, but nothing checks it. If `upload.go`
  moves, the run stops with an error, while the comment points nowhere.
- Not needed if a generator such as `tygo` writes your TypeScript types.

### Rust structs with `rename_all`

serde's `rename_all = "camelCase"` sends the Rust field `file_name` as `fileName`.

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

Fails: the TypeScript `Download` type lacks `finishedAt`.

- `same-as-format="identifier"` reads `file_name` and `fileName` as the same name.
- Put a field with `#[serde(skip)]` outside the block.
- Not needed if `ts-rs` or `specta` writes your TypeScript types.

### String enums

A Go string type with a set of values often becomes a TypeScript union.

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

Fails: `JobStatus` lacks `"canceled"`.

## Numbers that depend on each other

Some numbers in different files must keep an order, not stay equal. When Kubernetes stops a pod, it gives the app
`terminationGracePeriodSeconds` to stop, then kills it. If the server needs longer to finish its requests, the
requests still running fail on every deploy.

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

Fails: Kubernetes kills the pod after 30 seconds, but the server waits up to 45 seconds for its requests to finish.

- `check-lua` reads the manifest through `affects`. So with `--diff`, a change to the timeout must also touch the
  manifest.
- Lowering `terminationGracePeriodSeconds` without touching `shutdown.go` doesn't run this block under `--only-changed`.
  Run `blockwatch` without `--only-changed` (the default in CI) to catch edits on either side.
- Set `terminationGracePeriodSeconds` in the manifest, even to the default of 30. The rule can't read a value that
  isn't there.
- The same script fits any pair of numbers that must keep an order. An example is a client timeout that must stay
  below the idle timeout of the load balancer.

## Constants

A limit often sits on both sides. The server rejects a request over the limit, and the frontend stops the user before
sending it. Change the limit on one side, and the two disagree.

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

Fails: the frontend allows 5 files in a post, but the server allows 10.

- `same-as-format="name:identifier,value:numeric"` compares the names by their words and the values as numbers. So
  `MaxUploadBytes` matches `MAX_UPLOAD_BYTES`, and `20_000_000` matches `20000000`.
- The rule doesn't compute expressions such as `20 << 20`. Write the full number on both sides.
- In Rust, read each constant with `const (?P<name>\w+): \w+ = (?P<value>[\d_]+);`.

## Tauri commands

A Tauri frontend calls Rust by name, as in `invoke("cancel_download")`. Rename a command, or forget to register it,
and the call fails only at run time, with "Command cancel_download not found".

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

Fails: `src/lib/api.ts` calls `pause_download`, which `generate_handler!` doesn't list.

- `same-as-mode="subset"` lets Rust register commands that this file doesn't call.
- The pattern reads `commands::cancel_download` as `cancel_download`, so commands in modules work too.
- The pattern expects the command name on the same line as `invoke(`.
- Not needed if `tauri-specta` writes typed bindings for your commands.

## Linker flags

The `-X importpath.name=value` linker flag sets a string variable at build time, and silently ignores variables that
don't exist. Rename a variable or bump the module path to `/v2`, and releases keep building while the binary reports
`dev`.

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

Fails: the `-X` flags lack `/v2` in the module path, and `internal/version` has no `Date` variable.

- Two nested blocks wrap the same lines: one checks the module path, and the other checks the variable names.
- `go mod tidy` and `go mod edit` keep comments around the `module` line.
- If a `Makefile` builds the import path from a variable, as in `-X $(PKG)/internal/version.Version=...`, wrap the
  `PKG` line with `same-as="go.mod:module" same-as-pattern="= (?P<value>\S+)"` instead.
- For `-X main.version=...`, wrap `version` in the `package main` file that declares it.

---

← [Examples](README.md) · [README](../../README.md)
