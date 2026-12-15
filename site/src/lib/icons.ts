// Icons on the landing page.

import { siGithub } from 'simple-icons';

/** An icon on a 24 by 24 grid. */
export interface Icon {
	path: string;
	style: 'fill' | 'stroke';
	color?: { dark: string; light: string };
}

/** The GitHub logo, in the color of the text around it. */
export const githubIcon: Icon = { path: siGithub.path, style: 'fill' };
