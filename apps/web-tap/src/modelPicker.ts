import type { ModelOption } from "./protocol";

/** Strip trailing `(effort)` or `[1m]` context-window tags so provider/model IDs compare consistently. */
export function normalizeModelKey(value: string | null | undefined): string {
  let text = (value ?? "").trim();
  if (!text) return "";
  const effortParen = text.lastIndexOf("(");
  if (effortParen > 0 && text.endsWith(")")) {
    const inner = text.slice(effortParen + 1, -1).trim();
    if (inner && !/\s/.test(inner)) text = text.slice(0, effortParen).trimEnd();
  }
  const bracketOpen = text.lastIndexOf("[");
  if (bracketOpen > 0 && text.endsWith("]")) {
    const suffix = text.slice(bracketOpen + 1, -1).trim();
    if (/^[A-Za-z0-9]{1,16}$/.test(suffix)) text = text.slice(0, bracketOpen).trimEnd();
  }
  return text.toLowerCase();
}

export function sameModelId(a: string | null | undefined, b: string | null | undefined): boolean {
  const left = normalizeModelKey(a);
  const right = normalizeModelKey(b);
  return Boolean(left) && left === right;
}

/** Find the catalog option matching the active model ID, allowing unambiguous slash-prefix omission. */
export function findMatchingModel(
  models: readonly ModelOption[],
  currentModel: string | null | undefined,
): ModelOption | undefined {
  const raw = (currentModel ?? "").trim();
  if (!raw || !models.length) return undefined;
  const exact = models.find((item) => item.id === raw);
  if (exact) return exact;
  const norm = normalizeModelKey(raw);
  if (!norm) return undefined;
  const normalizedExact = models.find((item) => normalizeModelKey(item.id) === norm);
  if (normalizedExact) return normalizedExact;

  const suffixMatches = models.filter((item) => {
    const itemNorm = normalizeModelKey(item.id);
    if (!itemNorm) return false;
    return itemNorm.endsWith(`/${norm}`) || norm.endsWith(`/${itemNorm}`);
  });
  return suffixMatches.length === 1 ? suffixMatches[0] : undefined;
}

export type FormattedModelMeta = {
  title: string;
  tag?: string;
  sub?: string;
};

/** Split "Model · Provider" labels and strip repetitive "via ..." noise into clean UI slots. */
export function formatModelMeta(option: ModelOption, fallbackTitle?: string): FormattedModelMeta {
  const rawLabel = (option.label || fallbackTitle || option.id).trim();
  const dotParts = rawLabel.split(" · ").map((part) => part.trim()).filter(Boolean);
  const title = dotParts[0] || rawLabel || option.id;
  const labelTags = dotParts.slice(1);
  let tag = labelTags[0];

  const desc = (option.description ?? "").trim();
  let sub: string | undefined;
  if (desc) {
    const descSegments = desc.split(" · ").map((part) => part.trim()).filter(Boolean);
    const remaining: string[] = [];
    for (const seg of descSegments) {
      const lower = seg.toLowerCase();
      if (!tag && lower.startsWith("via ") && seg.length > 4) {
        tag = seg.slice(4).trim();
        continue;
      }
      if (tag && (lower === tag.toLowerCase() || lower === `via ${tag.toLowerCase()}`)) {
        continue;
      }
      if (labelTags.some((known) => known.toLowerCase() === lower)) {
        continue;
      }
      remaining.push(seg);
    }
    if (remaining.length) sub = remaining.join(" · ");
  }
  if (!sub && option.id !== title && !option.id.toLowerCase().endsWith(`/${title.toLowerCase()}`)) {
    sub = option.id;
  }
  return {
    title,
    ...(tag ? { tag } : {}),
    ...(sub ? { sub } : {}),
  };
}

const FAMILY_ORDER = ["Claude", "GPT / Codex", "DeepSeek", "Gemini", "Qwen", "GLM", "Kimi"] as const;

export function modelFamily(option: ModelOption, otherLabel: string): string {
  const haystack = `${option.label} ${option.id}`.toLowerCase();
  if (haystack.includes("claude") || haystack.includes("sonnet") || haystack.includes("opus") || haystack.includes("haiku")) {
    return "Claude";
  }
  if (/(?:^|[\s/_-])(?:gpt|codex|o[134](?:-|$)|chatgpt)/.test(haystack)) {
    return "GPT / Codex";
  }
  if (haystack.includes("deepseek")) return "DeepSeek";
  if (haystack.includes("gemini")) return "Gemini";
  if (haystack.includes("qwen")) return "Qwen";
  if (haystack.includes("glm") || haystack.includes("chatglm") || haystack.includes("zhipu")) return "GLM";
  if (haystack.includes("kimi") || haystack.includes("moonshot")) return "Kimi";
  return otherLabel;
}

export type ModelGroup = {
  label: string;
  options: ModelOption[];
};

/** Group options by model family when a large heterogeneous catalog is displayed unfiltered. */
export function groupModelOptions(models: readonly ModelOption[], otherLabel: string): ModelGroup[] {
  if (models.length <= 6) return [{ label: "", options: [...models] }];
  const buckets = new Map<string, ModelOption[]>();
  for (const option of models) {
    const family = modelFamily(option, otherLabel);
    const list = buckets.get(family) ?? [];
    list.push(option);
    buckets.set(family, list);
  }
  if (buckets.size < 2) return [{ label: "", options: [...models] }];

  const ordered: ModelGroup[] = [];
  for (const family of FAMILY_ORDER) {
    const options = buckets.get(family);
    if (options?.length) {
      ordered.push({ label: family, options });
      buckets.delete(family);
    }
  }
  for (const [label, options] of buckets) {
    if (label !== otherLabel) ordered.push({ label, options });
  }
  const other = buckets.get(otherLabel);
  if (other?.length) ordered.push({ label: otherLabel, options: other });
  return ordered;
}
