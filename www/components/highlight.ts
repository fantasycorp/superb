// A small Rust highlighter for the home page: enough for short examples,
// emitting the same tok-* classes the stylesheet already colours.

export type Kind = "kw" | "fn" | "ty" | "const" | "num" | "mac" | "str" | "op" | "meta";
export type Token = { text: string; kind?: Kind };

const KEYWORDS = new Set([
  "as", "const", "crate", "else", "enum", "fn", "for", "if", "impl", "in",
  "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return",
  "self", "Self", "static", "struct", "super", "trait", "type", "use",
  "where", "while", "true", "false", "Some", "None", "Ok", "Err",
  "import", "from", "function", "export", "default", "null", "undefined",
]);

const TOKEN =
  /(\/\/[^\n]*)|("(?:\\.|[^"\\])*")|('[a-z_]+\b)|(\b\d[\d_]*(?:\.\d[\d_]*)?\b)|(#\[[^\]]*\])|(&mut\b|&|\?)|([A-Za-z_]\w*)/g;

export function highlight(source: string): Token[] {
  const out: Token[] = [];
  let last = 0;
  for (const m of source.matchAll(TOKEN)) {
    const at = m.index ?? 0;
    if (at > last) out.push({ text: source.slice(last, at) });
    const [text, comment, str, lifetime, num, attr, op, ident] = m;
    let kind: Kind | undefined;
    if (comment) kind = "meta";
    else if (str) kind = "str";
    else if (lifetime) kind = "kw";
    else if (num) kind = "num";
    else if (attr) kind = "meta";
    else if (op) kind = "op";
    else if (ident) {
      const next = source[at + text.length];
      if (KEYWORDS.has(ident)) kind = ident[0] === ident[0].toUpperCase() && ident !== "Self" ? "const" : "kw";
      else if (next === "!") kind = "mac";
      else if (/^[A-Z][A-Z0-9_]+$/.test(ident)) kind = "const";
      else if (/^[A-Z]/.test(ident)) kind = "ty";
      else if (next === "(") kind = "fn";
    }
    out.push({ text, kind });
    last = at + text.length;
  }
  if (last < source.length) out.push({ text: source.slice(last) });
  return out;
}
