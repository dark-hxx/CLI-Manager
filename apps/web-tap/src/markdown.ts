type MdastPosition = {
  start?: { offset?: number };
  end?: { offset?: number };
};

export type MdastNode = {
  type: string;
  value?: string;
  children?: MdastNode[];
  position?: MdastPosition;
  [key: string]: unknown;
};

type Token =
  | { kind: "node"; node: MdastNode }
  | { kind: "text"; value: string }
  | { kind: "delim"; char: "*" | "~"; len: number; origLen: number; canOpen: boolean; canClose: boolean };

const BLOCK_CONTAINERS = new Set([
  "root",
  "blockquote",
  "list",
  "listItem",
  "table",
  "tableRow",
  "footnoteDefinition",
]);

const BOUNDARY_PHRASING = new Set([
  "paragraph",
  "heading",
  "tableCell",
  "link",
  "linkReference",
]);

const INLINE_DECORATION = new Set(["emphasis", "strong", "delete"]);
const ASCII_PUNCT = /^[!"#$%&'()*+,\-./:;<=>?@[\\\]^_`{|}~]$/;
const ENTITY_RE = /^&(?:#\d+|#x[\da-fA-F]+|[A-Za-z]\w+);$/;
const SPACE_RE = /\s/;

function rawSlice(node: MdastNode, source: string | null): string | null {
  if (typeof source !== "string") return null;
  const start = node.position?.start?.offset;
  const end = node.position?.end?.offset;
  if (typeof start !== "number" || typeof end !== "number" || start < 0 || end > source.length || start > end) {
    return null;
  }
  return source.slice(start, end);
}

/**
 * Returns the indices inside `value` that originated from literal, unescaped `*` or `~` characters,
 * or `null` when every character in `value` matches the raw Markdown slice verbatim.
 */
function unescapedDelimiterOffsets(value: string, raw: string | null): Set<number> | null {
  if (raw === null || raw === value) return null;
  const allowed = new Set<number>();
  let v = 0;
  let r = 0;
  while (v < value.length && r < raw.length) {
    const rc = raw[r]!;
    if (rc === "\\" && r + 1 < raw.length && ASCII_PUNCT.test(raw[r + 1]!)) {
      r += 2;
      v += 1;
      continue;
    }
    if (rc === "\r" && raw[r + 1] === "\n" && value[v] === "\n") {
      r += 2;
      v += 1;
      continue;
    }
    if (rc === value[v]) {
      if (rc === "*" || rc === "~") allowed.add(v);
      r += 1;
      v += 1;
      continue;
    }
    if (rc === "&") {
      const semi = raw.indexOf(";", r + 1);
      if (semi !== -1 && semi - r <= 32 && ENTITY_RE.test(raw.slice(r, semi + 1))) {
        r = semi + 1;
        if (r >= raw.length) break;
        const nextRaw = raw[r]!;
        if (v + 1 < value.length && value[v + 1] === nextRaw) v += 1;
        else if (v + 2 < value.length && value[v + 2] === nextRaw) v += 2;
        else v += 1;
        continue;
      }
    }
    if (rc === " " || rc === "\t") {
      r += 1;
      continue;
    }
    r += 1;
    v += 1;
  }
  return allowed;
}

function scanCandidates(
  children: MdastNode[],
  source: string | null,
): { star: boolean; tilde: boolean } {
  const result = { star: false, tilde: false };
  const visit = (nodes: MdastNode[]) => {
    for (const node of nodes) {
      if (node.type === "text" && typeof node.value === "string") {
        if (!node.value.includes("*") && !node.value.includes("~~")) continue;
        const allowed = unescapedDelimiterOffsets(node.value, rawSlice(node, source));
        for (let i = 0; i < node.value.length; i++) {
          const ch = node.value[i]!;
          if (ch === "*" && (!allowed || allowed.has(i))) result.star = true;
          if (
            ch === "~"
            && node.value[i + 1] === "~"
            && (!allowed || (allowed.has(i) && allowed.has(i + 1)))
          ) {
            result.tilde = true;
          }
          if (result.star && result.tilde) return;
        }
      } else if (INLINE_DECORATION.has(node.type) && Array.isArray(node.children)) {
        visit(node.children);
        if (result.star && result.tilde) return;
      }
    }
  };
  visit(children);
  return result;
}

function delimiterForNode(
  node: MdastNode,
  source: string | null,
  candidates: { star: boolean; tilde: boolean },
): { char: "*" | "~"; len: number } | null {
  if (node.type === "emphasis" && candidates.star) {
    const raw = rawSlice(node, source);
    if (raw === null || (raw.startsWith("*") && raw.endsWith("*"))) return { char: "*", len: 1 };
  }
  if (node.type === "strong" && candidates.star) {
    const raw = rawSlice(node, source);
    if (raw === null || (raw.startsWith("**") && raw.endsWith("**"))) return { char: "*", len: 2 };
  }
  if (node.type === "delete" && candidates.tilde) {
    const raw = rawSlice(node, source);
    if (raw === null || (raw.startsWith("~~") && raw.endsWith("~~"))) return { char: "~", len: 2 };
  }
  return null;
}

function pushText(tokens: Token[], value: string) {
  if (!value) return;
  const last = tokens.at(-1);
  if (last?.kind === "text") last.value += value;
  else tokens.push({ kind: "text", value });
}

function pushDelim(tokens: Token[], char: "*" | "~", len: number) {
  if (len <= 0) return;
  const last = tokens.at(-1);
  if (last?.kind === "delim" && last.char === char) {
    last.len += len;
    last.origLen += len;
  } else {
    tokens.push({ kind: "delim", char, len, origLen: len, canOpen: false, canClose: false });
  }
}

function tokenizeText(
  node: MdastNode,
  source: string | null,
  candidates: { star: boolean; tilde: boolean },
  tokens: Token[],
) {
  const value = node.value ?? "";
  if (!value) return;
  const allowed = unescapedDelimiterOffsets(value, rawSlice(node, source));
  const isAllowed = (index: number) => !allowed || allowed.has(index);
  let start = 0;
  let i = 0;
  while (i < value.length) {
    const ch = value[i]!;
    if (candidates.star && ch === "*" && isAllowed(i)) {
      let end = i + 1;
      while (end < value.length && value[end] === "*" && isAllowed(end)) end++;
      pushText(tokens, value.slice(start, i));
      pushDelim(tokens, "*", end - i);
      i = end;
      start = i;
      continue;
    }
    if (candidates.tilde && ch === "~" && isAllowed(i)) {
      let end = i + 1;
      while (end < value.length && value[end] === "~" && isAllowed(end)) end++;
      if (end - i === 2) {
        pushText(tokens, value.slice(start, i));
        pushDelim(tokens, "~", 2);
        i = end;
        start = i;
        continue;
      }
      i = end;
      continue;
    }
    i += 1;
  }
  pushText(tokens, value.slice(start));
}

function flattenChildren(
  children: MdastNode[],
  source: string | null,
  candidates: { star: boolean; tilde: boolean },
  tokens: Token[],
) {
  for (const child of children) {
    if (child.type === "text") {
      tokenizeText(child, source, candidates, tokens);
      continue;
    }
    if (BOUNDARY_PHRASING.has(child.type)) {
      processBoundaryPhrasing(child, source);
      tokens.push({ kind: "node", node: child });
      continue;
    }
    if (INLINE_DECORATION.has(child.type) && Array.isArray(child.children)) {
      const delim = delimiterForNode(child, source, candidates);
      if (delim) {
        pushDelim(tokens, delim.char, delim.len);
        flattenChildren(child.children, source, candidates, tokens);
        pushDelim(tokens, delim.char, delim.len);
      } else {
        const inner = scanCandidates(child.children, source);
        if (inner.star || inner.tilde) {
          child.children = resolvePhrasingChildren(child.children, source, inner);
        }
        tokens.push({ kind: "node", node: child });
      }
      continue;
    }
    tokens.push({ kind: "node", node: child });
  }
}

function neighborChar(token: Token | undefined, side: "before" | "after"): string | undefined {
  if (!token) return undefined;
  if (token.kind === "text") return side === "before" ? token.value.at(-1) : token.value[0];
  if (token.kind === "delim") return token.char;
  return token.node.type === "break" ? "\n" : "x";
}

function collapseTokens(tokens: Token[]): MdastNode[] {
  const out: MdastNode[] = [];
  const pushLiteral = (text: string) => {
    if (!text) return;
    const prev = out.at(-1);
    if (prev?.type === "text" && typeof prev.value === "string") prev.value += text;
    else out.push({ type: "text", value: text });
  };
  for (const token of tokens) {
    if (token.kind === "node") {
      out.push(token.node);
    } else if (token.kind === "text") {
      pushLiteral(token.value);
    } else if (token.len > 0) {
      pushLiteral(token.char.repeat(token.len));
    }
  }
  return out;
}

function resolvePhrasingChildren(
  children: MdastNode[],
  source: string | null,
  candidates: { star: boolean; tilde: boolean },
): MdastNode[] {
  const tokens: Token[] = [];
  flattenChildren(children, source, candidates, tokens);
  for (let i = 0; i < tokens.length; i++) {
    const token = tokens[i]!;
    if (token.kind !== "delim") continue;
    const before = neighborChar(tokens[i - 1], "before");
    const after = neighborChar(tokens[i + 1], "after");
    token.canOpen = Boolean(after && !SPACE_RE.test(after));
    token.canClose = Boolean(before && !SPACE_RE.test(before));
  }

  let index = 0;
  while (index < tokens.length) {
    const closer = tokens[index]!;
    if (closer.kind !== "delim" || !closer.canClose || closer.len === 0) {
      index += 1;
      continue;
    }
    let openIdx = index - 1;
    let matched = false;
    while (openIdx >= 0) {
      const opener = tokens[openIdx]!;
      if (
        opener.kind === "delim"
        && opener.char === closer.char
        && opener.canOpen
        && opener.len > 0
        && openIdx + 1 < index
      ) {
        if (closer.char === "~") {
          if (opener.len === 2 && closer.len === 2) {
            const inner = collapseTokens(tokens.slice(openIdx + 1, index));
            const wrapped: Token = { kind: "node", node: { type: "delete", children: inner } };
            tokens.splice(openIdx, index - openIdx + 1, wrapped);
            index = openIdx + 1;
            matched = true;
            break;
          }
          openIdx -= 1;
          continue;
        }
        // Preserve CommonMark rule of 3 for intraword/mixed-length `*` runs.
        if (
          (opener.canClose || closer.canOpen)
          && (opener.origLen + closer.origLen) % 3 === 0
          && (opener.origLen % 3 !== 0 || closer.origLen % 3 !== 0)
        ) {
          openIdx -= 1;
          continue;
        }
        const use = opener.len >= 2 && closer.len >= 2 ? 2 : 1;
        const inner = collapseTokens(tokens.slice(openIdx + 1, index));
        const wrapped: Token = {
          kind: "node",
          node: { type: use === 2 ? "strong" : "emphasis", children: inner },
        };
        opener.len -= use;
        closer.len -= use;
        const replacement: Token[] = [];
        if (opener.len > 0) replacement.push(opener);
        replacement.push(wrapped);
        if (closer.len > 0) replacement.push(closer);
        const nextIndex = openIdx + replacement.length - (closer.len > 0 ? 1 : 0);
        tokens.splice(openIdx, index - openIdx + 1, ...replacement);
        index = nextIndex;
        matched = true;
        break;
      }
      openIdx -= 1;
    }
    if (!matched) index += 1;
  }

  return collapseTokens(tokens);
}

function processBoundaryPhrasing(node: MdastNode, source: string | null) {
  if (!Array.isArray(node.children)) return;
  const candidates = scanCandidates(node.children, source);
  if (candidates.star || candidates.tilde) {
    node.children = resolvePhrasingChildren(node.children, source, candidates);
  } else {
    walkChildren(node.children, source);
  }
}

function walkChildren(children: MdastNode[], source: string | null) {
  for (const child of children) {
    if (BOUNDARY_PHRASING.has(child.type)) {
      processBoundaryPhrasing(child, source);
    } else if (
      (BLOCK_CONTAINERS.has(child.type) || INLINE_DECORATION.has(child.type))
      && Array.isArray(child.children)
    ) {
      walkChildren(child.children, source);
    }
  }
}

/**
 * Remark plugin that repairs CommonMark emphasis (`*`, `**`, `***`) and GFM strikethrough (`~~`)
 * when delimiters border CJK punctuation or inline elements such as inline code.
 */
export function remarkCjkEmphasis() {
  return (tree: MdastNode, file?: { value?: unknown }) => {
    const source = typeof file?.value === "string" ? file.value : null;
    if (Array.isArray(tree.children)) walkChildren(tree.children, source);
  };
}
