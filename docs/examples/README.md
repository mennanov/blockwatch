# Examples

Copy-paste rules for cross-file drift, documentation drift, config drift, and codebase hygiene.

| Page                                              | Examples                                                                                                                                                                                       |
|---------------------------------------------------|------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|
| [Versions and dependencies](versions.md)          | language version in Dockerfile, MSRV in CI and README, linter versions, `k8s.io` and `@types/react` pairs, crate version in README, `replace` in `go.mod`, supported versions in `SECURITY.md` |
| [Docs](docs.md)                                   | CLI flags and defaults, Cargo features, enum values, component props, `SUMMARY.md`, screenshots, changelog entries, protocol docs                                                              |
| [Shared values](shared-values.md)                 | Go/Rust types and TypeScript types, shared constants, Tauri commands, Go `-X` linker flags, Kubernetes `terminationGracePeriodSeconds` vs server shutdown timeout                              |
| [Instructions for AI agents](ai-agents.md)        | folder map in `AGENTS.md`, line limits on `CLAUDE.md` and skills, syncing `AGENTS.md` with `CLAUDE.md` and Copilot instructions                                                                |
| [Environment variables](environment-variables.md) | `.env.example`, `compose.yaml`, config docs, clap env vars, `NEXT_PUBLIC_*` and `VITE_*` `ARG` lines in Dockerfile                                                                             |
| [Translations](translations.md)                   | locale JSON and Fluent keys, plural keys, placeholders, configured locale lists, install commands in translated READMEs                                                                        |
| [Lists and registries](lists.md)                  | `go.work` modules, `tsconfig.json` references, barrel exports, Dockerfile `apt-get` packages, Go plugin registries, `.golangci.yml` linters                                                    |

---

← [README](../../README.md)
