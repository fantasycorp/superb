// Writes content/docs/ from the Markdown in the repository: README.md,
// the Markdown beside this site in docs/, examples/README.md and
// CONTRIBUTING.md, plus one page per program under examples/ carrying its
// whole source. The Markdown stays the source of truth; this makes it
// MDX (frontmatter from the first heading, `<` and `{` escaped outside
// code, links resolved to site routes, or to GitHub for files the site does
// not carry) and lays out the sidebar. A link to a file or a heading that
// does not exist fails the build. `bun dev` and `bun run build` run it
// first, and content/docs/ is not committed.
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { dirname, join, posix, relative, resolve } from 'node:path';
import GithubSlugger from 'github-slugger';

const ROOT = resolve(import.meta.dirname, '../..');
const OUT = resolve(import.meta.dirname, '../content/docs');

const FLOWS = ['session', 'track', 'clip', 'marker', 'transport', 'send', 'insert', 'plugins', 'midi', 'record', 'metronome', 'export', 'devices'];
/** Every program under these folders, by name: its source becomes a page. */
const EXAMPLES = ['daw/flows', 'daw/primitives', 'audio'].flatMap((group) =>
  readdirSync(join(ROOT, 'examples', group))
    .filter((f) => f.endsWith('.rs'))
    .sort()
    .map((f) => ({ group, name: f.slice(0, -3), file: `examples/${group}/${f}` })),
);
const examplesIn = (group) => EXAMPLES.filter((e) => e.group === group).map((e) => e.name);
const DAW_PRIMITIVES = ['mixer', 'automation', 'undo', 'session', 'plugins'];
const AUDIO = ['buffers', 'realtime', 'transport', 'midi', 'graph', 'dynamics', 'analysis', 'io'];
const PLUGIN = ['sound', 'editor', 'ship'];
const REACT = ['run', 'components', 'hooks', 'styling', 'theming'];
const GITHUB = 'https://github.com/fantasycorp/superb';

/** [source relative to the repository root, page path under /docs, title override] */
const PAGES = [
  ['README.md', 'index', 'Superb'],
  ['docs/quick-start.md', 'quick-start', 'Quick start'],
  ['docs/tasks.md', 'tasks', 'Find a function'],
  ['docs/plugin/index.md', 'plugin/index', 'Make a plugin'],
  ...PLUGIN.map((p) => [`docs/plugin/${p}.md`, `plugin/${p}`]),
  ['docs/cli.md', 'cli', 'Command line'],
  ['docs/daw/index.md', 'daw/index', 'Build a DAW'],
  ...FLOWS.map((f) => [`docs/daw/${f}.md`, `daw/${f}`]),
  ...FLOWS.map((f) => [`docs/daw/${f}.ref.md`, `daw/${f}.ref`]),
  ['docs/daw/primitives/index.md', 'daw/primitives/index', 'DAW primitives'],
  ...DAW_PRIMITIVES.map((p) => [`docs/daw/primitives/${p}.md`, `daw/primitives/${p}`]),
  ['docs/react/index.md', 'react/index', 'React UI'],
  ...REACT.map((r) => [`docs/react/${r}.md`, `react/${r}`]),
  ['docs/audio/index.md', 'audio/index', 'Audio engine'],
  ...AUDIO.map((p) => [`docs/audio/${p}.md`, `audio/${p}`]),
  ['docs/ARCHITECTURE.md', 'architecture', 'Architecture'],
  ['docs/TERMINOLOGY.md', 'terminology', 'Terminology'],
  ['DESIGN.md', 'remaining-work', 'Not built yet'],
  ['examples/README.md', 'examples/index', 'Examples'],
  ['CONTRIBUTING.md', 'contributing', 'Contributing'],
];

const META = {
  '': {
    title: 'Superb',
    pages: [
      '---Start---', 'index', 'quick-start', 'examples',
      '---Make a plugin---', 'plugin',
      '---Build a DAW---', 'daw', 'tasks',
      '---Shared by both---', 'cli', 'react', 'audio', 'architecture', 'terminology',
      '---The project---', 'remaining-work', 'contributing',
    ],
  },
  plugin: { title: 'Plugin', defaultOpen: true, pages: ['index', ...PLUGIN] },
  daw: {
    title: 'DAW',
    defaultOpen: true,
    pages: ['index', ...FLOWS, 'primitives', '---Reference---', ...FLOWS.map((f) => `${f}.ref`)],
  },
  'daw/primitives': { title: 'Primitives', pages: ['index', ...DAW_PRIMITIVES] },
  react: { title: 'React UI', pages: ['index', ...REACT] },
  audio: { title: 'Audio engine', pages: ['index', ...AUDIO] },
  examples: {
    title: 'Examples',
    pages: [
      'index',
      '---DAW---', ...examplesIn('daw/flows'),
      '---DAW primitives---', ...examplesIn('daw/primitives'),
      '---Audio engine---', ...examplesIn('audio'),
    ],
  },
};

const routeOf = new Map(PAGES.map(([src, page]) => [src, '/docs/' + page.replace(/\/?index$/, '')]));

/** Escapes what MDX would read as JSX or an expression, leaving code alone. */
function escapeText(text) {
  return text.replace(/(`+)([\s\S]*?)\1|([<{}])/g, (m, ticks, code, ch) => (ticks ? m : '\\' + ch));
}

const broken = [];

/** The anchors of a Markdown file's headings, as GitHub and the site make them. */
const anchorsOf = (() => {
  const known = new Map();
  return (file) => {
    if (!known.has(file)) {
      const slugs = new GithubSlugger();
      const prose = readFileSync(join(ROOT, file), 'utf8').replace(/^```[\s\S]*?^```[^\n]*$/gm, '');
      known.set(file, new Set([...prose.matchAll(/^#+ (.+)$/gm)].map((m) => slugs.slug(m[1].replace(/`/g, '')))));
    }
    return known.get(file);
  };
})();

/** Links to pages of the site become routes; links to other files in the
 * repository go to GitHub. */
function rewriteLinks(text, srcFile) {
  return text.replace(/\]\(([^)\s]+)\)/g, (m, target) => {
    if (/^(https?:|mailto:)/.test(target)) return m;
    const [path, anchor] = target.split('#');
    const abs = path ? posix.normalize(posix.join(posix.dirname(srcFile), path)) : srcFile;
    if (!existsSync(join(ROOT, abs)) || (anchor && abs.endsWith('.md') && !anchorsOf(abs).has(anchor))) {
      broken.push(`${srcFile}: ${target}`);
      return m;
    }
    const hash = anchor ? '#' + anchor : '';
    if (!path) return m;
    const route = routeOf.get(abs);
    if (route) return `](${route}${hash})`;
    const kind = statSync(join(ROOT, abs)).isDirectory() ? 'tree' : 'blob';
    return `](${GITHUB}/${kind}/main/${abs}${hash})`;
  });
}

function convert(src, title) {
  let md = readFileSync(join(ROOT, src), 'utf8').replace(/<!--[\s\S]*?-->\n?/g, '');
  const lines = md.split('\n');
  let i = 0;
  let heading = title;
  if (lines[0]?.startsWith('# ')) {
    heading ??= lines[0].slice(2).trim();
    i = 1;
  }
  while (i < lines.length && lines[i].trim() === '') i++;
  // A short first paragraph becomes the description under the title.
  let description;
  let j = i;
  while (j < lines.length && lines[j].trim() !== '') j++;
  const para = lines.slice(i, j);
  const text = para.join(' ').trim();
  if (para.length <= 3 && text.length <= 220 && /^[A-Za-z`]/.test(text) && !/^(\||[-*] |\d+\. |#|```)/.test(para[0])) {
    description = text.replace(/`/g, '');
    i = j;
  }
  const body = lines.slice(i).join('\n');
  // Fenced code blocks pass through untouched; everything else is escaped and relinked.
  const parts = body.split(/(^```[\s\S]*?^```[^\n]*$)/m);
  const out = parts.map((part, k) =>
    k % 2
      ? part.replace(/^```(\w+)[^\n]*/, '```$1') // rustdoc's `rust,ignore` is just rust to the highlighter
      : rewriteLinks(escapeText(part), src),
  );
  const front = [`title: ${JSON.stringify(heading ?? 'Untitled')}`, `source: ${JSON.stringify(src)}`];
  if (description) front.push(`description: ${JSON.stringify(description)}`);
  return `---\n${front.join('\n')}\n---\n${out.join('')}`;
}

rmSync(OUT, { recursive: true, force: true });
for (const [src, page, title] of PAGES) {
  const file = join(OUT, page + '.mdx');
  mkdirSync(dirname(file), { recursive: true });
  writeFileSync(file, convert(src, title));
}
// A page per example: the program as it is in the repository, which
// `cargo test` builds, so what a reader (or an agent) copies compiles.
for (const { name, file } of EXAMPLES) {
  const source = readFileSync(join(ROOT, file), 'utf8').trimEnd();
  const front = [`title: ${JSON.stringify(name)}`, `description: ${JSON.stringify(`${file}, the whole program`)}`, `source: ${JSON.stringify(file)}`];
  const body = `Run it with \`cargo run --example ${name}\` (see the [examples](/docs/examples) for the features some need).\n\n\`\`\`\`rust\n${source}\n\`\`\`\`\n`; // four ticks: the sources hold fences of their own
  const out = join(OUT, 'examples', name + '.mdx');
  mkdirSync(dirname(out), { recursive: true });
  writeFileSync(out, `---\n${front.join('\n')}\n---\n${body}`);
}
for (const [dir, meta] of Object.entries(META)) {
  writeFileSync(join(OUT, dir, 'meta.json'), JSON.stringify(meta, null, 2) + '\n');
}
if (broken.length > 0) {
  console.error(`sync-docs: links that go nowhere:\n  ${broken.join('\n  ')}`);
  process.exit(1);
}
console.log(`sync-docs: ${PAGES.length + EXAMPLES.length} pages written to ${relative(process.cwd(), OUT)}`);
