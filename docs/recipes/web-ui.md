# Web UI

| Recipe                                                 | Bug                                                                                |
|--------------------------------------------------------|------------------------------------------------------------------------------------|
| [Translation keys](#translation-keys)                  | A key is in `en.json` but not in `fr.json`                                         |
| [Environment configs](#environment-configs)            | `.env.example`, the Dockerfile or Angular `environment.development.ts` lacks a key |
| [Client-exposed secrets](#client-exposed-secrets)      | A secret gets a `NEXT_PUBLIC_` or `VITE_` prefix and ships to the browser          |
| [Node.js and pnpm versions](#nodejs-and-pnpm-versions) | `.nvmrc` moves to Node.js 22, but the Dockerfile still builds with 20              |
| [Type packages](#type-packages)                        | `@types/react` 18 on React 19                                                      |
| [Path aliases](#path-aliases)                          | An alias works in the editor but not in the build                                  |
| [Package entry points](#package-entry-points)          | `package.json` exports `./server`, but the build doesn't emit it                   |
| [Barrel exports](#barrel-exports)                      | A new component is missing from the package's `index.ts`                           |
| [Monorepo packages](#monorepo-packages)                | `tsc -b` skips a new package; two apps use different React                         |
| [Theme colors](#theme-colors)                          | Dark mode lacks a color that light mode has                                        |
| [Component props](#component-props)                    | A component has a prop that its docs don't list                                    |

## Translation keys

### Locale files

Every locale file has the keys of `en.json`.

**messages/en.json**:

```json
{
  "auth": {
    "signIn": { "title": "Sign in" },
    "signOut": "Sign out"
  }
}
```

**messages/fr.json**:

```json
{
  "auth": {
    "signIn": { "title": "Connexion", "subtitle": "Bienvenue" }
  }
}
```

**blockwatch.toml**:

```toml
[[block]]
target = 'messages/*.json'
same-as = 'messages/en.json'
same-as-symbols = 'paths'
```

```text
Block messages/fr.json:(unnamed) at line 1 of "blockwatch.toml" disagrees with messages/en.json: missing: ["/auth/signOut"]; missing from target: ["/auth/signIn/subtitle"]
```

Fail on stray keys, warn on untranslated ones:

```toml
[[block]]
target = 'messages/*.json'
same-as = 'messages/en.json'
same-as-symbols = 'paths'
same-as-mode = 'subset'

[[block]]
target = 'messages/*.json'
same-as = 'messages/en.json'
same-as-symbols = 'paths'
severity = 'warning'
```

- i18next `locales/fr/common.json` layout: one entry per namespace, `target = 'locales/*/common.json'`.
- TypeScript locale files: `target = 'locales/*.ts#/messages'`. Each file needs the same named export;
  `export default {...}` can't be a target.

### Configured locales

Every locale in the config has a file, and every file is in the config. next-intl:

**src/i18n/routing.ts**:

```ts
import { defineRouting } from "next-intl/routing";

export const routing = defineRouting({
  // <block same-as-paths="messages/*.json" same-as-pattern='(?P<value>[\w-]+)(?:"|\.json)'>
  locales: ["en", "de", "fr"],
  // </block>
  defaultLocale: "en",
});
```

```text
Block src/i18n/routing.ts:(unnamed) at line 4 disagrees with paths matching messages/*.json: missing: ["es"]
```

Paraglide:

**project.inlang/settings.json**:

```json
{
  "baseLocale": "en",
  "locales": ["en", "de", "fr"]
}
```

**blockwatch.toml**:

```toml
[[block]]
target = 'project.inlang/settings.json#/locales'
same-as-paths = 'messages/*.json'
same-as-pattern = '(?P<value>[\w-]+)(?:"(?:[,\]]|$)|\.json)'
```

## Environment configs

### Env schema and `.env.example`

`.env.example` matches the env schema. t3-env or zod:

**src/env.ts**:

```ts
import { createEnv } from "@t3-oss/env-nextjs";
import { z } from "zod";

export const env = createEnv({
  // <block name="env-schema" same-as-pattern="^(?P<value>[A-Z0-9_]+): z\.">
  server: {
    DATABASE_URL: z.string().url(),
    AUTH_SECRET: z.string().min(32),
  },
  client: {
    NEXT_PUBLIC_API_URL: z.string().url(),
  },
  // </block>
  runtimeEnv: {
    DATABASE_URL: process.env.DATABASE_URL,
    AUTH_SECRET: process.env.AUTH_SECRET,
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

```text
Block .env.example:(unnamed) at line 1 disagrees with src/env.ts:env-schema: missing: ["SENTRY_DSN"]
```

### `NEXT_PUBLIC_*` in Docker builds

`next build` inlines `NEXT_PUBLIC_*` values, so the Dockerfile needs an `ARG` for each one.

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

```text
Block Dockerfile:(unnamed) at line 4 disagrees with .env.example: missing: ["NEXT_PUBLIC_SENTRY_DSN"]
```

- Same for `VITE_*` in a Vite app.

### Vite `ImportMetaEnv`

`ImportMetaEnv` lists every `VITE_*` variable from `.env.example`.

**.env.example**:

```dotenv
VITE_API_URL=http://localhost:3000/api
VITE_SENTRY_DSN=
```

**src/vite-env.d.ts**:

```ts
/// <reference types="vite/client" />

interface ImportMetaEnv {
  // <block same-as=".env.example" same-as-pattern="^(?:readonly )?(?P<value>VITE_[A-Z0-9_]+)">
  readonly VITE_API_URL: string;
  readonly VITE_SENTRY_DSN?: string;
  // </block>
}
```

### Angular environments

Every environment file has the keys of `environment.ts`.

**src/environments/environment.ts**:

```ts
export const environment = {
  production: true,
  featureFlags: { newCheckout: false, darkMode: true },
};
```

**src/environments/environment.development.ts**:

```ts
export const environment = {
  production: false,
  featureFlags: { newCheckout: true },
};
```

**blockwatch.toml**:

```toml
[[block]]
target = 'src/environments/environment*.ts#/environment'
same-as = 'src/environments/environment.ts#/environment'
same-as-symbols = 'paths'
```

```text
Block src/environments/environment.development.ts:(unnamed) at line 1 of "blockwatch.toml" disagrees with src/environments/environment.ts#/environment: missing: ["/featureFlags/darkMode"]
```

## Client-exposed secrets

No secret name carries a `NEXT_PUBLIC_` or `VITE_` prefix in `.env*` files.

**.env.example**:

```dotenv
DATABASE_URL=postgres://localhost:5432/app
NEXT_PUBLIC_API_URL=http://localhost:3000/api
VITE_OPENAI_API_KEY=sk-proj-...
```

**blockwatch.toml**:

```toml
[[block]]
target = '.env*'
line-pattern-forbidden = '^(NEXT_PUBLIC_|VITE_)[A-Z0-9_]*(SECRET|PASSWORD|PRIVATE_KEY|TOKEN|API_KEY|SERVICE_ROLE)'
```

```text
Block .env.example:(unnamed) at line 1 of "blockwatch.toml" has the forbidden text "VITE_OPENAI_API_KEY" on line 3 (pattern: /^(NEXT_PUBLIC_|VITE_)[A-Z0-9_]*(SECRET|PASSWORD|PRIVATE_KEY|TOKEN|API_KEY|SERVICE_ROLE)/)
```

- Checks tracked `.env*` files and skips `.gitignore`d ones such as `.env.local`.
- `API_KEY` also flags keys that are public by design, such as `NEXT_PUBLIC_FIREBASE_API_KEY`. Drop it from the
  pattern if you use one.
- Add your framework's prefix: `PUBLIC_` (SvelteKit, Astro), `NUXT_PUBLIC_`, `EXPO_PUBLIC_` or `REACT_APP_`.

## Node.js and pnpm versions

`.nvmrc`, `engines` and the Dockerfile use the same Node.js. The Dockerfile installs the pnpm from `packageManager`.

**.nvmrc**:

```text
22.11.0
```

**package.json**:

```json
{
  "packageManager": "pnpm@10.18.2",
  "engines": {
    "node": ">=22"
  }
}
```

**Dockerfile**:

```dockerfile
# <block same-as=".nvmrc" same-as-mode="single" same-as-pattern="^(?:FROM node:)?(?P<value>\d+\.\d+\.\d+)">
FROM node:20.18.0-alpine AS builder
# </block>
# <block same-as="package.json#/packageManager" same-as-mode="single" same-as-pattern="pnpm@(?P<value>\d+\.\d+\.\d+)">
RUN npm install -g pnpm@10.12.1
# </block>
WORKDIR /app
```

**blockwatch.toml**:

```toml
[[block]]
target = 'package.json#/engines/node'
same-as = '.nvmrc'
same-as-mode = 'single'
same-as-pattern = '^\D*(?P<value>\d+)'
```

```text
Block Dockerfile:(unnamed) at line 1 disagrees with .nvmrc: 20.18.0 != 22.11.0
Block Dockerfile:(unnamed) at line 4 disagrees with package.json#/packageManager: 10.12.1 != 10.18.2
```

- CI needs no rule: `actions/setup-node` reads `node-version-file: .nvmrc`, and `pnpm/action-setup` without `version`
  reads `packageManager`.
- `corepack enable` also reads `packageManager`.
- [Type packages](#type-packages) checks `@types/node` against `.nvmrc`.

## Type packages

`@types/*` has the major version of the package it types. `react-dom` has the exact version of `react`.

**package.json**:

```json
{
  "dependencies": {
    "react": "19.1.0",
    "react-dom": "19.1.1"
  },
  "devDependencies": {
    "@types/node": "^22.0.0",
    "@types/react": "^18.3.0",
    "@types/react-dom": "^19.0.0"
  }
}
```

**.nvmrc**:

```text
22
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

[[block]]
target = 'package.json#/dependencies/react-dom'
same-as = '#/dependencies/react'

[[block]]
target = 'package.json#/devDependencies/@types~1node'
same-as = '.nvmrc'
same-as-pattern = '^\D*(?P<value>\d+)'
```

```text
Block package.json:(unnamed) at line 11 of "blockwatch.toml" disagrees with package.json#/dependencies/react: ["19.1.1"] != ["19.1.0"]
Block package.json:(unnamed) at line 1 of "blockwatch.toml" disagrees with package.json#/dependencies/react: missing: ["19"]; missing from target: ["18"]
```

## Path aliases

`resolve.alias` matches `compilerOptions.paths`.

**tsconfig.json**:

```jsonc
{
  "compilerOptions": {
    "paths": {
      "@/*": ["./src/*"],
      "@components/*": ["./src/components/*"],
      "@test/*": ["./test/*"]
    }
  }
}
```

**vite.config.ts**:

```ts
import path from "node:path";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [react()],
  resolve: {
    alias: {
      // <block same-as="tsconfig.json#/compilerOptions/paths" same-as-pattern='"(?P<value>@[\w-]*)(?:/\*)?":'>
      "@": path.resolve(__dirname, "src"),
      "@components": path.resolve(__dirname, "src/components"),
      "@test": path.resolve(__dirname, "test"),
      // </block>
    },
  },
});
```

```text
Block vite.config.ts:(unnamed) at line 9 disagrees with tsconfig.json#/compilerOptions/paths: missing: ["@test"]
```

- A trailing comma in `tsconfig.json` stops the run. Comments are fine.
- Same rule for `vitest.config.ts`, Jest's `moduleNameMapper` and Storybook's `viteFinal`.
- Not needed with the `vite-tsconfig-paths` plugin.

## Package entry points

Every subpath in `exports` has a build entry, and every entry is exported.

**packages/sdk/package.json**:

```json
{
  "exports": {
    ".": { "types": "./dist/index.d.ts", "import": "./dist/index.js" },
    "./server": { "types": "./dist/server.d.ts", "import": "./dist/server.js" },
    "./react": { "types": "./dist/react.d.ts", "import": "./dist/react.js" }
  }
}
```

**packages/sdk/tsup.config.ts**:

```ts
import { defineConfig } from "tsup";

export default defineConfig({
  // <block same-as="packages/sdk/package.json#/exports" same-as-pattern="(?:src|dist)/(?P<value>[\w-]+)\.(?:ts|js)\b">
  entry: ["src/index.ts", "src/server.ts", "src/react.ts"],
  // </block>
  format: ["esm"],
  dts: true,
});
```

```text
Block packages/sdk/tsup.config.ts:(unnamed) at line 4 disagrees with packages/sdk/package.json#/exports: missing: ["testing"]
```

- The pattern reads `server` from `src/server.ts` and from `./dist/server.js`. It skips `./dist/server.d.ts`.
- tsdown and unbuild configs work the same way.

## Barrel exports

`index.ts` exports every component folder, in order.

**packages/ui/src/index.ts**:

```ts
// <block keep-sorted same-as-paths="packages/ui/src/components/*/" same-as-pattern="components/(?P<value>\w+)">
export * from "./components/Button";
export * from "./components/Dialog";
export * from "./components/Tabs";
// </block>
```

```text
Block packages/ui/src/index.ts:(unnamed) at line 1 disagrees with paths matching packages/ui/src/components/*/: missing: ["Avatar"]
```

## Monorepo packages

### TypeScript project references

The root `tsconfig.json` refers to every package.

**tsconfig.json**:

```jsonc
{
  "files": [],
  "references": [
    // <block same-as-paths="packages/*/tsconfig.json" same-as-pattern="packages/(?P<value>[\w-]+)">
    { "path": "./packages/api" },
    { "path": "./packages/sdk" },
    { "path": "./packages/ui" },
    { "path": "./packages/utils" }
    // </block>
  ]
}
```

```text
Block tsconfig.json:(unnamed) at line 4 disagrees with paths matching packages/*/tsconfig.json: missing: ["utils"]
```

### Shared dependency versions

Every package that depends on React uses the root's version.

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

```text
Block apps/admin/package.json:(unnamed) at line 1 of "blockwatch.toml" disagrees with package.json#/dependencies/react: ["19.0.0"] != ["19.1.0"]
```

- Not needed with pnpm catalogs.

## Theme colors

`:root`, `.dark` and `@theme inline` list the same colors. Tailwind v4 and shadcn/ui:

**src/globals.css**:

```css
@import "tailwindcss";

@theme inline {
  --radius-lg: var(--radius);
  /* <block name="theme-colors" same-as-pattern="var\(--(?P<value>[\w-]+)\)"> */
  --color-background: var(--background);
  --color-foreground: var(--foreground);
  --color-sidebar: var(--sidebar);
  /* </block> */
}

:root {
  --radius: 0.625rem;
  /* <block name="light" same-as=":theme-colors" same-as-pattern="^--(?P<value>[\w-]+):"> */
  --background: oklch(1 0 0);
  --foreground: oklch(0.145 0 0);
  --sidebar: oklch(0.985 0 0);
  /* </block> */
}

.dark {
  /* <block same-as=":light" same-as-pattern="^--(?P<value>[\w-]+):"> */
  --background: oklch(0.145 0 0);
  --foreground: oklch(0.985 0 0);
  --sidebar: oklch(0.205 0 0);
  /* </block> */
}
```

```text
Block src/globals.css:(unnamed) at line 22 disagrees with src/globals.css:light: missing: ["sidebar"]
```

## Component props

The props table lists every prop of the interface.

**packages/ui/src/Button.tsx**:

```tsx
import type { ButtonHTMLAttributes } from "react";

export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  // <block name="button-props" same-as-pattern="^(?P<value>\w+)\??:">
  variant?: "primary" | "secondary" | "ghost";
  size?: "sm" | "md" | "lg";
  loading?: boolean;
  // </block>
}
```

**packages/ui/README.md**:

```markdown
# @acme/ui

## Button

<!-- <block same-as="packages/ui/src/Button.tsx:button-props" same-as-pattern="^\| `(?P<value>\w+)`"> -->
| Prop      | Type                                  | Default     |
|-----------|---------------------------------------|-------------|
| `variant` | `"primary" \| "secondary" \| "ghost"` | `"primary"` |
| `size`    | `"sm" \| "md" \| "lg"`                | `"md"`      |
| `loading` | `boolean`                             | `false`     |
<!-- </block> -->
```

```text
Block packages/ui/README.md:(unnamed) at line 5 disagrees with packages/ui/src/Button.tsx:button-props: missing: ["fullWidth"]
```

---

← [Recipes](README.md) · [README](../../README.md)
