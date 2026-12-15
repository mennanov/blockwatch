# Annotating Codebases with AI Agents

`blockwatch skill` prints the [agent skill](../src/skill.md) for the installed version. It tells coding agents where to
add `<block>` tags, how attributes work, and how to verify them with `blockwatch`.

## 1. Install the CLI

Install `blockwatch` locally so the agent can verify its work ([Installation](../README.md#installation)).

## 2. Run the Agent

Paste this prompt into your agent:

<!-- <block same-as="README.md:agent-prompt"> -->

```text
Run `blockwatch skill` and follow it to add `<block>` tags, plus `blockwatch.toml` if needed.
Verify your blocks with `blockwatch`, then list each block you added and the mistake it catches.
```

<!-- </block> -->

Review the diff before committing. This prompt doesn't install the skill or edit hooks or CI.

## 3. Enable Automated Checks

Add pre-commit hooks or CI to check future changes ([CI Integration](ci.md)).

## Installing the Skill for Future Runs

Install the skill once so agents load it automatically in future sessions.

### Claude Code

Install globally across all projects (runs `blockwatch skill` on load, so it stays up to date):

<!-- <block same-as="README.md:plugin-install"> -->

```text
/plugin marketplace add mennanov/blockwatch
/plugin install blockwatch@blockwatch
```

<!-- </block> -->

### Other AI Tools

Save the stub from [Installing this skill](../src/skill.md#installing-this-skill) to your tool's config path:

| Agent               | Location                                               |
|---------------------|--------------------------------------------------------|
| **Claude Code**     | Plugin (above) or `.claude/skills/blockwatch/SKILL.md` |
| **Cursor**          | `.cursor/rules/blockwatch.mdc`                         |
| **GitHub Copilot**  | `.github/copilot-instructions.md`                      |
| **Codex / generic** | `AGENTS.md`                                            |

- In `.github/copilot-instructions.md` and `AGENTS.md`, add only the stub's description and:
  "Then run `blockwatch skill` and follow what it prints."
- Don't commit the full output of `blockwatch skill`; a saved copy goes stale on upgrades.

---

[← Return to README](../README.md)
