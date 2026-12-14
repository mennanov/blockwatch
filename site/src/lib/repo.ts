// Facts for the landing page, read from the repository at build time. The page shows the same list of languages,
// validators, examples and version as the README, the examples index and Cargo.toml, with no copy to keep in sync by
// hand.

// A `?raw` import, not a file read, because the bundled page no longer sits next to this file.
import readme from '../../../README.md?raw';
import cargoToml from '../../../Cargo.toml?raw';
// Its links point at other files in docs/examples/, such as `ai-agents.md#size-limits`.
import examplesIndex from '../../../docs/examples/README.md?raw';

/** Returns the README text between the start tag of the block `name` and the next end tag. Throws if it is missing. */
function readmeBlock(name: string): string {
	const start = readme.indexOf(`<block name="${name}"`);
	if (start === -1) {
		throw new Error(`README.md has no block "${name}"`);
	}
	const end = readme.indexOf('</block>', start);
	return readme.slice(readme.indexOf('\n', start) + 1, end);
}

/** The license in Cargo.toml, such as `MIT`. */
export const license = cargoToml.match(/^license = "([^"]+)"/m)![1];

/** The blockwatch version in Cargo.toml, such as `0.18.0`. */
export const version = cargoToml.match(/^version = "([^"]+)"/m)![1];

/**
 * The languages in the README's supported-languages list, in the README's order. Each is the name only, such as
 * `Python`, without the extensions in parentheses.
 */
export const languages: string[] = [...readmeBlock('supported-grammar').matchAll(/^- (.+?)(?: \(|$)/gm)].map(
	(match) => match[1],
);

/** One row of the README's validator table. */
export interface Validator {
	name: string;
	description: string;
}

/** The validators in the README's table, in the README's order. */
export const validators: Validator[] = [
	...readmeBlock('available-validators').matchAll(/^\|\s*\[`([a-z-]+)`\]\([^)]*\)\s*\|\s*([^|]+?)\s*\|/gm),
].map((match) => ({ name: match[1], description: match[2] }));

/** Returns the text inside the first fenced code block in `markdown`. Throws if there is none. */
function codeIn(markdown: string): string {
	const code = markdown.match(/```\w*\n([\s\S]*?)\n```/);
	if (!code) {
		throw new Error(`README.md: no code block in:\n${markdown}`);
	}
	return code[1];
}

/** The prompt that the README tells users to paste into their coding agent. */
export const agentPrompt = codeIn(readmeBlock('agent-prompt')).replace(/\n/g, ' ');

/** A way to install blockwatch, from the README's install commands. */
export interface Install {
	/** A short name for the tab, such as `Homebrew`. */
	label: string;
	command: string;
}

// The README explains each command in a comment line, too long for a tab. The tab name comes from the program the
// command runs instead.
const installLabels: Record<string, string> = {
	brew: 'Homebrew',
	curl: 'Shell',
	powershell: 'Windows',
	pipx: 'Python',
	cargo: 'Cargo',
};

/**
 * The install commands in the README, in the README's order, without their comments. Throws for a command whose
 * program has no tab name.
 */
export const installs: Install[] = codeIn(readmeBlock('install'))
	.split('\n')
	.filter((line) => line !== '' && !line.startsWith('#'))
	.map((line) => {
		const command = line.replace(/\s+# .*$/, '');
		const label = installLabels[command.split(' ')[0]];
		if (!label) {
			throw new Error(`README.md: no tab name for the install command "${command}", add one in src/lib/repo.ts`);
		}
		return { label, command };
	});


/** Turns a link in docs/examples/README.md, such as `versions.md#supported-versions`, into its URL on the site. */
function exampleUrl(link: string): string {
	return '/docs/examples/' + link.replace(/\.md(?=#|$)/, '/');
}

/** Escapes `text` for HTML and turns each `code` span in it into a code element. */
function inlineCode(text: string): string {
	const escaped = text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
	return escaped.replace(/`([^`]+)`/g, '<code>$1</code>');
}

/** An example page from the examples index, with its HTML ready to show. */
export interface ExamplePage {
	/** The page title as HTML. */
	title: string;
	url: string;
	/** The bug of each example in the page's own table, as HTML, in the page's order. */
	bugs: string[];
}

const exampleFiles: Record<string, string> = import.meta.glob('../../../docs/examples/*.md', {
	query: '?raw',
	import: 'default',
	eager: true,
});

/**
 * Returns the Bug column of the table at the top of the example page `file`, such as `versions.md`, as HTML. Each row
 * there links an example on the same page. Throws if the page is missing or has no such rows.
 */
function pageBugs(file: string): string[] {
	const page = exampleFiles[`../../../docs/examples/${file}`];
	if (page === undefined) {
		throw new Error(`docs/examples/README.md links ${file}, which doesn't exist`);
	}
	const bugs = [...page.matchAll(/^\|\s*\[[^\]]+\]\(#[^)]+\)\s*\|\s*(.+?)\s*\|/gm)].map((match) => inlineCode(match[1]));
	if (bugs.length === 0) {
		throw new Error(`docs/examples/${file}: no table of examples, update the pattern in src/lib/repo.ts`);
	}
	return bugs;
}

/**
 * The example pages in the first table of the examples index, in its order. Throws if the table has no rows, which
 * means it moved or changed its shape.
 */
export const examplePages: ExamplePage[] = [
	...examplesIndex.matchAll(/^\|\s*\[([^\]]+)\]\(([a-z-]+\.md)\)\s*\|/gm),
].map((match) => ({ title: inlineCode(match[1]), url: exampleUrl(match[2]), bugs: pageBugs(match[2]) }));
if (examplePages.length === 0) {
	throw new Error('docs/examples/README.md: no table of example pages, update the pattern in src/lib/repo.ts');
}
