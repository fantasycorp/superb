# docs

The documentation, and the site that serves it.

## Which page is which

One page per question. When you add something, put it on the page that
answers its question and link to it from the others.

| file | answers | made by |
|---|---|---|
| [`../README.md`](../README.md) | what is this, and where do I go? | hand |
| [`quick-start.md`](quick-start.md) | how do I get something running? | hand |
| [`tasks.md`](tasks.md) | which DAW function does this job? | hand |
| [`plugin/`](plugin/index.md) | how do I make and ship a plugin? | hand |
| [`cli.md`](cli.md) | what does each `superb` command do? | hand |
| [`daw/`](daw/index.md), `daw/<flow>.md` | how do I use sessions, tracks, clips …? | hand |
| `daw/<flow>.ref.md` | what is the exact signature? | `python3 scripts/reference.py` |
| [`react/`](react/index.md) | how do I build a screen? | hand |
| [`audio/`](audio/index.md), [`daw/primitives/`](daw/primitives/index.md) | how does this part of the engine behave? | hand |
| [`ARCHITECTURE.md`](ARCHITECTURE.md) | why is it built this way? | hand |
| [`TERMINOLOGY.md`](TERMINOLOGY.md) | what does this word mean? | hand |
| [`../examples/README.md`](../examples/README.md) | can I see a whole program? | hand |
| [`../DESIGN.md`](../DESIGN.md) | what is not built yet? | hand |
| `design/` | notes from designing features; not on the site | hand |

Rust examples in these pages are compiled by
`cargo test --doc --features daw,plugin,hardware,files`.

## The site

[Fumadocs](https://fumadocs.dev) on Next.js, made from the Markdown above.

```sh
cd docs
bun install
bun dev           # http://localhost:3000, rebuilt as you edit
bun run build     # a production build
```

- `scripts/sync-docs.mjs` turns the Markdown into pages under
  `content/docs/` (not committed) and lays out the sidebar. It makes a page
  of every program under `examples/daw` and `examples/audio`. A link to a missing file or heading
  fails the build. **Add a new page here.**
- `lib/agent-pages.ts` is the order of `/llms.txt` (an index for agents)
  and `/llms-full.txt` (every page in one file). **And here.**
- `app/docs` is the page layout, `app/(home)` the landing page,
  `app/api/search` the search.
