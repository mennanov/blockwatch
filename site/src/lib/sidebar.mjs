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
				description: 'What blockwatch is, how blocks work, install commands, and supported languages.',
			},
			{
				label: 'AI agents',
				slug: 'docs/agents',
				seoTitle: 'Annotate codebases with AI coding agents',
				description: 'How coding agents add and check rules with blockwatch skill.',
			},
			{
				label: 'CI and Git hooks',
				slug: 'docs/ci',
				seoTitle: 'Run blockwatch in pre-commit hooks and GitHub Actions',
				description: 'Run blockwatch in pre-commit hooks, GitHub Actions, and other CI pipelines.',
			},
			{
				label: 'Comparisons',
				slug: 'docs/comparisons',
				seoTitle: 'Compare with IfChange, keep-sorted & doc-drift linters',
				description: 'How blockwatch compares to LINT.IfChange/ThenChange tools, Google keep-sorted, and doc-drift linters.',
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
				description: 'Index of drift and hygiene rules across languages and config formats.',
			},
			{
				label: 'Versions and dependencies',
				slug: 'docs/examples/versions',
				seoTitle: 'Keep Dockerfiles, CI, and package versions in sync',
				description: 'Keep language versions, MSRV, tool versions, and paired dependencies aligned.',
			},
			{
				label: 'Docs',
				slug: 'docs/examples/docs',
				seoTitle: 'Prevent documentation drift and doc rot in CI',
				description: 'Prevent documentation drift: keep CLI flags, enums, props, changelogs, and screenshots in sync with code.',
			},
			{
				label: 'Shared values',
				slug: 'docs/examples/shared-values',
				seoTitle: 'Keep shared constants and config values in sync',
				description: 'Keep constants, frontend/backend types, Tauri commands, and timeouts aligned.',
			},
			{
				label: 'Instructions for AI agents',
				slug: 'docs/examples/ai-agents',
				seoTitle: 'Keep AGENTS.md and CLAUDE.md in sync',
				description: 'Bound instruction file sizes and keep AGENTS.md, CLAUDE.md, and folder maps up to date.',
			},
			{
				label: 'Environment variables',
				slug: 'docs/examples/environment-variables',
				seoTitle: 'Keep .env.example, Dockerfiles, and code in sync',
				description: 'Keep .env.example, Compose files, Dockerfiles, and config docs matched to code.',
			},
			{
				label: 'Translations',
				slug: 'docs/examples/translations',
				seoTitle: 'Keep i18n locale keys and translations in sync',
				description: 'Keep locale keys, placeholders, configured locale lists, and translated READMEs in sync.',
			},
			{
				label: 'Lists and registries',
				slug: 'docs/examples/lists',
				seoTitle: 'Keep module lists and registries sorted and in sync',
				description: 'Match module lists and registries to disk, and keep package or linter lists sorted and unique.',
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
				description: 'Tag syntax, severity levels, and overview of all built-in validators.',
			},
			{
				label: 'affects',
				slug: 'docs/validators/affects',
				seoTitle: 'affects — open-source LINT.IfChange / ThenChange',
				description: 'Fail --diff when a block changes without its linked targets (like LINT.IfChange / ThenChange).',
			},
			{
				label: 'same-as',
				slug: 'docs/validators/same-as',
				seoTitle: 'same-as validator — keep values equal across files',
				description: 'Require two or more blocks, files, symbols, or path globs to hold the same values.',
			},
			{
				label: 'keep-sorted',
				slug: 'docs/validators/keep-sorted',
				seoTitle: 'keep-sorted validator — keep lists sorted in CI',
				description: 'Keep lines or extracted values sorted in ascending or descending order.',
			},
			{
				label: 'keep-unique',
				slug: 'docs/validators/keep-unique',
				seoTitle: 'keep-unique validator — prevent duplicate entries',
				description: 'Reject duplicate lines or duplicate regex captures inside a block.',
			},
			{
				label: 'line-pattern',
				slug: 'docs/validators/line-pattern',
				seoTitle: 'line-pattern validator — enforce regex rules per line',
				description: 'Require or forbid a regex match on every non-blank line in a block.',
			},
			{
				label: 'line-count',
				slug: 'docs/validators/line-count',
				seoTitle: 'line-count validator — cap block and file line counts',
				description: 'Bound the number of non-blank or matching lines in a block.',
			},
			{
				label: 'check-ai',
				slug: 'docs/validators/check-ai',
				seoTitle: 'check-ai validator — check prose rules with an LLM',
				description: 'Check a block against a plain-English rule using an LLM.',
			},
			{
				label: 'check-lua',
				slug: 'docs/validators/check-lua',
				seoTitle: 'check-lua validator — custom Lua 5.4 lint rules',
				description: 'Run a custom Lua 5.4 validation script on a block.',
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
				description: 'Flags, subcommands, exit codes, JSON and SARIF output, suppression, and blockwatch.toml reference.',
			},
			{
				label: 'Symbols',
				slug: 'docs/symbols',
				seoTitle: 'Symbols — target constants, keys & Markdown headings',
				description: 'Point rules at constants, keys, types, and headings with RFC 6901 symbol paths.',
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
