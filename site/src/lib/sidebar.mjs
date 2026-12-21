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

/** Default site description for Starlight docs and metadata. */
export const siteDescription =
	'A linter for codebase hygiene and cross-file drift: keep code, docs and configs in sync.';

/**
 * Every published doc page, grouped as shown in the Starlight sidebar and in `/llms.txt`.
 *
 * The build fails if a Markdown file in `docs/` is missing here, or if a slug here has no file.
 *
 * @type {Array<{ label: string; items: Array<{ label: string; slug: string; description: string }> }>}
 */
export const sidebar = [
	{
		label: 'Start here',
		items: [
			{
				label: 'Overview',
				slug: 'docs',
				description: 'What blockwatch is, how blocks work, install commands, and supported languages.',
			},
			{
				label: 'AI agents',
				slug: 'docs/agents',
				description: 'How coding agents add and check rules with blockwatch skill.',
			},
			{
				label: 'CI and Git hooks',
				slug: 'docs/ci',
				description: 'Run blockwatch in pre-commit hooks, GitHub Actions, and other CI pipelines.',
			},
		],
	},
	{
		label: 'Examples',
		items: [
			{
				label: 'All examples',
				slug: 'docs/examples',
				description: 'Index of drift and hygiene rules across languages and config formats.',
			},
			{
				label: 'Versions and dependencies',
				slug: 'docs/examples/versions',
				description: 'Keep language versions, MSRV, tool versions, and paired dependencies aligned.',
			},
			{
				label: 'Docs',
				slug: 'docs/examples/docs',
				description: 'Keep CLI flags, enum values, component props, changelogs, and screenshots in sync with code.',
			},
			{
				label: 'Shared values',
				slug: 'docs/examples/shared-values',
				description: 'Keep constants, frontend/backend types, Tauri commands, and timeouts aligned.',
			},
			{
				label: 'Instructions for AI agents',
				slug: 'docs/examples/ai-agents',
				description: 'Bound instruction file sizes and keep AGENTS.md, CLAUDE.md, and folder maps up to date.',
			},
			{
				label: 'Environment variables',
				slug: 'docs/examples/environment-variables',
				description: 'Keep .env.example, Compose files, Dockerfiles, and config docs matched to code.',
			},
			{
				label: 'Translations',
				slug: 'docs/examples/translations',
				description: 'Keep locale keys, placeholders, configured locale lists, and translated READMEs in sync.',
			},
			{
				label: 'Lists and registries',
				slug: 'docs/examples/lists',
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
				description: 'Tag syntax, severity levels, and overview of all built-in validators.',
			},
			{
				label: 'affects',
				slug: 'docs/validators/affects',
				description: 'Fail --diff when a block changes without its linked targets changing too.',
			},
			{
				label: 'same-as',
				slug: 'docs/validators/same-as',
				description: 'Require two or more blocks, files, symbols, or path globs to hold the same values.',
			},
			{
				label: 'keep-sorted',
				slug: 'docs/validators/keep-sorted',
				description: 'Keep lines or extracted values sorted in ascending or descending order.',
			},
			{
				label: 'keep-unique',
				slug: 'docs/validators/keep-unique',
				description: 'Reject duplicate lines or duplicate regex captures inside a block.',
			},
			{
				label: 'line-pattern',
				slug: 'docs/validators/line-pattern',
				description: 'Require or forbid a regex match on every non-blank line in a block.',
			},
			{
				label: 'line-count',
				slug: 'docs/validators/line-count',
				description: 'Bound the number of non-blank or matching lines in a block.',
			},
			{
				label: 'check-ai',
				slug: 'docs/validators/check-ai',
				description: 'Check a block against a plain-English rule using an LLM.',
			},
			{
				label: 'check-lua',
				slug: 'docs/validators/check-lua',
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
				description: 'Flags, subcommands, exit codes, JSON and SARIF output, suppression, and blockwatch.toml reference.',
			},
			{
				label: 'Symbols',
				slug: 'docs/symbols',
				description: 'Point rules at constants, keys, types, and headings with RFC 6901 symbol paths.',
			},
		],
	},
];
