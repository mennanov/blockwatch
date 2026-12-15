# Environment variables

An environment variable's name sits in the code that reads it, in `.env.example`, in the Compose file and in the docs.
Rename it in one place, and the others keep the old name. Nothing fails: the app uses a default, or reads an empty
string.

| Example                                       | Bug                                                                    | Stacks        |
|-----------------------------------------------|------------------------------------------------------------------------|---------------|
| [Code and .env.example](#code-and-envexample) | `src/env.ts` reads `SENTRY_DSN`, but `.env.example` doesn't list it    | Next.js       |
| [Compose files](#compose-files)               | `compose.yaml` sets `APP_LOGLEVEL`, but the code reads `APP_LOG_LEVEL` | Go, Compose   |
| [Code and the docs](#code-and-the-docs)       | `docs/configuration.md` lacks the new `APP_LOG_LEVEL`                  | Go, Rust      |
| [Build-time variables](#build-time-variables) | The Dockerfile has no `ARG` for `NEXT_PUBLIC_SENTRY_DSN`               | Next.js, Vite |

## Code and .env.example

A new developer copies `.env.example` to `.env`. It must list the variables that the code reads. This example uses a
t3-env schema.

**src/env.ts**:

```ts
import { createEnv } from "@t3-oss/env-nextjs";
import { z } from "zod";

export const env = createEnv({
  // <block name="env-schema" same-as-pattern="^(?P<value>[A-Z0-9_]+): z\.">
  server: {
    DATABASE_URL: z.string().url(),
    AUTH_SECRET: z.string().min(32),
    SENTRY_DSN: z.string().url().optional(),
  },
  client: {
    NEXT_PUBLIC_API_URL: z.string().url(),
  },
  // </block>
  runtimeEnv: {
    DATABASE_URL: process.env.DATABASE_URL,
    AUTH_SECRET: process.env.AUTH_SECRET,
    SENTRY_DSN: process.env.SENTRY_DSN,
    NEXT_PUBLIC_API_URL: process.env.NEXT_PUBLIC_API_URL,
  },
});
```

**.env.example**:

```dotenv
# <block same-as="src/env.ts:env-schema" same-as-pattern="^(?P<value>[A-Z0-9_]+)=">
# Postgres connection string
DATABASE_URL=postgres://postgres:postgres@localhost:5432/app
# openssl rand -base64 32
AUTH_SECRET=
NEXT_PUBLIC_API_URL=http://localhost:3000/api
# </block>
```

Fails: `src/env.ts` reads `SENTRY_DSN`, but `.env.example` doesn't list it.

- If `.env.example` lists only what a new developer must set, add `same-as-mode="subset"` to its block. It then fails
  only on a name that the schema doesn't have, such as the old name after a rename.
- The pattern skips comment lines in `.env.example`, so you can explain each variable.
- In a Vite app, enable `strictImportMetaEnv` in `ViteTypeOptions`, so TypeScript rejects a `VITE_*` name that
  `ImportMetaEnv` lacks. Then wrap the body of `ImportMetaEnv` in `vite-env.d.ts` the way this example wraps the
  schema, with `same-as-pattern="^(?:readonly )?(?P<value>VITE_[A-Z0-9_]+)"`.

## Compose files

`compose.yaml` sets variables for a service that runs your code. After a rename in the code, Compose still sets the
old name, and the service quietly uses the default.

**internal/config/config.go**:

```go
package config

type Config struct {
    // <block name="env-vars" same-as-pattern='envconfig:"(?P<value>[A-Z0-9_]+)"'>
    Port        int    `envconfig:"APP_PORT" default:"8080"`
    DatabaseURL string `envconfig:"APP_DATABASE_URL" required:"true"`
    LogLevel    string `envconfig:"APP_LOG_LEVEL" default:"info"`
    // </block>
}
```

**compose.yaml**:

```yaml
services:
  api:
    build: .
    environment:
      # <block same-as="internal/config/config.go:env-vars" same-as-mode="subset" same-as-pattern="^(?P<value>[A-Z][A-Z0-9_]*):">
      APP_PORT: "8080"
      APP_DATABASE_URL: postgres://app:app@db:5432/app
      APP_LOGLEVEL: debug
      # </block>
  db:
    image: postgres:17
```

Fails: `compose.yaml` sets `APP_LOGLEVEL`, but the code reads `APP_LOG_LEVEL`. The service starts and logs at `info`.

- `same-as-mode="subset"` lets Compose set only some of the variables.
- For the list form, `- APP_PORT=8080`, use `same-as-pattern="^- (?P<value>[A-Z][A-Z0-9_]*)="`.
- Wrap only the services that run your code. An image such as `postgres` reads its own variables.
- For a value that Compose reads from `.env`, write `${APP_SECRET:?APP_SECRET is not set}`. Compose then stops
  instead of passing an empty string.

## Code and the docs

A configuration page lists every variable with its default. A new variable in the code doesn't reach the page.

**internal/config/config.go**:

```go
package config

type Config struct {
    // <block same-as="docs/configuration.md:env-vars" same-as-pattern='envconfig:"(?P<value>[A-Z0-9_]+)"'>
    Port        int    `envconfig:"APP_PORT" default:"8080"`
    DatabaseURL string `envconfig:"APP_DATABASE_URL" required:"true"`
    LogLevel    string `envconfig:"APP_LOG_LEVEL" default:"info"`
    // </block>
}
```

**docs/configuration.md**:

```markdown
# Configuration

## Environment variables

<!-- <block name="env-vars" same-as-pattern="^\| `(?P<value>[A-Z0-9_]+)`"> -->

| Variable           | Default | Description             |
|--------------------|---------|-------------------------|
| `APP_PORT`         | `8080`  | HTTP port               |
| `APP_DATABASE_URL` |         | Postgres connection URL |

<!-- </block> -->
```

Fails: `docs/configuration.md` lacks `APP_LOG_LEVEL`.

- With `caarlos0/env`, match `env:"(?P<value>[A-Z0-9_]+)"` instead.
- Add `same-as-mode="subset"` to the Go block if the docs also cover general variables, such as `TZ`.
- If the config spans several structs in one file, put the start tag above the first struct and the end tag below the
  last one.

### clap arguments

In a Rust CLI, clap reads a flag from an environment variable with `env = "..."`. The docs list each variable next to
its flag.

**src/cli.rs**:

```rust
use clap::Parser;

#[derive(Parser)]
pub struct Args {
    // <block same-as="docs/usage.md:env-vars" same-as-pattern='env = "(?P<value>[A-Z0-9_]+)"'>
    /// Port to listen on.
    #[arg(long, env = "APP_PORT", default_value_t = 8080)]
    pub port: u16,
    /// Log level: error, warn, info, debug or trace.
    #[arg(long, env = "APP_LOG_LEVEL", default_value = "info")]
    pub log_level: String,
    // </block>
}
```

**docs/usage.md**:

```markdown
# Usage

<!-- <block name="env-vars" same-as-pattern="\$(?P<value>[A-Z0-9_]+)"> -->
- `--port` or `$APP_PORT`: the port to listen on. Default: 8080.
<!-- </block> -->
```

Fails: `docs/usage.md` lacks `APP_LOG_LEVEL`.

- clap's `env` attribute needs the `env` feature of the `clap` crate.

## Build-time variables

`next build` copies the value of each `NEXT_PUBLIC_*` variable into the JavaScript it builds. In Docker, a value
reaches `next build` only through an `ARG`.

**.env.example**:

```dotenv
DATABASE_URL=postgres://localhost:5432/app
NEXT_PUBLIC_API_URL=http://localhost:3000/api
NEXT_PUBLIC_SENTRY_DSN=
```

**Dockerfile**:

```dockerfile
FROM node:22-alpine AS builder
WORKDIR /app
COPY . .
# <block same-as=".env.example" same-as-pattern="^(?:ARG )?(?P<value>NEXT_PUBLIC_[A-Z0-9_]+)">
ARG NEXT_PUBLIC_API_URL
# </block>
RUN npm ci && npm run build
```

Fails: the Dockerfile has no `ARG NEXT_PUBLIC_SENTRY_DSN`. The browser code gets no Sentry DSN, even when the
container sets it at run time.

- For a Vite app, use `VITE_` in the pattern instead of `NEXT_PUBLIC_`.

---

← [Examples](README.md) · [README](../../README.md)
