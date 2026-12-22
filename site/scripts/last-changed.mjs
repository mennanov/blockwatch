// Finds when each page last changed, for the sitemap.

import { execFileSync } from 'node:child_process';
import { listPages, repoRoot } from './sync-docs.mjs';

/** The files with the landing page's text. */
const landingSources = ['site/src/pages/index.astro', 'README.md'];

/** Runs git in the repository and returns what it prints, without the final line break. */
function git(...args) {
	return execFileSync('git', args, { cwd: repoRoot, encoding: 'utf8' }).trim();
}

/**
 * Returns the date of the last commit that changed the page at `pathname`, such as `/docs/cli/`, in ISO 8601 format.
 * Returns `undefined` when the page's file is not committed yet. Throws when no file makes that page, and in a shallow
 * clone.
 *
 * @param {string} pathname
 * @returns {Promise<string | undefined>}
 */
export async function lastChanged(pathname) {
	// A shallow clone has no older commits, so git would give the newest commit's date for every page.
	if (git('rev-parse', '--is-shallow-repository') === 'true') {
		throw new Error('the sitemap needs the full Git history, run `git fetch --unshallow` first');
	}
	const slug = pathname.replace(/^\/|\/$/g, '');
	const docSources = [...(await listPages())].filter(([, page]) => page.slug === slug).map(([source]) => source);
	const sources = slug === '' ? landingSources : docSources;
	if (sources.length === 0) {
		throw new Error(`no source file for ${pathname}, add it in site/scripts/last-changed.mjs`);
	}
	return git('log', '-1', '--format=%cI', '--', ...sources) || undefined;
}
