# Instructions for AI agents

| Example                                             | Catches                                                               | Stacks       |
|-----------------------------------------------------|-----------------------------------------------------------------------|--------------|
| [Folder map](#folder-map)                           | `AGENTS.md` lists a deleted folder or misses a new one                | Any          |
| [Size limits](#size-limits)                         | `CLAUDE.md` or `AGENTS.md` exceeds 200 lines                          | Any          |
| [Skills](#skills)                                   | `SKILL.md` name > 64 chars, description > 1,024 chars, or > 500 lines | Agent Skills |
| [One copy for each agent](#one-copy-for-each-agent) | `CLAUDE.md` and `AGENTS.md` drift out of sync                         | Any          |

## Folder map

Match the folder list in `AGENTS.md` against `src/*/`.

**AGENTS.md**:

```markdown
# AGENTS.md

## Where things live

<!-- <block same-as-paths="src/*/" same-as-pattern="^(?:- `)?(?P<value>src/[\w-]+)"> -->
- `src/parser/`: turns source text into a syntax tree.
- `src/shell/`: the built-in shell.
- `src/runtime/`: runs the syntax tree.
<!-- </block> -->
```

With `src/parser/`, `src/runtime/`, and `src/cli/` on disk: fails because `src/shell/` is gone and `src/cli/` is
missing.

- Add `same-as-mode="subset"` to only fail on folders that don't exist.
- For a monorepo, use `same-as-paths="packages/*/"` and `packages/[\w-]+`.

## Size limits

Cap `AGENTS.md` and `CLAUDE.md` at 200 lines (Claude Code's recommended size).

**blockwatch.toml**:

```toml
[[block]]
target = '**/{AGENTS,CLAUDE}.md'
line-count = '<=200'
```

Fails when any matching file has over 200 non-blank lines.

- Add `severity = 'warning'` to warn without failing the run.

## Skills

Agent Skills limits: `name` <= 64 chars, `description` <= 1,024 chars. The spec also recommends <= 500 lines.

**blockwatch.toml**:

```toml
[[block]]
target = '.claude/skills/*/SKILL.md'
line-count = '<=500'
line-pattern-forbidden = '^(?:description: .{1025,}|name: .{65,})$'
```

- Matches single-line YAML values only, not multi-line blocks like `description: >`.
- Line count includes front matter.
- For shipped skills, use `target = 'skills/*/SKILL.md'`.

## One copy for each agent

Match `CLAUDE.md` and `.github/copilot-instructions.md` to `AGENTS.md`.

**AGENTS.md**:

```markdown
# Agents

Run `make test` before you commit.
Use tabs.
```

**CLAUDE.md**:

```markdown
# Agents

Run `make check` before you commit.
Use tabs.
```

**blockwatch.toml**:

```toml
[[block]]
target = '{CLAUDE.md,.github/copilot-instructions.md}'
same-as = 'AGENTS.md'
```

Fails: `CLAUDE.md` has `make check`, `AGENTS.md` has `make test`.

- Not needed if `CLAUDE.md` is a symlink to `AGENTS.md` or contains `@AGENTS.md`.
- To sync only one section, wrap it in a named block in each file.

---

← [Examples](README.md) · [README](../../README.md)
