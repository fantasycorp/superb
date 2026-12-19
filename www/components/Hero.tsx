"use client";

import { useEffect, useMemo, useState } from "react";
import { WaveLine } from "../app/wave-line";
import { highlight } from "./highlight";
import { PROGRAMS, body, type ProgramId } from "./programs";

const GITHUB_URL = "https://github.com/fantasycorp/superb";

function CopyButton({ value, label }: { value: string; label: string }) {
  const [copied, setCopied] = useState(false);

  const copy = async () => {
    try {
      await navigator.clipboard.writeText(value);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1400);
    } catch {
      // clipboard is unavailable outside a secure context
    }
  };

  return (
    <button
      type="button"
      className="copy"
      onClick={copy}
      aria-label={label}
      title={copied ? "Copied" : label}
    >
      {copied ? (
        <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
          <path
            d="M20 6L9 17l-5-5"
            stroke="currentColor"
            strokeWidth="2"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </svg>
      ) : (
        <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
          <rect
            x="8"
            y="8"
            width="14"
            height="14"
            rx="2"
            stroke="currentColor"
            strokeWidth="2"
          />
          <path
            d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"
            stroke="currentColor"
            strokeWidth="2"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </svg>
      )}
    </button>
  );
}

function Code({ source }: { source: string }) {
  const tokens = useMemo(() => highlight(source), [source]);
  return (
    <code>
      {tokens.map((t, i) =>
        t.kind === "meta" ? (
          <span key={i} className="meta">
            {t.text}
          </span>
        ) : t.kind ? (
          <span key={i} className={`tok tok-${t.kind}`}>
            {t.text}
          </span>
        ) : (
          t.text
        ),
      )}
    </code>
  );
}

function idFromHash(): ProgramId {
  if (window.location.hash === "#plugins") return "plugins";
  if (window.location.hash === "#ui") return "ui";
  return "daw";
}

export function Hero() {
  const [active, setActive] = useState<ProgramId>("daw");

  useEffect(() => {
    const sync = () => setActive(idFromHash());
    sync();
    window.addEventListener("hashchange", sync);
    return () => window.removeEventListener("hashchange", sync);
  }, []);

  const choose = (id: ProgramId) => {
    setActive(id);
    window.history.replaceState(null, "", `#${id}`);
  };

  const onKey = (e: React.KeyboardEvent) => {
    if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
      e.preventDefault();
      const idx = PROGRAMS.findIndex((p) => p.id === active);
      const step = e.key === "ArrowRight" ? 1 : -1;
      choose(PROGRAMS[(idx + step + PROGRAMS.length) % PROGRAMS.length].id);
    }
  };

  const program = PROGRAMS.find((p) => p.id === active) ?? PROGRAMS[0];

  return (
    <main className="page">
      <div className="stack">
        <h1 className="wordmark">SUPERB</h1>
        <p className="tagline">
          A fully-featured audio SDK written in Rust.
          {/* Both lines share one grid cell, so the taller sets the height. */}
          <span className="swap">
            {PROGRAMS.map((p) => (
              <span key={p.id} className="option" data-on={p.id === active}>
                {p.tagline}
              </span>
            ))}
          </span>
        </p>

          <div className="toggle" role="tablist" aria-label="Example" onKeyDown={onKey}>
            {PROGRAMS.map((p) => (
              <button
                key={p.id}
                type="button"
                role="tab"
                id={`tab-${p.id}`}
                aria-selected={p.id === active}
                aria-controls="example"
                tabIndex={p.id === active ? 0 : -1}
                onClick={() => choose(p.id)}
              >
                {p.label}
              </button>
            ))}
          </div>

          <div className="block">
            <span className="swap line">
              {PROGRAMS.map((p) => (
                <code key={p.id} className="option" data-on={p.id === active}>
                  <span className="prompt">$</span> {p.install}
                </code>
              ))}
            </span>
            <CopyButton value={program.install} label="Copy install command" />
          </div>

          <div
            className="block result"
            id="example"
            role="tabpanel"
            aria-labelledby={`tab-${program.id}`}
          >
            {/* Both programs are laid out in one cell; the hidden one keeps the
                box at the taller program's height, so toggling moves nothing. */}
            <div className="swap code">
              {PROGRAMS.map((p) => (
                <pre
                  key={p.id}
                  className="pre option"
                  data-on={p.id === active}
                  aria-hidden={p.id !== active}
                >
                  <Code source={body(p.source)} />
                </pre>
              ))}
            </div>
            <CopyButton value={program.source} label="Copy example" />
          </div>

          <div className="links">
            <a className="docs" href="https://docs.superb.fyi/docs">
              <span className="docsLabel">
                Documentation <span className="arrow">↗</span>
              </span>
              <WaveLine className="docsWave" height={8} />
            </a>
            <a
              className="iconLink"
              href={GITHUB_URL}
              title="GitHub"
              aria-label="GitHub"
            >
              <span className="iconSpin">
                <svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
                  <path d="M12 .297c-6.63 0-12 5.373-12 12 0 5.303 3.438 9.8 8.205 11.385.6.113.82-.258.82-.577 0-.285-.01-1.04-.015-2.04-3.338.724-4.042-1.61-4.042-1.61C4.422 18.07 3.633 17.7 3.633 17.7c-1.087-.744.084-.729.084-.729 1.205.084 1.838 1.236 1.838 1.236 1.07 1.835 2.809 1.305 3.495.998.108-.776.417-1.305.76-1.605-2.665-.3-5.466-1.332-5.466-5.93 0-1.31.465-2.38 1.235-3.22-.135-.303-.54-1.523.105-3.176 0 0 1.005-.322 3.3 1.23.96-.267 1.98-.399 3-.405 1.02.006 2.04.138 3 .405 2.28-1.552 3.285-1.23 3.285-1.23.645 1.653.24 2.873.12 3.176.765.84 1.23 1.91 1.23 3.22 0 4.61-2.805 5.625-5.475 5.92.42.36.81 1.096.81 2.22 0 1.606-.015 2.896-.015 3.286 0 .315.21.69.825.57C20.565 22.092 24 17.592 24 12.297c0-6.627-5.373-12-12-12" />
                </svg>
              </span>
            </a>
          </div>
      </div>

      <p className="copyright">© 2026 *^* FANTASY</p>
    </main>
  );
}
