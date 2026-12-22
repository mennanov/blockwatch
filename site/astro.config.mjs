// @ts-check
import { defineConfig } from 'astro/config';
import path from 'node:path';
import sitemap from '@astrojs/sitemap';
import starlight from '@astrojs/starlight';
import { lastChanged } from './scripts/last-changed.mjs';
import { sourcePaths, syncDocs } from './scripts/sync-docs.mjs';
import { umamiScript } from './src/lib/analytics.mjs';
import { ogImageAlt, pageMeta, repoUrl, sidebar, siteDescription, siteTitle, siteUrl } from './src/lib/sidebar.mjs';

const starlightSidebar = sidebar.map(({ label, items }) => ({
	label,
	items: items.map(({ label: itemLabel, slug }) => ({ label: itemLabel, slug })),
}));

/**
 * Copies the repository's docs into Starlight's content folder before each build and dev server start. In dev, it
 * copies them again when a file in docs/ or the README changes, so an edit to docs/cli.md shows up without a restart.
 * Fails if a page is missing from the sidebar, or if the sidebar lists a page that no longer exists.
 *
 * @returns {import('astro').AstroIntegration}
 */
function repositoryDocs() {
	const sync = async () => {
		const pages = await syncDocs(pageMeta);
		const missing = [...pages].filter(([, page]) => !pageMeta.has(page.slug)).map(([source]) => source);
		if (missing.length > 0) {
			throw new Error(`add these docs to the sidebar in site/src/lib/sidebar.mjs: ${missing.join(', ')}`);
		}
		const knownSlugs = new Set([...pages.values()].map((page) => page.slug));
		const extra = [...pageMeta.keys()].filter((slug) => !knownSlugs.has(slug));
		if (extra.length > 0) {
			throw new Error(`remove missing docs from the sidebar in site/src/lib/sidebar.mjs: ${extra.join(', ')}`);
		}
	};
	return {
		name: 'repository-docs',
		hooks: {
			'astro:config:setup': sync,
			'astro:server:setup': ({ server, logger }) => {
				const [readme, docsDir] = sourcePaths();
				server.watcher.add([readme, docsDir]);
				const onChange = async (file) => {
					if (file === readme || (file.startsWith(docsDir + path.sep) && file.endsWith('.md'))) {
						try {
							await sync();
							logger.info(`copied the docs again after a change to ${file}`);
						} catch (error) {
							logger.error(error.message);
						}
					}
				};
				for (const event of ['add', 'change', 'unlink']) {
					server.watcher.on(event, onChange);
				}
			},
		},
	};
}

const ogImage = new URL('/social-preview.png', siteUrl).href;

export default defineConfig({
	site: siteUrl,
	integrations: [
		repositoryDocs(),
		sitemap({
			serialize: async (item) => ({ ...item, lastmod: await lastChanged(new URL(item.url).pathname) }),
		}),
		starlight({
			title: siteTitle,
			description: siteDescription,
			logo: { src: './src/assets/logo.svg', replacesTitle: false },
			favicon: '/favicon.svg',
			components: {
				Head: './src/components/Head.astro',
			},
			head: [
				{ tag: 'script', attrs: umamiScript },
				{ tag: 'meta', attrs: { property: 'og:image', content: ogImage } },
				{ tag: 'meta', attrs: { property: 'og:image:width', content: '1200' } },
				{ tag: 'meta', attrs: { property: 'og:image:height', content: '630' } },
				{ tag: 'meta', attrs: { property: 'og:image:alt', content: ogImageAlt } },
				{ tag: 'link', attrs: { rel: 'icon', href: '/favicon.png', type: 'image/png', sizes: '192x192' } },
			],
			social: [{ icon: 'github', label: 'GitHub', href: repoUrl }],
			customCss: ['./src/styles/theme.css'],
			expressiveCode: {
				shiki: {
					// Shiki doesn't bundle a go.mod grammar, so fall back to Go highlighting instead of plain text.
					langAlias: { 'go-mod': 'go' },
				},
			},
			sidebar: starlightSidebar,
		}),
	],
});
