// @ts-check

/** The live site's origin. */
export const siteUrl = 'https://blockwatch.sh';

/** The GitHub repository URL. */
export const repoUrl = 'https://github.com/mennanov/blockwatch';

/** The crates.io package URL. */
export const cratesUrl = 'https://crates.io/crates/blockwatch';

/** The PyPI package URL. */
export const pypiUrl = 'https://pypi.org/project/blockwatch-cli/';

/** Alt text for the social link preview image. */
export const ogImageAlt = 'blockwatch catching a mismatched port between settings.py and Dockerfile on git commit';

/** The site title used by Starlight and doc `<title>` suffixes. */
export const siteTitle = 'blockwatch';

/** Default site description for Starlight docs and metadata. */
export const siteDescription =
	'Cross-file drift checker and codebase hygiene linter: keep code, docs, and configs in sync.';

/**
 * Every published doc page, grouped as shown in the Starlight sidebar and in `/llms.txt`.
 *
 * The build fails if a Markdown file in `docs/` is missing here, or if a slug here has no file.
 *
 * @type {Array<{ label: string; items: Array<{ label: string; slug: string; seoTitle: string; description: string }> }>}
 */
export const sidebar = [
	{
		label: 'Start here',
		items: [
			{
				label: 'Overview',
				slug: 'docs',
				seoTitle: 'Cross-file drift checker overview and quick start',
				description: 'Learn how blockwatch keeps code, docs and configs in sync: write your first rule, install the CLI, and see the supported languages and validators.',
			},
			{
				label: 'AI agents',
				slug: 'docs/agents',
				seoTitle: 'Annotate codebases with AI coding agents',
				description: 'Let Claude Code, Cursor, Copilot or Codex add blockwatch rules to your codebase with the built-in agent skill, then check every later change in CI.',
			},
			{
				label: 'CI and Git hooks',
				slug: 'docs/ci',
				seoTitle: 'Run blockwatch in pre-commit hooks and GitHub Actions',
				description: 'Run blockwatch in pre-commit, a plain Git hook or GitHub Actions. Check only changed blocks, upload SARIF, and run safely on fork pull requests.',
			},
			{
				label: 'Comparisons',
				slug: 'docs/comparisons',
				seoTitle: 'Compare with IfChange, keep-sorted & doc-drift linters',
				description: "How blockwatch compares to LINT.IfChange / ThenChange linters, Google's keep-sorted, doc-drift checkers and AI review bots, and when to pick each one.",
			},
		],
	},
	{
		label: 'Examples',
		items: [
			{
				label: 'All examples',
				slug: 'docs/examples',
				seoTitle: 'Cross-file drift and codebase hygiene examples',
				description: 'Copy-paste rules that catch drift between code, docs and configs: versions, CLI flags, shared constants, env vars, translations and sorted lists.',
			},
			{
				label: 'Versions and dependencies',
				slug: 'docs/examples/versions',
				seoTitle: 'Keep Dockerfiles, CI, and package versions in sync',
				description: 'Fail CI when go.mod, Dockerfile, Makefile and README disagree on a version. Rules for language versions, MSRV, tool versions and paired packages.',
			},
			{
				label: 'Docs',
				slug: 'docs/examples/docs',
				seoTitle: 'Prevent documentation drift and doc rot in CI',
				description: 'Catch documentation drift in CI. Copy-paste rules that keep CLI flags, enum values, component props, changelogs and screenshots in sync with code.',
			},
			{
				label: 'Shared values',
				slug: 'docs/examples/shared-values',
				seoTitle: 'Keep shared constants and config values in sync',
				description: 'Keep constants, timeouts and types equal across languages: Go and TypeScript limits, Kubernetes grace periods, API types and Tauri commands.',
			},
			{
				label: 'Instructions for AI agents',
				slug: 'docs/examples/ai-agents',
				seoTitle: 'Keep AGENTS.md and CLAUDE.md in sync',
				description: 'Keep AGENTS.md and CLAUDE.md in sync, match folder maps to the folders on disk, and cap the length of instruction and skill files in CI.',
			},
			{
				label: 'Environment variables',
				slug: 'docs/examples/environment-variables',
				seoTitle: 'Keep .env.example, Dockerfiles, and code in sync',
				description: 'Fail CI when .env.example, compose.yaml, a Dockerfile or the config docs miss a variable that your code reads. Copy-paste rules with examples.',
			},
			{
				label: 'Translations',
				slug: 'docs/examples/translations',
				seoTitle: 'Keep i18n locale keys and translations in sync',
				description: 'Find missing locale keys, broken placeholders and unlisted languages in CI, and keep the install commands in translated READMEs up to date.',
			},
			{
				label: 'Lists and registries',
				slug: 'docs/examples/lists',
				seoTitle: 'Keep module lists and registries sorted and in sync',
				description: 'Find modules missing from go.work and plugins missing from a registry, and keep apt-get packages and linter lists sorted with no duplicates.',
			},
		],
	},
	{
		label: 'Validators',
		items: [
			{
				label: 'All validators',
				slug: 'docs/validators',
				seoTitle: 'Built-in drift and hygiene validators',
				description: 'Compare the built-in blockwatch validators and pick the right one. Covers tag syntax, severity levels, and how to combine rules on one block.',
			},
			{
				label: 'affects',
				slug: 'docs/validators/affects',
				seoTitle: 'affects — open-source LINT.IfChange / ThenChange',
				description: 'Fail a commit or pull request when code changes but the linked docs, config or tests do not. An open-source take on LINT.IfChange / ThenChange.',
			},
			{
				label: 'same-as',
				slug: 'docs/validators/same-as',
				seoTitle: 'same-as validator — keep values equal across files',
				description: 'Check that a version, port, constant or list has the same value in every file that repeats it. Compare blocks, symbols, whole files or path globs.',
			},
			{
				label: 'keep-sorted',
				slug: 'docs/validators/keep-sorted',
				seoTitle: 'keep-sorted validator — keep lists sorted in CI',
				description: 'Check in pre-commit or CI that a list stays sorted, in any supported language. Supports regex sort keys, numeric order and descending order.',
			},
			{
				label: 'keep-unique',
				slug: 'docs/validators/keep-unique',
				seoTitle: 'keep-unique validator — prevent duplicate entries',
				description: 'Fail CI when a list has a duplicate entry, such as a repeated ID, route name or allowlist item. Compare whole lines or only the part a regex picks.',
			},
			{
				label: 'line-pattern',
				slug: 'docs/validators/line-pattern',
				seoTitle: 'line-pattern validator — enforce regex rules per line',
				description: 'Require every line in a block to match a regex, or forbid lines that match one. Catches malformed slugs, versions and env var names in any file.',
			},
			{
				label: 'line-count',
				slug: 'docs/validators/line-count',
				seoTitle: 'line-count validator — cap block and file line counts',
				description: 'Set a minimum, maximum or exact number of lines for a block or a whole file. Stops files such as CLAUDE.md from growing past a limit.',
			},
			{
				label: 'check-ai',
				slug: 'docs/validators/check-ai',
				seoTitle: 'check-ai validator — check prose rules with an LLM',
				description: 'Check code or prose against a plain-English rule with an LLM, for conditions a regex cannot express. Runs only on the blocks you add it to.',
			},
			{
				label: 'check-lua',
				slug: 'docs/validators/check-lua',
				seoTitle: 'check-lua validator — custom Lua 5.4 lint rules',
				description: 'Write your own lint rule as a short Lua 5.4 script and run it on any block. Covers the script API, timeouts and sandbox modes.',
			},
		],
	},
	{
		label: 'Reference',
		items: [
			{
				label: 'CLI and config file',
				slug: 'docs/cli',
				seoTitle: 'CLI flags, exit codes, SARIF & config reference',
				description: 'Every blockwatch flag, subcommand and exit code, plus the blockwatch.toml settings, JSON and SARIF output, block filters and suppressions.',
			},
			{
				label: 'Symbols',
				slug: 'docs/symbols',
				seoTitle: 'Symbols — target constants, keys & Markdown headings',
				description: 'Point a rule at one constant, JSON or YAML key, type or Markdown heading, with no tags around it. Symbol path syntax for every supported language.',
			},
		],
	},
];

/** Per-slug metadata shared by Starlight config, `sync-docs.mjs`, and `Head.astro`. */
export const pageMeta = new Map(
	sidebar.flatMap((group) =>
		group.items.map((item) => [item.slug, { description: item.description, seoTitle: item.seoTitle }]),
	),
);
