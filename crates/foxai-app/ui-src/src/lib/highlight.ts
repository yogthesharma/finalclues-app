/**
 * Minimal, dependency-free syntax highlighting for fenced code blocks, ported
 * from the vendored `markdown.js` tokenizer. It marks only comments, strings,
 * numbers and keywords; everything else stays plain text. Unknown languages
 * return `null` so callers keep their original markup.
 *
 * It is a single linear scan and never throws on partial code (an unterminated
 * string or comment simply runs to the end).
 */

const RE_DQ = '"(?:\\\\.|[^"\\\\\\n])*"?';
const RE_SQ = "'(?:\\\\.|[^'\\\\\\n])*'?";
const RE_BT = "`(?:\\\\.|[^`\\\\])*`?";
const RE_CHAR = "'(?:\\\\.|[^'\\\\\\n])'";
const RE_TRIPLE_DQ = '"""[\\s\\S]*?(?:"""|$)';
const RE_TRIPLE_SQ = "'''[\\s\\S]*?(?:'''|$)";
const RE_SQL_SQ = "'(?:''|\\\\.|[^'\\\\])*'?";
const RE_SQL_DQ = '"(?:""|\\\\.|[^"\\\\])*"?';
const RE_C_COMMENTS = "\\/\\/[^\\n]*|\\/\\*[\\s\\S]*?(?:\\*\\/|$)";
const RE_NUMBER =
  "\\b(?:0[xX][0-9a-fA-F_]+|0[bB][01_]+|\\d[\\d_]*(?:\\.[\\d_]+)?(?:[eE][+-]?\\d+)?)\\b";

interface HighlightSpec {
  comments?: string;
  strings?: string;
  ignoreCase?: boolean;
  words: string[];
}

const HIGHLIGHT_SPECS: Record<string, HighlightSpec> = {
  python: {
    comments: "#[^\\n]*",
    strings: `${RE_TRIPLE_DQ}|${RE_TRIPLE_SQ}|${RE_DQ}|${RE_SQ}`,
    words: [
      "False", "None", "True", "and", "as", "assert", "async", "await",
      "break", "class", "continue", "def", "del", "elif", "else", "except",
      "finally", "for", "from", "global", "if", "import", "in", "is", "lambda",
      "match", "case", "nonlocal", "not", "or", "pass", "raise", "return",
      "try", "while", "with", "yield",
    ],
  },
  javascript: {
    comments: RE_C_COMMENTS,
    strings: `${RE_DQ}|${RE_SQ}|${RE_BT}`,
    words: [
      "async", "await", "break", "case", "catch", "class", "const", "continue",
      "debugger", "default", "delete", "do", "else", "export", "extends",
      "finally", "for", "from", "function", "get", "if", "import", "in",
      "instanceof", "let", "new", "of", "return", "set", "static", "super",
      "switch", "this", "throw", "try", "typeof", "var", "void", "while",
      "with", "yield",
    ],
  },
  typescript: {
    comments: RE_C_COMMENTS,
    strings: `${RE_DQ}|${RE_SQ}|${RE_BT}`,
    words: [
      "abstract", "any", "as", "async", "await", "bigint", "boolean", "break",
      "case", "catch", "class", "const", "continue", "declare", "default",
      "delete", "do", "else", "enum", "export", "extends", "false", "finally",
      "for", "from", "function", "get", "if", "implements", "import", "in",
      "infer", "instanceof", "interface", "keyof", "let", "namespace", "never",
      "new", "null", "number", "object", "of", "private", "protected", "public",
      "readonly", "return", "satisfies", "set", "static", "string", "super",
      "switch", "symbol", "this", "throw", "true", "try", "type", "typeof",
      "undefined", "unknown", "var", "void", "while", "with", "yield",
    ],
  },
  java: {
    comments: RE_C_COMMENTS,
    strings: `${RE_TRIPLE_DQ}|${RE_DQ}|${RE_CHAR}`,
    words: [
      "abstract", "assert", "boolean", "break", "byte", "case", "catch", "char",
      "class", "const", "continue", "default", "do", "double", "else", "enum",
      "extends", "false", "final", "finally", "float", "for", "goto", "if",
      "implements", "import", "instanceof", "int", "interface", "long",
      "native", "new", "null", "package", "permits", "private", "protected",
      "public", "record", "return", "sealed", "short", "static", "strictfp",
      "super", "switch", "synchronized", "this", "throw", "throws", "transient",
      "true", "try", "var", "void", "volatile", "while", "yield",
    ],
  },
  go: {
    comments: RE_C_COMMENTS,
    strings: `${RE_BT}|${RE_DQ}|${RE_CHAR}`,
    words: [
      "break", "case", "chan", "const", "continue", "default", "defer", "else",
      "fallthrough", "false", "for", "func", "go", "goto", "if", "import",
      "interface", "map", "nil", "package", "range", "return", "select",
      "struct", "switch", "true", "type", "var",
    ],
  },
  rust: {
    comments: RE_C_COMMENTS,
    strings: `${RE_DQ}|${RE_CHAR}`,
    words: [
      "as", "async", "await", "break", "const", "continue", "crate", "dyn",
      "else", "enum", "extern", "false", "fn", "for", "if", "impl", "in", "let",
      "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "self",
      "Self", "static", "struct", "super", "trait", "true", "type", "unsafe",
      "use", "where", "while", "yield",
    ],
  },
  c: {
    comments: RE_C_COMMENTS,
    strings: `${RE_DQ}|${RE_CHAR}`,
    words: [
      "auto", "break", "case", "char", "const", "continue", "default", "do",
      "double", "else", "enum", "extern", "float", "for", "goto", "if",
      "inline", "int", "long", "register", "restrict", "return", "short",
      "signed", "sizeof", "static", "struct", "switch", "typedef", "union",
      "unsigned", "void", "volatile", "while",
    ],
  },
  cpp: {
    comments: RE_C_COMMENTS,
    strings: `${RE_DQ}|${RE_CHAR}`,
    words: [
      "alignas", "auto", "bool", "break", "case", "catch", "char", "class",
      "const", "constexpr", "continue", "default", "delete", "do", "double",
      "else", "enum", "explicit", "extern", "false", "float", "for", "friend",
      "goto", "if", "inline", "int", "long", "mutable", "namespace", "new",
      "noexcept", "nullptr", "operator", "override", "private", "protected",
      "public", "register", "return", "short", "signed", "sizeof", "static",
      "struct", "switch", "template", "this", "throw", "true", "try", "typedef",
      "typename", "union", "unsigned", "using", "virtual", "void", "volatile",
      "while",
    ],
  },
  sql: {
    comments: "--[^\\n]*|\\/\\*[\\s\\S]*?(?:\\*\\/|$)",
    strings: `${RE_SQL_SQ}|${RE_SQL_DQ}`,
    ignoreCase: true,
    words: [
      "add", "all", "alter", "and", "as", "asc", "between", "by", "case",
      "column", "create", "default", "delete", "desc", "distinct", "drop",
      "else", "end", "exists", "foreign", "from", "group", "having", "in",
      "index", "inner", "insert", "into", "is", "join", "key", "left", "like",
      "limit", "not", "null", "offset", "on", "or", "order", "outer", "primary",
      "references", "right", "select", "set", "table", "then", "union",
      "unique", "update", "values", "when", "where",
    ],
  },
  bash: {
    comments: "#[^\\n]*",
    strings: `${RE_DQ}|${RE_SQ}`,
    words: [
      "alias", "case", "cd", "coproc", "declare", "do", "done", "echo", "elif",
      "else", "esac", "exit", "export", "fi", "for", "function", "if", "in",
      "local", "pwd", "readonly", "return", "select", "set", "shift", "source",
      "then", "time", "trap", "typeset", "unset", "until", "while",
    ],
  },
  json: {
    strings: RE_DQ,
    words: ["false", "null", "true"],
  },
};

const HIGHLIGHT_ALIASES: Record<string, string> = {
  bash: "bash", c: "c", "c++": "cpp", cc: "cpp", cpp: "cpp", cxx: "cpp",
  go: "go", golang: "go", h: "c", hh: "cpp", hpp: "cpp", java: "java",
  javascript: "javascript", js: "javascript", json: "json", jsonc: "json",
  jsx: "javascript", mjs: "javascript", cjs: "javascript", py: "python",
  python: "python", rs: "rust", rust: "rust", sh: "bash", shell: "bash",
  sql: "sql", ts: "typescript", tsx: "typescript", typescript: "typescript",
  zsh: "bash",
};

const regexCache = new Map<string, RegExp>();

/** The largest source fenced blocks are highlighted at (see `highlightCode`). */
const HIGHLIGHT_LIMIT = 20000;

function highlightKeywords(words: string[]): string {
  return `\\b(?:${words.join("|")})\\b`;
}

function regexFor(name: string): RegExp {
  const cached = regexCache.get(name);
  if (cached) return cached;
  const spec = HIGHLIGHT_SPECS[name];
  const parts = [
    `(${spec.comments ?? "(?!)"})`,
    `(${spec.strings ?? "(?!)"})`,
    `(${RE_NUMBER})`,
    `(${highlightKeywords(spec.words)})`,
  ];
  const regex = new RegExp(parts.join("|"), `g${spec.ignoreCase ? "i" : ""}`);
  regexCache.set(name, regex);
  return regex;
}

function escapeCode(value: string): string {
  return value.replace(/[&<>"']/g, (ch) => {
    if (ch === "&") return "&amp;";
    if (ch === "<") return "&lt;";
    if (ch === ">") return "&gt;";
    if (ch === '"') return "&quot;";
    return "&#39;";
  });
}

/** Escape plain code for `innerHTML` when no highlighting applies. */
export function escapeCodeText(value: unknown): string {
  return escapeCode(String(value ?? ""));
}

/**
 * `text` is the raw code (not HTML). Returns escaped HTML with token spans, or
 * `null` when the language is unknown, the block is very large, or nothing was
 * recognised. Callers keep the plain block in that case. `limit` is the largest
 * source length to scan (fenced blocks stay small; the file preview is bigger).
 */
export function highlightCode(
  text: unknown,
  language: unknown,
  limit = HIGHLIGHT_LIMIT,
): string | null {
  try {
    const source = String(text ?? "");
    if (!source || source.length > limit) return null;
    const name = HIGHLIGHT_ALIASES[String(language ?? "").toLowerCase()];
    if (!name) return null;
    const regex = regexFor(name);
    regex.lastIndex = 0;
    let out = "";
    let last = 0;
    let match: RegExpExecArray | null;
    while ((match = regex.exec(source)) !== null) {
      if (match[0].length === 0) {
        regex.lastIndex += 1;
        continue;
      }
      if (match.index > last) {
        out += escapeCode(source.slice(last, match.index));
      }
      const type = match[1]
        ? "comment"
        : match[2]
          ? "string"
          : match[3]
            ? "number"
            : "keyword";
      out += `<span class="tok-${type}">${escapeCode(match[0])}</span>`;
      last = match.index + match[0].length;
    }
    if (!last) return null;
    out += escapeCode(source.slice(last));
    return out;
  } catch {
    return null;
  }
}

const SPAN_OPEN = /^<span\b[^>]*>$/;

/**
 * Split highlighted HTML into one string per source line.
 *
 * A token span that crosses a line break (a multi-line comment or string) is
 * closed at the end of the line and reopened on the next one, so every line is
 * a self-contained HTML fragment that a line-numbered preview can render.
 */
export function highlightedLines(html: string): string[] {
  const lines: string[] = [];
  const open: string[] = [];
  const closing = () =>
    open
      .slice()
      .reverse()
      .map(() => "</span>")
      .join("");
  let current = "";
  let index = 0;
  while (index < html.length) {
    const character = html[index];
    if (character === "<") {
      const end = html.indexOf(">", index);
      if (end === -1) break;
      const tag = html.slice(index, end + 1);
      if (tag.startsWith("</span")) open.pop();
      else if (SPAN_OPEN.test(tag)) open.push(tag);
      current += tag;
      index = end + 1;
      continue;
    }
    if (character === "\n") {
      lines.push(current + closing());
      current = open.join("");
      index += 1;
      continue;
    }
    current += character;
    index += 1;
  }
  if (current !== "" || lines.length === 0) lines.push(current + closing());
  return lines;
}
