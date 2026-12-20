import type { APIRoute } from 'astro';
import { languages } from '../lib/repo';
import { repoUrl, sidebar, siteDescription } from '../lib/sidebar.mjs';

export const GET: APIRoute = ({ site }) => {
	if (!site) {
		throw new Error('site must be set in site/astro.config.mjs to build /llms.txt');
	}

	const sections = sidebar.map((group) => {
		const links = group.items.map((item) => {
			const url = new URL(`/${item.slug}/`, site).href;
			return `- [${item.label}](${url}): ${item.description}`;
		});
		return `## ${group.label}\n\n${links.join('\n')}`;
	});

	const body = [
		'# blockwatch',
		'',
		`> ${siteDescription} Supports ${languages.length} languages, runs locally as a single binary on commit or in CI, and ships a built-in agent skill.`,
		'',
		'Rules live in `<block ...>` comments inside source files or in `blockwatch.toml` for files without comments. Built-in validators run offline using tree-sitter parsing and RFC 6901 symbol paths.',
		'',
		'For coding agents annotating a repository, run `blockwatch skill` (or `uvx --from blockwatch-cli blockwatch skill`) to read the full instructions for the installed version.',
		'',
		...sections.flatMap((section) => [section, '']),
		'## Optional',
		'',
		`- [Source repository](${repoUrl}): Rust source code, issues, and releases.`,
		`- [Agent skill source](${repoUrl}/blob/main/src/skill.md): Raw Markdown instructions printed by \`blockwatch skill\`.`,
		`- [Changelog](${repoUrl}/blob/main/CHANGELOG.md): Release history.`,
		'',
	].join('\n');

	return new Response(body, {
		headers: { 'Content-Type': 'text/plain; charset=utf-8' },
	});
};
