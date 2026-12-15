// Renders scripts/social-preview.html to public/social-preview.png with headless Chrome.
//
// The footer shows the number of languages that the README's pitch claims. A check in the README keeps that number
// equal to its list of languages, so the image can't show a different one.

import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync, rmSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const chrome = process.env.CHROME ?? '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome';
const page = new URL('./social-preview.html', import.meta.url);
const output = fileURLToPath(new URL('../public/social-preview.png', import.meta.url));
const fonts = [
	'../node_modules/@fontsource-variable/geist/files/geist-latin-wght-normal.woff2',
	'../node_modules/@fontsource-variable/geist-mono/files/geist-mono-latin-wght-normal.woff2',
];

// Chrome draws the text in another font when a font file is missing, and the image looks almost right.
for (const font of fonts) {
	if (!existsSync(new URL(font, import.meta.url))) {
		throw new Error(`${font} is missing. Run \`npm ci\` in site/ first.`);
	}
}
if (!existsSync(chrome)) {
	throw new Error(`Chrome is not at ${chrome}. Set CHROME to the path of a Chrome or Chromium binary.`);
}

const readme = readFileSync(new URL('../../README.md', import.meta.url), 'utf8');
const pitch = readme.match(/<block name="pitch"[^]*?<\/block>/)?.[0];
const languages = pitch?.match(/(\d+) languages/)?.[1];
if (!languages) {
	throw new Error('The pitch in README.md does not say how many languages are supported.');
}

page.searchParams.set('languages', languages);
// Chrome can exit with 0 without writing the file, so an old image left in place would look like a success.
rmSync(output, { force: true });
execFileSync(chrome, [
	'--headless=new',
	'--disable-gpu',
	'--hide-scrollbars',
	'--allow-file-access-from-files',
	'--force-device-scale-factor=1',
	'--window-size=1200,630',
	// The page draws the line between the two values after the fonts load.
	'--virtual-time-budget=3000',
	`--screenshot=${output}`,
	page.href,
], { stdio: ['ignore', 'ignore', 'pipe'] });
if (!existsSync(output)) {
	throw new Error(`Chrome did not write ${output}.`);
}
console.log(`Wrote ${output} with ${languages} languages.`);
