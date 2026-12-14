# Instructions for AI agents

Coding agents read `AGENTS.md`, `CLAUDE.md` and skill files at the start of a task. These files describe the
repository, so they go stale when it changes. An agent can't tell a stale line from a true one, so it follows both. Each
line also uses part of the agent's context, so the files must stay short.

| Example                                             | Bug                                                                 | Stacks       |
|-----------------------------------------------------|---------------------------------------------------------------------|--------------|
| [Folder map](#folder-map)                           | `AGENTS.md` sends the agent to `src/shell/`, which no longer exists | Any agent    |
| [Size limits](#size-limits)                         | `CLAUDE.md` grows past 200 lines, and the agent follows it less     | Any agent    |
| [Skills](#skills)                                   | A skill's `description` grows past 1,024 characters                 | Agent Skills |
| [One copy for each agent](#one-copy-for-each-agent) | `CLAUDE.md` says `make check`, while `AGENTS.md` says `make test`   | Any agent    |

## Folder map

`AGENTS.md` often lists the main folders and what each holds, and the agent uses the list to find code. When a folder
moves, the list keeps the old path, and the agent looks in the wrong place. Nobody adds a new folder to the list, so
the agent doesn't know that it exists.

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

Suppose the repository has `src/parser/`, `src/runtime/` and `src/cli/`.

Fails: the map lists `src/shell/`, which no longer exists, and it lacks `src/cli/`.

- `same-as-paths="src/*/"` reads each folder in `src`. The pattern reads `src/parser` from both `src/parser/` and the
  line in the map.
- If the map lists only the main folders, add `same-as-mode="subset"`. It then fails only on a folder that doesn't
  exist.
- For a monorepo, use `same-as-paths="packages/*/"` and read `packages/[\w-]+` instead.

## Size limits

Claude Code's docs say to keep each `CLAUDE.md` under 200 lines: "Longer files consume more context and reduce
adherence." The file grows a few lines at a time, and nobody notices when it passes the limit.

**blockwatch.toml**:

```toml
[[block]]
target = '**/{AGENTS,CLAUDE}.md'
line-count = '<=200'
```

Fails when `CLAUDE.md` or any `AGENTS.md` in the repository has more than 200 lines.

- `line-count` doesn't count blank lines, so the rule allows a little more than the docs do.
- Add `severity = 'warning'` to report the limit without failing the run.
- blockwatch holds the skill it ships to 250 lines the same way.

## Skills

A skill's `SKILL.md` starts with a `name` and a `description`. The agent reads every description to pick a skill. The
docs for Agent Skills limit the description to 1,024 characters and the name to 64. They also say to keep the body
under 500 lines.

**blockwatch.toml**:

```toml
[[block]]
target = '.claude/skills/*/SKILL.md'
line-count = '<=500'
line-pattern-forbidden = '^(?:description: .{1025,}|name: .{65,})$'
```

Suppose `.claude/skills/release-notes/SKILL.md` has a description of 1,148 characters.

Fails: the description is longer than 1,024 characters.

- The pattern reads a description written on one line. A YAML block such as `description: >` spans several lines,
  and this rule doesn't see it.
- The line count includes the front matter.
- Use the same rule for the skills that you ship, such as `skills/*/SKILL.md`.

## One copy for each agent

Some repositories keep the same instructions in `AGENTS.md`, `CLAUDE.md` and `.github/copilot-instructions.md`, one
file for each agent. Someone fixes one copy only, and the agents get different instructions.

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

Fails: `CLAUDE.md` says `make check`, while `AGENTS.md` says `make test`.

- The rule compares the files line by line, in order.
- Not needed if `CLAUDE.md` is a symlink to `AGENTS.md`, or holds only `@AGENTS.md`, which Claude Code reads as an
  import.
- To share only part of a file, wrap that part in a named block in each copy, and point the rule at the blocks.

---

← [Examples](README.md) · [README](../../README.md)
