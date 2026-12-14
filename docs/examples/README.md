# Examples

Ready rules for bugs that projects get again and again. Each page covers one kind of bug, in every stack that has
it.

Some examples check things that no tool checked before:

- [Size limits for `CLAUDE.md` and skills](ai-agents.md#size-limits), so agents keep following them.
- [The folder map in `AGENTS.md`](ai-agents.md#folder-map), so agents don't look for code in folders that are gone.
- [Supported versions in `SECURITY.md`](versions.md#supported-versions), so the current release is on the list.
- [Install commands in translated READMEs](translations.md#translated-readmes), so readers in every language run the
  same commands.
- [Screenshots in the docs](docs.md#screenshots), so a change to a page comes with a new screenshot.
- [Changelog entries for API changes](docs.md#changelog-entries), and only for them.
- [A grace period that outlasts the shutdown](shared-values.md#numbers-that-depend-on-each-other), so a deploy doesn't
  stop the requests that are still running.

| Page                                                | Bugs                                                                                                                                                                                                                                             |
|-----------------------------------------------------|--------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|
| [Versions and dependencies](versions.md)            | the language version in a Dockerfile, the MSRV in CI and the README, golangci-lint in a `Makefile`, `k8s.io` and `@types/react` versions, a crate's version in its README, `replace` in `go.mod`, the current release missing from `SECURITY.md` |
| [Environment variables](environment-variables.md)   | a variable missing from `.env.example` or the docs, an old name in `compose.yaml`, a `NEXT_PUBLIC_*` variable without an `ARG` in the Dockerfile                                                                                                 |
| [Docs](docs.md)                                     | a flag, a Cargo feature, an option value or a prop missing from the docs, a page missing from `SUMMARY.md`, a doc that a code change made stale, an old screenshot, an API change without a changelog line                                       |
| [Values shared between languages](shared-values.md) | a JSON field missing from a TypeScript type, a limit that differs between Go and TypeScript, a Tauri command that Rust doesn't register, a `-X` flag with an old module path, a grace period shorter than the shutdown                           |
| [Sorted and unique lists](sorted-lists.md)          | a linter out of order in `.golangci.yml`, a package installed twice in a Dockerfile, a module missing from `go.work`, a package missing from `tsc -b`                                                                                            |
| [Translations](translations.md)                     | a key missing from `fr.json` or kept after a rename, a placeholder renamed in one language, a locale file the app never loads, an old install command in a translated README                                                                     |
| [Instructions for AI agents](ai-agents.md)          | a folder map that lists missing folders, a `CLAUDE.md` or skill past its size limit, copies of the instructions that disagree                                                                                                                    |

---

← [README](../../README.md)
