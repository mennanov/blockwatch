# How blockwatch compares to similar tools

How blockwatch compares to related cross-file drift checkers, sorting linters, doc-drift tools, and AI review bots.

| Tool type | Needs comments | Checks values match | Modifies files | Offline |
| --- | --- | --- | --- | --- |
| **blockwatch** | Optional (`blockwatch.toml`) | Yes (`same-as`) | No | Yes (except `check-ai`) |
| `ifchange` / `ifttt-lint` | Yes (`LINT.IfChange`) | No (diff only) | No | Yes |
| Google's `keep-sorted` | Yes (`keep-sorted`) | No | Yes (auto-formats) | Yes |
| `docsync` / `repowise` / `lychee` | No | Partial (links, paths) | No | Mostly (`lychee` hits URLs) |
| AI PR review / doc-sync bots | No | No (heuristic) | Sometimes (opens PRs) | No |

## `LINT.IfChange` / `LINT.ThenChange` linters (`ifchange`, `ifttt-lint`)

Google's IFTTT linter pattern puts `LINT.IfChange` and `LINT.ThenChange` comments around linked code. Open-source tools
like `ifchange` and `ifttt-lint` check that both sides changed in the same diff.

A rule written for those tools:

```python
# LINT.IfChange
PORT = 8080
# LINT.ThenChange(//deploy.json)
```

The same rule in blockwatch, which needs `--diff` to see what changed:

```python
# <block affects="deploy.json">
PORT = 8080
# </block>
```

Any edit to `deploy.json` passes both rules, even one that leaves the old port there. To compare the ports themselves,
use `same-as`. It needs no diff:

```python
# <block same-as="deploy.json#/port" same-as-pattern="\d+">
PORT = 8080
# </block>
```

- **What blockwatch shares:** [`affects`](validators/affects.md) runs the same diff-based co-change check in pre-commit
  hooks or CI.
- **What blockwatch adds:** [`same-as`](validators/same-as.md) compares the actual values without needing a diff.
  [Symbols](symbols.md) point at code constants, JSON/YAML/TOML keys, and Markdown headings without wrapping them in
  comments. `blockwatch.toml` holds rules for files without comment syntax, like JSON or CSV.
- **When to pick `ifchange` / `ifttt-lint`:** Your repository already uses `LINT.IfChange` / `LINT.ThenChange`
  comments and you only need diff-based co-change checks.

## Google's `keep-sorted`

Google's `keep-sorted` wraps lists in comment markers and sorts them automatically in place (or fails in `--mode lint`).

- **What blockwatch shares:** [`keep-sorted`](validators/keep-sorted.md) checks ascending or descending order in any
  supported language, with regex sort keys (`keep-sorted-pattern`) and exact decimal sorting
  (`keep-sorted-format="numeric"`).
- **Key difference:** Google's `keep-sorted` rewrites files to fix order. blockwatch only checks order and fails with
  an error. It does not edit files.
- **When to pick Google's `keep-sorted`:** You want auto-formatting for sorted lists and do not need cross-file drift
  checks. Pick blockwatch when you want sorted lists, unique checks, line caps, and cross-file rules in one binary.

## Doc-drift and link linters (`docsync`, `repowise`, `lychee`)

Tools like `docsync` and `repowise` scan Markdown without annotations to catch broken file paths, missing environment
variables, or dead commands. `lychee` checks HTTP and file links.

- **Key difference:** Those tools guess what to verify by convention. blockwatch enforces explicit contracts you declare
  across every [supported language](../README.md#supported-languages) — constants, Dockerfiles, Kubernetes manifests,
  `.env.example`, translations, and docs.
- **They pair well:** Run `lychee` for broken URLs and blockwatch for exact value and co-change rules between code,
  configs, and docs.
- **When to pick `docsync` / `repowise`:** You want zero-annotation checks focused only on Markdown references.

## AI PR review and doc-sync bots

Cloud bots and LLM-powered doc updaters read pull request diffs and suggest or open edits when documentation looks
stale.

- **Key difference:** AI reviewers are probabilistic, run on external APIs, and can miss exact mismatches or give
  different answers on the same commit. blockwatch parses files offline with tree-sitter and gives the same exit code
  every run.
- **When prose needs judgment:** Use opt-in [`check-ai`](validators/check-ai.md) on the specific blocks where a regex
  cannot express the rule.

---

← [README](../README.md)
