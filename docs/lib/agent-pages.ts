import { source } from '@/lib/source';

/**
 * Pages an agent should read, in reading order: the overview, the first
 * programs, making a plugin, building a DAW (the task index, then each
 * flow's page followed by its generated reference), the command line and
 * React screens both share, the rules, the words, the DAW's primitives and
 * the audio engine, what is not built, then every example program in full.
 */
const ORDER = [
  '',
  'quick-start',
  'plugin',
  'plugin/sound',
  'plugin/editor',
  'plugin/ship',
  'daw',
  'tasks',
  'daw/session',
  'daw/session.ref',
  'daw/track',
  'daw/track.ref',
  'daw/clip',
  'daw/clip.ref',
  'daw/marker',
  'daw/marker.ref',
  'daw/transport',
  'daw/transport.ref',
  'daw/send',
  'daw/send.ref',
  'daw/insert',
  'daw/insert.ref',
  'daw/plugins',
  'daw/plugins.ref',
  'daw/midi',
  'daw/midi.ref',
  'daw/record',
  'daw/record.ref',
  'daw/metronome',
  'daw/metronome.ref',
  'daw/export',
  'daw/export.ref',
  'daw/devices',
  'daw/devices.ref',
  'cli',
  'react',
  'react/run',
  'react/components',
  'react/hooks',
  'react/styling',
  'react/theming',
  'architecture',
  'terminology',
  'daw/primitives',
  'daw/primitives/mixer',
  'daw/primitives/automation',
  'daw/primitives/undo',
  'daw/primitives/session',
  'daw/primitives/plugins',
  'audio',
  'audio/buffers',
  'audio/realtime',
  'audio/transport',
  'audio/midi',
  'audio/graph',
  'audio/dynamics',
  'audio/analysis',
  'audio/io',
  'remaining-work',
  'examples',
];

export function agentPages() {
  const pages = source.getPages();
  const bySlug = new Map(pages.map((page) => [page.slugs.join('/'), page]));
  const listed = ORDER.flatMap((slug) => {
    const page = bySlug.get(slug);
    if (!page) throw new Error(`agent-pages: there is no page ${slug}`);
    return [page];
  });
  // The example programs are found, not listed: a new file under examples/ joins by itself.
  const examples = pages
    .filter((page) => page.slugs.length === 2 && page.slugs[0] === 'examples')
    .sort((a, b) => a.slugs[1].localeCompare(b.slugs[1]));
  return [...listed, ...examples];
}
