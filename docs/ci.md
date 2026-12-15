# CI & Git Hooks Integration

<!-- <block affects="src/cli/flags.rs:help-text"> -->

Hooks and the GitHub Action scan every block and pass the diff via `--diff` (needed for
[`affects`](validators/affects.md)). A full scan catches breaks in untouched files (like the other side of a `same-as`);
files without block tags aren't parsed. To check only modified blocks, see
[Checking Only Changed Blocks](#checking-only-changed-blocks).

<!-- </block> -->

## Pre-commit Framework

Add to `.pre-commit-config.yaml` (installs a prebuilt binary from PyPI; no Rust needed):

<!-- <block name="pre-commit-rev" same-as-pattern='rev: v(?P<value>\d+\.\d+\.\d+)'> -->

```yaml
- repo: https://github.com/mennanov/blockwatch
  rev: v0.23.3  # Use latest release
  hooks:
    - id: blockwatch
```

<!-- </block> -->

Or use a local hook with an already-installed `blockwatch` (e.g. Homebrew):

```yaml
- repo: local
  hooks:
    - id: blockwatch
      name: blockwatch
      entry: bash -c 'diff=$(git diff --patch --cached --unified=0) || exit; if [ -z "$diff" ]; then exec blockwatch; fi; printf "%s\n" "$diff" | blockwatch --diff'
      language: system
      stages: [ pre-commit ]
      pass_filenames: false
```

- Saving `$diff` first makes a failed `git diff` abort the hook instead of piping a truncated diff.
- When nothing is staged (e.g. `pre-commit run --all-files`), it runs `blockwatch` without `--diff` (releases <= 0.8.1
  reject an empty `--diff`).
- `--unified=0` omits context lines to keep the diff small.

### Reading Suppressions From the Commit Message

`blockwatch-commit-msg` runs at `commit-msg` so it can read `blockwatch-suppress:` trailers via
[`--suppress-from`](cli.md#suppressing-from-a-file):

<!-- <block name="commit-msg-rev" same-as-pattern='rev: v(?P<value>\d+\.\d+\.\d+)'> -->

```yaml
- repo: https://github.com/mennanov/blockwatch
  rev: v0.23.3  # Use latest release
  hooks:
    - id: blockwatch-commit-msg
```

<!-- </block> -->

- Use `blockwatch` or `blockwatch-commit-msg`, not both (otherwise commits are checked twice).
- Install the `commit-msg` stage, or the hook silently won't run:

```shell
pre-commit install --hook-type commit-msg
```

```yaml
default_install_hook_types: [ pre-commit, commit-msg ]
```

- `blockwatch-commit-msg` rejects after you write the message. Reuse it with `git commit -e -F .git/COMMIT_EDITMSG`.

## Plain Git Hook

Write to `.git/hooks/pre-commit` and run `chmod +x`:

```bash
#!/bin/sh
if ! git diff --quiet; then
  echo 'blockwatch checks the files on disk, so stage or stash the unstaged changes first' >&2
  exit 1
fi
diff=$(git diff --patch --cached --unified=0) || exit
if [ -z "$diff" ]; then exec blockwatch; fi
printf '%s\n' "$diff" | blockwatch --diff
```

- Aborts on unstaged edits: `blockwatch` reads files on disk, not the index (`pre-commit` stashes unstaged changes
  automatically).
- Empty diff happens on `git commit --amend` with no new staged changes.

For commit-message suppressions, put this in `.git/hooks/commit-msg` (`$1` is the message file):

```bash
#!/bin/sh
if ! git diff --quiet; then
  echo 'blockwatch checks the files on disk, so stage or stash the unstaged changes first' >&2
  exit 1
fi
diff=$(git diff --patch --cached --unified=0) || exit
if [ -z "$diff" ]; then exec blockwatch --suppress-from "$1"; fi
printf '%s\n' "$diff" | blockwatch --diff --suppress-from "$1"
```

## GitHub Actions

```yaml
name: blockwatch
on:
  pull_request: { branches: [ main ] }
  push: { branches: [ main ] }
permissions: { contents: read }

jobs:
  blockwatch:
    runs-on: ubuntu-latest
    steps:
      - uses: mennanov/blockwatch-action@v1
        # Optional: set API key for check-ai
        # env: { BLOCKWATCH_AI_API_KEY: ${{ secrets.BLOCKWATCH_AI_API_KEY }} }
```

Scans every block with the PR or push diff. Set `only_changed: 'true'` to pass `--only-changed`.

### Pinning the action

`@v1` moves to each new v1 release. Pin to a commit in one of two ways:

**Lockfile (recommended):** keep `@v1` above and run from the repo root:

```shell
gh extension install github/gh-actions-lock
gh actions-lock
```

Rewrites `@v1` to the exact tag (e.g. `@v1.1.39`), writes commits to `.github/workflows/actions.lock` (including
transitive actions like `actions/checkout`), and lets Dependabot update both together
([GitHub docs](https://docs.github.com/en/actions/concepts/security/workflow-dependency-lockfiles)). Commit both files.

**Commit SHA (no lockfile):**

```yaml
- uses: mennanov/blockwatch-action@<commit SHA> # v1.1.39
```

Look up a tag's commit SHA:

```shell
git ls-remote https://github.com/mennanov/blockwatch-action refs/tags/v1.1.39
```

Dependabot and Renovate read the `# v1.1.39` comment to update SHA and version together.

## Diff Input

- `--diff` requires Git path prefixes and repo-relative paths (standard `git diff` produces both).
- Empty diff = no changes. Colorized or non-diff input fails; pass `--color=never` if color is forced on.
- `--no-prefix`, `diff.noprefix`, custom `diff.srcPrefix`/`diff.dstPrefix`, and `diff.relative` are rejected. Override
  global Git config with:

```shell
git diff --patch --unified=0 --default-prefix --no-relative | blockwatch --diff
```

See [Supported Diff Input](cli.md#supported-diff-input).

## Checking Only Changed Blocks

Use `--only-changed` when a full scan is too expensive:

- [`check-ai`](validators/check-ai.md) (one API call per block in scope).
- [`check-lua`](validators/check-lua.md) scripts with I/O or network calls.
- Very large repositories.

Pre-commit hook:

```yaml
  hooks:
    - id: blockwatch
      args: [ --only-changed ]
```

In a local or plain git hook, add `--only-changed` after `--diff`.

- `--only-changed` misses breaks in untouched files. To keep full scans for everything except `check-ai`, run twice:
  `-d check-ai`, then `--only-changed -e check-ai`.
- Bare `blockwatch` (no `--diff`) scans all blocks but skips diff-only rules like [`affects`](validators/affects.md).
  `--verbosity summary` shows how many blocks carry diff-only rules.

## Suppressing Violations From a Job

Pass violation [addresses](cli.md#the-address-of-a-violation) to `--suppress` (repeatable) to exclude them from the
exit code:

```shell
blockwatch \
  --suppress docs/cli.md:cli-docs:keep-sorted \
  --suppress src/lib.rs:languages:line-count
```

- Dropping trailing segments widens scope (`--suppress vendor/generated.py` suppresses the whole file).
- Suppressed violations stay in output with `"suppressed": true` (and `"suppressions": [{"kind": "external"}]` in
  [SARIF](cli.md#sarif-output)).
- Stateless: pass the list on every run (workflow var or file). Unmatched addresses are ignored, so renames don't break
  CI.

Or read `blockwatch-suppress: ADDRESS` trailers from commit messages via `--suppress-from <FILE>`:

```shell
git log --format=%B "$BASE..$HEAD" > msgs
git diff --patch "$BASE...$HEAD" | blockwatch --diff --suppress-from msgs
```

- PR authors control PR commit messages and can suppress their own violations. Use `--suppress-from` in CI only when PR
  authors are trusted; otherwise use `--suppress` in CI and `blockwatch-commit-msg` locally.

## GitHub Code Scanning

`--format sarif` writes a [SARIF log](cli.md#sarif-output) for GitHub PR annotations:

```yaml
name: blockwatch
on:
  pull_request: { branches: [ main ] }
  push: { branches: [ main ] }
permissions: { contents: read, security-events: write }

jobs:
  blockwatch:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - run: cargo install blockwatch
      - name: Check the blocks
        run: blockwatch --format sarif 2> blockwatch.sarif
      - name: Upload the results
        # The check step exits non-zero on a violation, which is the point; the log still has to be
        # uploaded, or the annotations never appear.
        if: always()
        uses: github/codeql-action/upload-sarif@v3
        with: { sarif_file: blockwatch.sarif }
```

- `security-events: write` is required to upload SARIF.
- Clean runs write an empty SARIF log so upload succeeds and closes old alerts.
- Run errors (exit `2`, e.g. bad tag or missing API key) write to stderr (`blockwatch.sarif`), so upload rejects the
  file while the check step logs the actual error.

## Security: Sandboxing Fork Pull Requests

Fork PRs can edit Lua scripts run by [`check-lua`](validators/check-lua.md) or trigger
[`check-ai`](validators/check-ai.md). Sandbox untrusted PRs:

```yaml
jobs:
  blockwatch:
    runs-on: ubuntu-latest
    env:
      # Trusted if run on push or PR from internal branch
      TRUSTED: ${{ github.event_name == 'push' || github.event.pull_request.head.repo.full_name == github.repository }}
    steps:
      - uses: mennanov/blockwatch-action@v1
        env:
          BLOCKWATCH_LUA_MODE: ${{ env.TRUSTED == 'true' && 'safe' || 'sandboxed' }}
          BLOCKWATCH_AI_API_KEY: ${{ env.TRUSTED == 'true' && secrets.BLOCKWATCH_AI_API_KEY || '' }}
```

`BLOCKWATCH_LUA_MODE=sandboxed` blocks OS/filesystem access in Lua and omits `BLOCKWATCH_AI_API_KEY`.

### A validator that cannot run fails the check

Sandboxing restricts capabilities; it doesn't skip validators:

| Situation                                                              | Result                                                           |
|------------------------------------------------------------------------|------------------------------------------------------------------|
| `check-ai` and the API key is empty or rejected                        | the run stops with an error, exit code `2`                       |
| a `check-lua` script calls `os` or `io` under `sandboxed`              | the run stops with an error, exit code `2`                       |
| a `check-lua` script checks for `os`/`io` itself and returns a message | a violation, exit code `1`, which looks like a real rule failure |

Disable I/O validators on untrusted PRs to avoid red checks on unrelated changes:

```yaml
jobs:
  blockwatch:
    runs-on: ubuntu-latest
    env:
      TRUSTED: ${{ github.event_name == 'push' || github.event.pull_request.head.repo.full_name == github.repository }}
    steps:
      - uses: mennanov/blockwatch-action@v1
        env:
          BLOCKWATCH_LUA_MODE: ${{ env.TRUSTED == 'true' && 'safe' || 'sandboxed' }}
          BLOCKWATCH_AI_API_KEY: ${{ env.TRUSTED == 'true' && secrets.BLOCKWATCH_AI_API_KEY || '' }}
        with:
          # Untrusted runs disable I/O capable validators.
          disable: ${{ env.TRUSTED == 'true' && '' || 'check-ai,check-lua' }}
```

`--verbosity summary` shows how many blocks were not checked.

---

[← Return to README](../README.md)
