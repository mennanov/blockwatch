# Environment variables

| Example                                       | Catches                                                       | Stacks        |
|-----------------------------------------------|---------------------------------------------------------------|---------------|
| [Code and .env.example](#code-and-envexample) | `src/env.ts` reads `SENTRY_DSN`, missing in `.env.example`    | Next.js       |
| [Compose files](#compose-files)               | `compose.yaml` sets `APP_LOGLEVEL` instead of `APP_LOG_LEVEL` | Go, Compose   |
| [Code and the docs](#code-and-the-docs)       | `docs/configuration.md` is missing `APP_LOG_LEVEL`            | Go, Rust      |
| [Build-time variables](#build-time-variables) | Dockerfile is missing `ARG NEXT_PUBLIC_SENTRY_DSN`            | Next.js, Vite |

## Code and .env.example

Match `.env.example` to a t3-env schema.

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

Fails: `.env.example` is missing `SENTRY_DSN`.

- Add `same-as-mode="subset"` to `.env.example` if it only lists required variables (still catches renamed or removed
  names).
- Comment lines in `.env.example` are skipped by the pattern.
- For Vite: enable `strictImportMetaEnv` in `ViteTypeOptions`, then wrap `ImportMetaEnv` in `vite-env.d.ts` with
  `same-as-pattern="^(?:readonly )?(?P<value>VITE_[A-Z0-9_]+)"`.

## Compose files

Check that `compose.yaml` env vars exist in the Go config struct.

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

Fails: `compose.yaml` sets `APP_LOGLEVEL`, but `Config` reads `APP_LOG_LEVEL`.

- `same-as-mode="subset"` allows Compose to set only some variables.
- For list syntax (`- APP_PORT=8080`), use `same-as-pattern="^- (?P<value>[A-Z][A-Z0-9_]*)="`.
- Wrap only your own services, not third-party images like `postgres`.
- For `.env` interpolation in Compose, use `${APP_SECRET:?APP_SECRET is not set}` to fail on empty values.

## Code and the docs

Match `docs/configuration.md` to Go `envconfig` tags.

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

Fails: `docs/configuration.md` is missing `APP_LOG_LEVEL`.

- For `caarlos0/env`, use `env:"(?P<value>[A-Z0-9_]+)"`.
- Add `same-as-mode="subset"` to the Go block if the docs also list standard variables like `TZ`.
- For multiple structs in one file, put the block around all of them.

### clap arguments

Match `docs/usage.md` to clap `env = "..."` attributes.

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

Fails: `docs/usage.md` is missing `APP_LOG_LEVEL`.

- Requires clap's `env` feature.

## Build-time variables

Require a Docker `ARG` for each `NEXT_PUBLIC_*` variable in `.env.example` so `next build` receives it.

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

Fails: Dockerfile is missing `ARG NEXT_PUBLIC_SENTRY_DSN`.

- For Vite, replace `NEXT_PUBLIC_` with `VITE_`.

---

← [Examples](README.md) · [README](../../README.md)
