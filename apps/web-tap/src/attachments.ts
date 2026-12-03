import type { JsonObject, JsonValue } from "./protocol";

export type PromptAttachment = {
  fileName: string;
  raw: string;
  kind: "image" | "file";
  label?: string;
};

export type AttachmentSource = string | { pasteText?: string };

export const ATTACHMENT_PREVIEW_LIMIT = 64;

const IMAGE_EXT = /\.(png|jpe?g|webp|gif|bmp)$/i;
const WINDOWS_DRIVE_PATH = /^[A-Za-z]:[\\/]/;
const UNIX_ABS_PATH = /^\//;
const UNSAFE_FILE_CHARS = /[\\/:*?"<>|\x00-\x1f\x7f]/;
const APP_DIRS = new Set([".cli-manager", "cli-manager", "com.cli-manager.app"]);

const MIME_BY_EXT: Record<string, string> = {
  png: "image/png",
  jpg: "image/jpeg",
  jpeg: "image/jpeg",
  webp: "image/webp",
  gif: "image/gif",
  bmp: "image/bmp",
};

const previewCache = new Map<string, string>();
const inFlightPreviews = new Map<string, Promise<string | null>>();

/** Verify a filename is a safe single-segment attachment name with no traversal or path separators. */
export function isSafeAttachmentFileName(name: string): boolean {
  if (!name || name.length > 255) return false;
  if (name === "." || name === ".." || name.startsWith(".") || name.endsWith(".") || /^\s|\s$/.test(name)) return false;
  if (UNSAFE_FILE_CHARS.test(name)) return false;
  return true;
}

/** Verify a filename is a safe single-segment image filename. */
export function isImageAttachmentFileName(name: string): boolean {
  if (!isSafeAttachmentFileName(name)) return false;
  const dot = name.lastIndexOf(".");
  return dot > 0 && IMAGE_EXT.test(name);
}

/** Infer an image MIME type from a filename, falling back to a validated `image/*` type or JPEG. */
export function mimeTypeFromFileName(fileName: string, fallbackType?: string): string {
  const dot = fileName.lastIndexOf(".");
  const ext = dot >= 0 ? fileName.slice(dot + 1).toLowerCase() : "";
  if (ext && MIME_BY_EXT[ext]) return MIME_BY_EXT[ext];
  if (fallbackType && /^image\/(png|jpeg|webp|gif|bmp)$/i.test(fallbackType)) return fallbackType.toLowerCase();
  return "image/jpeg";
}

/** Build a data URL from uploaded base64 bytes and file metadata. */
export function dataUrlFromBase64(dataBase64: string, fileName: string, fallbackType?: string): string {
  return `data:${mimeTypeFromFileName(fileName, fallbackType)};base64,${dataBase64}`;
}

function unquoteShellToken(token: string): string | null {
  const trimmed = token.trim();
  if (!trimmed) return null;
  if (trimmed.startsWith("'") && trimmed.endsWith("'") && trimmed.length >= 2) {
    if (!/^'(?:[^'\r\n]|''|'\\'')*'$/.test(trimmed)) return null;
    return trimmed.slice(1, -1).replace(/'\\''/g, "'").replace(/''/g, "'");
  }
  if (trimmed.startsWith('"') && trimmed.endsWith('"') && trimmed.length >= 2) {
    if (!/^"(?:[^"\r\n]|"")*"$/.test(trimmed)) return null;
    return trimmed.slice(1, -1).replace(/""/g, '"');
  }
  return trimmed;
}

function extractFileNameFromAttachmentPath(rawPath: string, imageOnly = false): string | null {
  const path = rawPath.trim();
  if (!path || path.endsWith("/") || path.endsWith("\\")) return null;
  const isWindows = WINDOWS_DRIVE_PATH.test(path);
  const isUnix = UNIX_ABS_PATH.test(path);
  if (!isWindows && !isUnix) return null;
  const segments = path.split(/[\\/]/);
  if (segments.some((segment) => segment === "." || segment === "..")) return null;
  const fileName = segments.at(-1) ?? "";
  const parent = segments.at(-2) ?? "";
  if (parent.toLowerCase() !== "attachments") return null;
  if (!(imageOnly ? isImageAttachmentFileName(fileName) : isSafeAttachmentFileName(fileName))) return null;
  if (isWindows) {
    if (segments.length < 3 || segments.slice(1).some((segment) => !segment)) return null;
    return fileName;
  }
  if (segments.length < 4 || segments.slice(1).some((segment) => !segment)) return null;
  const grandParent = (segments.at(-3) ?? "").toLowerCase();
  const isWslMount = segments[1] === "mnt" && /^[a-z]$/i.test(segments[2] ?? "") && segments.length >= 5;
  const isAppPortable = grandParent === "data" && /cli-manager/i.test(segments.at(-4) ?? "");
  if (!APP_DIRS.has(grandParent) && !isWslMount && !isAppPortable) return null;
  return fileName;
}

function readTagAttr(attrs: string, name: string): string | undefined {
  const match = new RegExp(`(?:^|\\s)${name}\\s*=\\s*(?:"([^"]*)"|'([^']*)')`, "i").exec(attrs);
  return match ? (match[1] ?? match[2] ?? "") : undefined;
}

function parseImageTag(token: string): { fileName: string; label?: string } | null {
  const match = /^<image\b([^>]*)>(?:\s*<\/image>)?$/i.exec(token.trim());
  if (!match) return null;
  const attrs = match[1] ?? "";
  const pathAttr = readTagAttr(attrs, "path");
  const nameAttr = readTagAttr(attrs, "name")?.trim();
  if (pathAttr !== undefined) {
    const fileName = extractFileNameFromAttachmentPath(pathAttr, true);
    if (!fileName) return null;
    return { fileName, ...(nameAttr ? { label: nameAttr } : {}) };
  }
  if (nameAttr && isImageAttachmentFileName(nameAttr)) {
    return { fileName: nameAttr, label: nameAttr };
  }
  return null;
}

/** Extract a safe single-segment filename from an attachment path token or `<image>` tag. */
export function extractAttachmentFileName(token: string, options?: { imageOnly?: boolean }): string | null {
  const trimmed = token.trim();
  if (!trimmed) return null;
  if (trimmed.startsWith("<")) return parseImageTag(trimmed)?.fileName ?? null;
  const unquoted = unquoteShellToken(trimmed);
  if (!unquoted) return null;
  return extractFileNameFromAttachmentPath(unquoted, Boolean(options?.imageOnly));
}

type LineRemoval = { text: string; removed: boolean };

function stripLineAttachments(
  line: string,
  seen: Map<string, PromptAttachment>,
): LineRemoval {
  let out = "";
  let index = 0;
  let removed = false;

  const pushSpaceClean = (chunk: string) => {
    if (removed && out.endsWith(" ") && chunk.startsWith(" ")) {
      out += chunk.slice(1);
    } else {
      out += chunk;
    }
  };

  while (index < line.length) {
    // Preserve inline code spans verbatim.
    if (line[index] === "`") {
      const tickMatch = /^`+/.exec(line.slice(index))!;
      const ticks = tickMatch[0];
      const close = line.indexOf(ticks, index + ticks.length);
      if (close !== -1) {
        const span = line.slice(index, close + ticks.length);
        pushSpaceClean(span);
        index = close + ticks.length;
        continue;
      }
    }

    // Match <image ...>...</image> tags.
    if (line[index] === "<" && /^<image\b/i.test(line.slice(index))) {
      const tagMatch = /^<image\b[^>]*>(?:\s*<\/image>)?/i.exec(line.slice(index));
      if (tagMatch) {
        const parsed = parseImageTag(tagMatch[0]);
        if (parsed) {
          if (!seen.has(parsed.fileName)) {
            seen.set(parsed.fileName, {
              fileName: parsed.fileName,
              raw: tagMatch[0],
              kind: "image",
              ...(parsed.label ? { label: parsed.label } : {}),
            });
          }
          removed = true;
          index += tagMatch[0].length;
          continue;
        }
      }
    }

    // Match single-quoted or double-quoted path tokens.
    if (line[index] === "'" || line[index] === '"') {
      const quoteRegex = line[index] === "'"
        ? /^'(?:[^'\r\n]|''|'\\'')*'/
        : /^"(?:[^"\r\n]|"")*"/;
      const quoted = quoteRegex.exec(line.slice(index));
      if (quoted) {
        const fileName = extractAttachmentFileName(quoted[0]);
        if (fileName) {
          const kind = isImageAttachmentFileName(fileName) ? "image" : "file";
          if (!seen.has(fileName)) seen.set(fileName, { fileName, raw: quoted[0], kind });
          removed = true;
          index += quoted[0].length;
          continue;
        }
        pushSpaceClean(quoted[0]);
        index += quoted[0].length;
        continue;
      }
    }

    // Match unquoted absolute Windows/Unix paths at token boundaries.
    const atBoundary = index === 0 || /[\s([{"']/.test(line[index - 1]!);
    if (atBoundary) {
      const unquoted = /^(?:[A-Za-z]:[\\/][^\s"'<>|]+|\/[^\s"'<>|]+)/.exec(line.slice(index));
      if (unquoted) {
        let candidate = unquoted[0];
        let fileName = extractAttachmentFileName(candidate);
        if (!fileName) {
          const trimmedTail = candidate.replace(/[,;.]+$/, "").replace(/\)$/, (ch) => candidate.includes("(") ? ch : "");
          if (trimmedTail !== candidate) {
            fileName = extractAttachmentFileName(trimmedTail);
            if (fileName) candidate = trimmedTail;
          }
        }
        if (fileName) {
          const kind = isImageAttachmentFileName(fileName) ? "image" : "file";
          if (!seen.has(fileName)) seen.set(fileName, { fileName, raw: candidate, kind });
          removed = true;
          index += candidate.length;
          continue;
        }
      }
    }

    const ch = line[index]!;
    if (removed && (ch === " " || ch === "\t") && (out.length === 0 || out.endsWith(" ") || out.endsWith("\t"))) {
      // Collapse extra horizontal spacing only immediately around a removed token.
      index += 1;
      continue;
    }
    out += ch;
    index += 1;
  }

  if (removed) out = out.replace(/[ \t]+$/, "");
  return { text: out, removed };
}

/**
 * Strip recognized attachment tokens from a user prompt without altering remaining
 * prompt text, internal blank lines, indentation, or fenced/inline code blocks.
 */
export function parsePromptAttachments(text: string): { attachments: PromptAttachment[]; text: string } {
  if (!text) return { attachments: [], text };
  const parts = text.split(/(\r?\n)/);
  const seen = new Map<string, PromptAttachment>();
  const lines: Array<{ text: string; sep: string; dropped: boolean; touched: boolean }> = [];
  let fence: { char: "`" | "~"; len: number } | null = null;

  for (let i = 0; i < parts.length; i += 2) {
    const line = parts[i] ?? "";
    const sep = parts[i + 1] ?? "";
    const fenceMatch = /^[ ]{0,3}(`{3,}|~{3,})(.*)$/.exec(line);
    if (fence) {
      if (fenceMatch && fenceMatch[1]![0] === fence.char && fenceMatch[1]!.length >= fence.len && !fenceMatch[2]!.trim()) {
        fence = null;
      }
      lines.push({ text: line, sep, dropped: false, touched: false });
      continue;
    }
    if (fenceMatch) {
      const char = fenceMatch[1]![0] as "`" | "~";
      const rest = fenceMatch[2] ?? "";
      if (char === "~" || !rest.includes("`")) {
        fence = { char, len: fenceMatch[1]!.length };
      }
      lines.push({ text: line, sep, dropped: false, touched: false });
      continue;
    }
    const result = stripLineAttachments(line, seen);
    const dropped = result.removed && !result.text.trim();
    lines.push({ text: dropped ? "" : result.text, sep, dropped, touched: result.removed });
  }

  const attachments = [...seen.values()];
  if (!attachments.length) return { attachments: [], text };

  // Drop attachment-only lines and collapse blank-line seams directly adjacent to dropped lines.
  const kept: Array<{ text: string; sep: string }> = [];
  let removedBefore = false;
  for (let i = 0; i < lines.length; i += 1) {
    const entry = lines[i]!;
    if (entry.dropped) {
      removedBefore = true;
      continue;
    }
    if (removedBefore && !entry.text.trim()) {
      const atStart = kept.length === 0;
      const atTrailingSplit = i === lines.length - 1 && !entry.sep;
      const prevBlank = kept.length > 0 && !kept.at(-1)!.text.trim();
      if (atStart || atTrailingSplit || prevBlank) continue;
    }
    removedBefore = false;
    kept.push({ text: entry.text, sep: entry.sep });
  }

  // Trim trailing blank lines only when a trailing attachment line was removed.
  if (removedBefore) {
    while (kept.length > 0 && !kept.at(-1)!.text.trim()) kept.pop();
  }
  if (kept.length > 0 && !text.endsWith("\n") && !text.endsWith("\r")) {
    kept[kept.length - 1] = { text: kept.at(-1)!.text, sep: "" };
  } else if (kept.length > 0 && lines.at(-1)?.dropped) {
    kept[kept.length - 1] = { text: kept.at(-1)!.text, sep: "" };
  }

  const cleaned = kept.map((entry, index) => (index < kept.length - 1 ? `${entry.text}${entry.sep || "\n"}` : `${entry.text}${entry.sep}`)).join("");
  return { attachments, text: cleaned };
}

/** Remember a browser-session preview URL in a bounded LRU cache (cap 64 entries). */
export function rememberAttachmentPreview(fileName: string, dataUrl: string): void {
  if (!isImageAttachmentFileName(fileName)) return;
  if (!dataUrl || (!dataUrl.startsWith("data:image/") && !dataUrl.startsWith("blob:"))) return;
  if (previewCache.has(fileName)) previewCache.delete(fileName);
  previewCache.set(fileName, dataUrl);
  while (previewCache.size > ATTACHMENT_PREVIEW_LIMIT) {
    const oldest = previewCache.keys().next().value;
    if (oldest === undefined) break;
    previewCache.delete(oldest);
  }
}

/** Read a cached attachment preview URL and bump its LRU recency. */
export function getAttachmentPreview(fileName: string): string | undefined {
  const url = previewCache.get(fileName);
  if (!url) return undefined;
  previewCache.delete(fileName);
  previewCache.set(fileName, url);
  return url;
}

/** Load an attachment preview via `terminal.read_attachment`, deduplicating concurrent requests. */
export function loadAttachmentPreview(
  fileName: string,
  run: (kind: string, payload: JsonObject) => Promise<JsonValue>,
  scope = "",
): Promise<string | null> {
  if (!isImageAttachmentFileName(fileName)) return Promise.resolve(null);
  const cached = getAttachmentPreview(fileName);
  if (cached) return Promise.resolve(cached);
  const key = scope ? `${scope}\0${fileName}` : fileName;
  const existing = inFlightPreviews.get(key);
  if (existing) return existing;

  const request = (async (): Promise<string | null> => {
    try {
      const result = await run("terminal.read_attachment", { fileName });
      if (!result || typeof result !== "object" || Array.isArray(result)) return null;
      const dataBase64 = typeof result.dataBase64 === "string" ? result.dataBase64 : "";
      const mimeType = typeof result.mimeType === "string" ? result.mimeType : "";
      if (!dataBase64 || !/^image\/[a-z0-9.+-]+$/i.test(mimeType)) return null;
      const dataUrl = `data:${mimeType};base64,${dataBase64}`;
      rememberAttachmentPreview(fileName, dataUrl);
      return dataUrl;
    } catch {
      return null;
    }
  })().finally(() => {
    if (inFlightPreviews.get(key) === request) inFlightPreviews.delete(key);
  });

  inFlightPreviews.set(key, request);
  return request;
}

/** Combine ready attachment tokens with user prompt text on a single-line-safe boundary. */
export function composePromptWithAttachments(attachments: readonly AttachmentSource[], text: string): string {
  const tokens = attachments
    .map((item) => (typeof item === "string" ? item : item.pasteText ?? "").trim())
    .filter(Boolean);
  if (!tokens.length) return text;
  const prefix = tokens.join(" ");
  if (!text.trim()) return prefix;
  const rest = text.replace(/^[ \t]+/, "");
  return rest.startsWith("\n") || rest.startsWith("\r") ? `${prefix}${rest}` : `${prefix} ${rest}`;
}
