// The icons on the landing page: one for each way to install, and the GitHub logo.

import { siGithub, siHomebrew, siPython, siRust } from 'simple-icons';

/**
 * An icon on a 24 by 24 grid. Simple Icons are filled shapes in a brand color. The few drawn here by hand are outlines
 * with no color, the way generic icons usually look.
 */
export interface Icon {
	path: string;
	style: 'fill' | 'stroke';
	/** The brand color, adjusted to stay visible on the dark and the light page. Missing for the generic icons. */
	color?: { dark: string; light: string };
}

/** Returns the red, green and blue of a color written as `#rrggbb` or `rrggbb`, each from 0 to 255. */
function rgb(hex: string): number[] {
	const digits = hex.replace(/^#/, '');
	return [0, 2, 4].map((i) => parseInt(digits.slice(i, i + 2), 16));
}

// The page backgrounds.
// <block same-as="site/src/styles/theme.css#/:root/--sl-color-black" same-as-pattern="#[0-9a-f]{6}">
const darkPage = rgb('#0e0e10');
// </block>
// <block same-as="site/src/styles/theme.css#/:root[data-theme='light']/--sl-color-black" same-as-pattern="#[0-9a-f]{6}">
const lightPage = rgb('#ffffff');
// </block>

/** The WCAG relative luminance of an sRGB color, from 0 for black to 1 for white. */
function luminance(rgb: number[]): number {
	const [r, g, b] = rgb.map((c) => {
		const s = c / 255;
		return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
	});
	return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function contrast(a: number[], b: number[]): number {
	const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
	return (hi + 0.05) / (lo + 0.05);
}

/**
 * Returns `hex` mixed toward `toward` just enough to reach a 3:1 contrast with `page`, the minimum for an icon in
 * WCAG. Many brand colors are black or pale yellow, which would vanish on one of the two pages.
 */
function visible(hex: string, page: number[], toward: number[]): string {
	const color = rgb(hex);
	for (let t = 0; t <= 1; t += 0.05) {
		const mixed = color.map((c, i) => Math.round(c + (toward[i] - c) * t));
		if (contrast(mixed, page) >= 3) {
			return `rgb(${mixed.join(' ')})`;
		}
	}
	return `rgb(${toward.join(' ')})`;
}

const fill = (icon: { path: string; hex: string }): Icon => ({
	path: icon.path,
	style: 'fill',
	color: { dark: visible(icon.hex, darkPage, lightPage), light: visible(icon.hex, lightPage, darkPage) },
});

const terminal: Icon = {
	path: 'M4 5h16a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1Zm3 4 3 3-3 3m5 0h5',
	style: 'stroke',
};

// Keys are the tab names of the install commands in src/lib/repo.ts, plus the AI agent tab on the landing page.
const installIcons: Record<string, Icon> = {
	Homebrew: fill(siHomebrew),
	Shell: terminal,
	// Simple Icons leaves out Microsoft's logos, so this is the four panes drawn by hand, in Windows blue.
	Windows: {
		path: 'M3 3h8.5v8.5H3Zm9.5 0H21v8.5h-8.5ZM3 12.5h8.5V21H3Zm9.5 0H21V21h-8.5Z',
		style: 'fill',
		color: { dark: visible('0078d4', darkPage, lightPage), light: visible('0078d4', lightPage, darkPage) },
	},
	Python: fill(siPython),
	Cargo: fill(siRust),
	// Sparkles, the usual sign for AI.
	'AI agent': {
		path: 'M10 3l1.6 4.4L16 9l-4.4 1.6L10 15l-1.6-4.4L4 9l4.4-1.6ZM18 14l.8 2.2L21 17l-2.2.8L18 20l-.8-2.2L15 17l2.2-.8Z',
		style: 'stroke',
	},
};

/** Returns the icon of an install tab. Throws if it has none. */
export function installIcon(label: string): Icon {
	const icon = installIcons[label];
	if (!icon) {
		throw new Error(`no icon for the install tab "${label}": add one to src/lib/icons.ts`);
	}
	return icon;
}

/** The GitHub logo, in the color of the text around it. */
export const githubIcon: Icon = { path: siGithub.path, style: 'fill' };
