import { cratesUrl, pypiUrl, repoUrl } from './sidebar.mjs';

export interface FaqItem {
	q: string;
	a: string;
}

const sectionNames: Record<string, string> = {
	docs: 'Docs',
	'docs/examples': 'Examples',
	'docs/validators': 'Validators',
};

/** Strips inline HTML tags and decodes basic entities so FAQ answers serialize as plain text. */
function stripHtml(html: string): string {
	return html
		.replace(/<[^>]+>/g, '')
		.replaceAll('&lt;', '<')
		.replaceAll('&gt;', '>')
		.replaceAll('&amp;', '&');
}

/** Serializes a JSON-LD object for safe embedding inside an HTML script element. */
export function serializeJsonLd(data: Record<string, unknown>): string {
	return JSON.stringify(data).replaceAll('<', '\\u003c');
}

/** Builds the landing page JSON-LD graph: WebSite, SoftwareApplication, and FAQPage. */
export function homeJsonLd(input: {
	site: URL;
	description: string;
	version: string;
	faq: FaqItem[];
}): Record<string, unknown> {
	const homeUrl = new URL('/', input.site).href;
	return {
		'@context': 'https://schema.org',
		'@graph': [
			{
				'@type': 'WebSite',
				'@id': new URL('/#website', input.site).href,
				name: 'blockwatch',
				url: homeUrl,
				description: input.description,
			},
			{
				'@type': 'SoftwareApplication',
				'@id': new URL('/#software', input.site).href,
				name: 'blockwatch',
				url: homeUrl,
				description: input.description,
				applicationCategory: 'DeveloperApplication',
				operatingSystem: 'Linux, macOS, Windows',
				softwareVersion: input.version,
				license: `${repoUrl}/blob/main/LICENSE`,
				isAccessibleForFree: true,
				offers: {
					'@type': 'Offer',
					price: '0',
					priceCurrency: 'USD',
				},
				image: new URL('/social-preview.png', input.site).href,
				downloadUrl: `${repoUrl}/releases`,
				sameAs: [repoUrl, cratesUrl, pypiUrl],
			},
			{
				'@type': 'FAQPage',
				'@id': new URL('/#faq', input.site).href,
				mainEntity: input.faq.map((item) => ({
					'@type': 'Question',
					name: item.q,
					acceptedAnswer: {
						'@type': 'Answer',
						text: stripHtml(item.a),
					},
				})),
			},
		],
	};
}

/** Builds a docs page JSON-LD graph: TechArticle and BreadcrumbList. */
export function docJsonLd(input: {
	site: URL;
	pathname: string;
	title: string;
	headline?: string;
	description: string;
}): Record<string, unknown> {
	const url = new URL(input.pathname, input.site).href;
	const segments = input.pathname.split('/').filter(Boolean);
	const breadcrumbs: Array<{ name: string; item: string }> = [
		{ name: 'blockwatch', item: new URL('/', input.site).href },
	];

	for (let i = 0; i < segments.length - 1; i++) {
		const slug = segments.slice(0, i + 1).join('/');
		const name = sectionNames[slug];
		if (!name) {
			throw new Error(`No breadcrumb label for section "${slug}" in site/src/lib/jsonld.ts`);
		}
		breadcrumbs.push({ name, item: new URL(`/${slug}/`, input.site).href });
	}
	breadcrumbs.push({ name: input.title, item: url });

	return {
		'@context': 'https://schema.org',
		'@graph': [
			{
				'@type': 'TechArticle',
				headline: input.headline ?? input.title,
				description: input.description,
				url,
				inLanguage: 'en',
				isPartOf: { '@id': new URL('/#website', input.site).href },
				about: { '@id': new URL('/#software', input.site).href },
			},
			{
				'@type': 'BreadcrumbList',
				itemListElement: breadcrumbs.map((crumb, index) => ({
					'@type': 'ListItem',
					position: index + 1,
					name: crumb.name,
					item: crumb.item,
				})),
			},
		],
	};
}
