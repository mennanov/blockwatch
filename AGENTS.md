# AGENTS.md

blockwatch is a linter written in Rust. It works with any language. Rules are `<block ...>` tags inside code comments.
`CLAUDE.md` is a symlink to this file, because Claude Code only reads `CLAUDE.md`.

Every rule below says why it exists. Use the reason to decide the cases the rule doesn't cover. When a rule gets in
your way, ask the human. Don't work around it.

## Commands

```shell
pre-commit run --all-files               # fmt, clippy, docs, tests, markdownlint, and this repository's own blocks
cargo llvm-cov                           # tests with coverage
cargo mutants --in-diff <(git diff HEAD) # mutation-test the uncommitted changes, in a copy of the repository
cargo run                                # check this repository's own blocks
cargo run -- list '<path or glob>'       # print the blocks parsed from matching files, as JSON
```

## Ask the human

- Ask when the task is unclear, and before a change that affects UX, security or performance. Describe the problem,
  list the options, and let the human choose. These are the human's decisions.
- Stop and ask as soon as a fix starts to look complicated. A complicated workaround usually means the plan is wrong.
- Never commit on your own. A human reviews every change first. When asked to commit, commit on the current branch.
  Write a title and one to three sentences. Don't list what the diff changed. The diff already shows that.

## Design

- For Rust naming and idioms not listed below, follow the
  [Rust API Guidelines](https://rust-lang.github.io/api-guidelines/) and
  [Rust Design Patterns](https://rust-unofficial.github.io/patterns/intro.html) where they fit a binary crate.
- Write the simplest code that does the job. Don't add a helper, an accessor, a type alias or a test whose only payoff
  is slightly nicer output or a rare edge case. Reword the message to fit the simple code instead. For example, join a
  list with `", "` rather than write a helper that prints "a, b or c". Every extra line is code someone must read and
  keep working.
- Don't aim for the smallest diff. When you change code, refactor the code around the change if the result is clearer or
  faster. Judge the final code as if you wrote it from scratch today. Code bolted onto an old shape does the same work
  twice, and the reader has to work out why. For example, extend the loop that builds a list rather than add a second
  loop that filters it. Ask first when the refactoring reaches past the code your change touches.
- Make failures loud. When a value can't be computed, or an input can't be handled as asked, return an error that says
  the cause and, where possible, the fix. Never fall back to a default, and never skip a bad input with only a
  warning. Users don't notice warnings, so a silent fallback gives a wrong result that looks right. Output may be empty
  or zero when that is the true result.
- Return typed error enums from core code and turn them into messages at the boundary. Keep formatting inputs such as
  source text out of functions that only compute a result. Callers can then match on the cause, and tests can check
  variants instead of substrings.
- Use `.first().expect("why it cannot be empty")` instead of `[0]` when a slice is guaranteed non-empty. A bare index
  panics with no reason if that assumption ever breaks.
- Handle an enum with an exhaustive `match`, never with `let ... else`, `if let` or `matches!`. Then the compiler
  makes you decide what each new variant does. Clippy's `wildcard_enum_match_arm` fails a `_` arm, but it doesn't
  see these three. `Option` and `Result` can't get new variants, so they are fine.
- A `match` on another crate's enum may end with `_` when no new variant could need another arm. Say why in an
  `#[expect(clippy::wildcard_enum_match_arm, reason = "...")]` on the function or statement that holds the `match`.
  Clippy ignores one on the arm.
- Never add a dependency loop, between the modules in `src/` or between the files of one module. If `a` uses `b`, then
  `b` must not use `a`, directly or through other files. Tests count too: a test may use only what its file's code may
  use. A `mod.rs` doesn't use an item it only re-exports. To break a loop, move the item that both sides need into its
  own file. A test stays next to the code it tests, though. If a test can't avoid the loop by calling its own file's
  code directly, leave the loop. A test far from its code is worse.
- Put each type and field where its concept lives. Don't tuck data into an unrelated struct or enum variant just
  because only one path sets it today. For example, a block's root belongs on `Block`, not inside `Declaration`, and
  symbol types belong in `symbols/`. A misplaced field forces unrelated code to unpack and carry it.
- Give a new feature its own file when it adds its own types, helpers and tests. Re-export only what other modules
  need from `mod.rs`. Keeping `mod.rs` small makes it clear where each piece of logic lives.
- Keep I/O and lookups out of constructors and comparison logic. Load or extract inputs first, then pass plain values
  into `new` and pure functions. Mixing I/O into a constructor hides side effects and makes the logic harder to reuse
  and test.
- Build values completely in one step, and avoid `bool` flag arguments. Prefer a named constructor or method (such as
  `Symbols::with_sequence_root` or `add_sequence_symbol`) over mutating a field after construction or passing a
  trailing `true`/`false`. Call sites read clearly, and fields stay private.
- Derive standard traits (`Copy`, `Clone`, `PartialEq`, `Eq`, `PartialOrd`, `Ord`, `Hash`) whenever they fit the type.
  Deriving `Ord` lets you sort values directly instead of calling `.to_string()`, and `Copy` lets small borrowed
  wrappers pass by value.
- Give each item the narrowest visibility that compiles: private, then `pub(super)`, then `pub(in crate::<module>)`,
  then `pub(crate)`. blockwatch is a program, not a library.
- Rename or move Rust symbols with a tool that understands Rust, such as rust-analyzer. Never use `sed`, `perl` or a
  bulk find-and-replace. Text replacement misses references and changes unrelated text.

## Tests

The goal is a test suite that fails when behavior changes. Running every line is not the goal.

- Write a failing test first. Check that it fails for the reason you expect.
- Grow the existing tests before you add a new one, for a feature and for a bug fix. First look for a test whose fixture
  or table can hold the new case. For example, a new kind of Rust symbol goes into the test that lists every symbol of
  one file. If no test fits because of how the tests are split, restructure them. Add a new test only for a rule that
  no existing test covers. A test per change piles up tests that overlap, and nobody can tell which one owns a rule.
- Find the inputs whose result your change changes, and test the edges of that group. A change can be right for the
  obvious input and wrong just next to it.
- Mutation-test each change with the `cargo mutants` command above. Never write your own script for it. A script takes
  time to write, and a broken one looks like a pass. One counted failed builds as caught mutants.
  - Run `git add -N <file>` on each new file first. `git diff` leaves out untracked files, so without it the run skips
    their code and still passes.
  - A `MISSED` mutant needs a test, or the code isn't needed. Some mutants can't change any result, such as `a - b` to
    `a + b` when only `% 2` reads it. Report those to the human, and don't write a test for them.
  - A `TIMEOUT` is usually a mutant that loops forever. Check that it is, and go on.
  - `cargo mutants` doesn't change literals, turn `..` into `..=`, drop one `|` alternative of a pattern, or remove a
    single statement. When your change depends on one of these, edit it by hand in a scratch copy with its own
    `target/`, and check that a test fails. Delete the copy right after. A `target/` takes gigabytes.
- Read the coverage report as questions. An uncovered branch is either a case worth testing or code worth deleting.
  Never add a test only to cover a line.
- Name tests `state_action_expected_result`. Put the most important tests first.
- Test one behavior per `#[test]` function. Don't pack passing, failing, and unrelated edge cases into one long test.
  When a test fails, its name should tell you which single rule broke without reading 50 lines of setup.
- Test each behavior in the layer that owns it. Test language-specific parsing in `src/languages/`, tree and path
  rules in `src/symbols/`, and comparison rules in `src/validators/`. Testing parser quirks in a validator hides
  which layer broke and duplicates coverage.
- Don't add `#[cfg(test)]` methods to production types just so tests can read private state. Test through the type's
  real methods instead, so tests check real behavior and don't add test-only API.
- Integration tests run the binary on fixture files checked into `tests/testdata/`, not temp files written inline in
  the test. Checked-in fixtures are easier to read and inspect when a test fails. Follow `tests/<validator>.rs`, and
  build the command with `common::cargo_bin_cmd!`. It passes an empty config, because `blockwatch.toml` skips
  `tests/testdata/`.

## Comments

- Explain why the code is written this way. Never describe what it does. The code shows that.
- Write for a reader who doesn't know today's task. Never refer to a plan, a stage or an issue.
- A doc comment says what the symbol is, what it takes and returns, the order of results, when a value can be missing,
  and when it errors or panics. It doesn't say how callers use it. Implementation details go in the body, next to the
  code.
- Update doc comments in the same change when behavior, defaults or failure cases change. A stale comment misleads
  readers more than a missing one.

## Writing style

This applies to everything you write: comments, `--help`, error messages, docs, `CHANGELOG.md`, commit messages and
chat.

- Use short sentences, one idea each, and everyday words. Each sentence must make sense on the first read.
- Say the concrete thing: the file, flag or value. Say what passes or fails, not a property like "order-insensitive".
- No jargon or formal framing, such as "hold for", "as opposed to" or "govern".
- Use an example or a table when it is shorter than the explanation.

| Hard to follow                                                                          | Easy to follow                                                                                   |
|-----------------------------------------------------------------------------------------|--------------------------------------------------------------------------------------------------|
| A file whose extension is a key is parsed as if its extension were the value.           | Maps an extension to a supported one. For example, `cu` to `cpp` makes `.cu` files parse as C++. |
| Validates the arguments that describe one run, as opposed to the project-wide settings. | Validates the flags that are not settings, such as `--format` and `--suppress`.                  |

## Traps in this repository

- **The repository lints itself.** Tag text in a source comment becomes a block, or fails the run as a malformed tag,
  even inside backticks. Describe a tag in words instead, such as "the start tag". Tag text is safe in a Rust string
  literal, and in Markdown outside `<!-- -->` and `[//]: #` comments. `cargo test` doesn't check these blocks, so run
  `cargo run`. When the commit hook fails, read the violation. It is usually a rule your change broke.
- **A block counts as changed only when the diff touches its content or its start tag.** If a rule such as `affects`
  didn't fire, check that first.
- **`src/skill.md`, `.agents/skills/blockwatch/SKILL.md` and `.claude-plugin/` ship to users.** They are not guidance
  for working here. `src/skill.md` must not hold block tags, because each project that saves the skill would parse
  them. Point a block at its headings instead, such as `src/skill.md#/blockwatch/Validator reference`.
- **A user-facing change gets a `CHANGELOG.md` entry** under `## [Unreleased]`, in the same commit. It becomes the
  release notes. Refactors, tests and CI changes get no entry.
- **`.github/workflows/release.yml` is generated.** Change `dist-workspace.toml`, then run `dist generate`. After
  changing any workflow, run `gh actions-lock`, or GitHub refuses to start it.
