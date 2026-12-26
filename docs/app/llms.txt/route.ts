import { agentPages } from '@/lib/agent-pages';

export const revalidate = false;

export async function GET() {
  const lines = [
    '# Superb',
    '',
    'A Rust SDK for building DAWs and audio plugins, with optional React screens.',
    '',
    'Pick by job:',
    '- Start a project: /docs/quick-start',
    '- Know the job, not the function: /docs/tasks',
    '- Build a DAW: /docs/flows. Each flow page is a whole program; its .ref page has every signature.',
    '- Make a VST3, Audio Unit or CLAP plugin: /docs/plugins, with /docs/cli for the superb command.',
    '- Draw a screen in React: /docs/react',
    '- Check what does not exist yet before promising it: /docs/remaining-work',
    '',
    'Every page is also Markdown: /llms.mdx/docs/<page>/content.md. /llms-full.txt is every page in one file.',
    '',
    '## Pages, in reading order',
    '',
  ];
  for (const page of agentPages()) {
    const description = page.data.description ? `: ${page.data.description}` : '';
    lines.push(`- [${page.data.title}](${page.url})${description}`);
  }
  return new Response(lines.join('\n') + '\n');
}
