import { createMDX } from 'fumadocs-mdx/next';

const withMDX = createMDX();

/** @type {import('next').NextConfig} */
const config = {
  reactStrictMode: true,
  // `next dev` would otherwise write an AGENTS.md into docs/.
  agentRules: false,
  // Pages that moved when the crate split into plugin, daw, audio and ui.
  redirects: async () =>
    [
      ['/docs/react/plugins', '/docs/plugin'],
      ['/docs/plugins/:page*', '/docs/plugin/:page*'],
      ['/docs/flows/plugin', '/docs/daw/plugins'],
      ['/docs/flows/plugin.ref', '/docs/daw/plugins.ref'],
      ['/docs/flows/:page*', '/docs/daw/:page*'],
      ['/docs/primitives/:page(mixer|automation|undo|session|plugins)', '/docs/daw/primitives/:page'],
      ['/docs/primitives/:page*', '/docs/audio/:page*'],
    ].map(([source, destination]) => ({ source, destination, permanent: true })),
};

export default withMDX(config);
