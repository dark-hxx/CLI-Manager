import { useState, type CSSProperties } from "react";
import { ChevronUp, Layers } from "lucide-react";
import type {
  ContextComposition,
  ContextCompositionItem,
  ContextCompositionKind,
  ContextCompositionSegment,
} from "../../history/api/contextComposition";
import {
  HeaderPill,
  StatCard,
  TERM_PANEL,
  formatCompactCount,
  formatCount,
  panelColorTint,
  truncatePath,
  useCountUp,
} from "../../stats/api/termStatsUi";
import { useI18n } from "../../../shared/i18n/index";

// 只用侧栏皮肤变量，并以明度台阶区分相邻分类：柔和皮肤下仅靠色相难以分辨。红色留给告警。
const KIND_COLORS: Record<ContextCompositionKind, string> = {
  system: TERM_PANEL.dim,
  tools: panelColorTint(TERM_PANEL.magenta, 70, TERM_PANEL.card),
  mcp: panelColorTint(TERM_PANEL.blue, 70, TERM_PANEL.fg),
  skills: TERM_PANEL.yellow,
  memory: panelColorTint(TERM_PANEL.cyan, 70, TERM_PANEL.card),
  files: panelColorTint(TERM_PANEL.green, 50, TERM_PANEL.fg),
  toolResults: panelColorTint(TERM_PANEL.yellow, 70, TERM_PANEL.card),
  conversation: TERM_PANEL.cyan,
  inferred: TERM_PANEL.dim,
};

// 推算部分用斜纹，与已识别的分类在形状上也能区分。
function fillStyle(kind: ContextCompositionKind): CSSProperties {
  const color = KIND_COLORS[kind];
  if (kind !== "inferred") return { backgroundColor: color };
  return {
    backgroundColor: panelColorTint(color, 18),
    backgroundImage: `repeating-linear-gradient(135deg, ${panelColorTint(color, 70)} 0 2px, transparent 2px 5px)`,
  };
}

function formatShare(tokens: number, total: number): string {
  const percent = total > 0 ? (tokens / total) * 100 : 0;
  return percent > 0 && percent < 0.1 ? "<0.1%" : `${percent.toFixed(1)}%`;
}

export type ContextCompositionNotice = "ssh" | "agent" | "waiting";

function SegmentItems({ segment }: { segment: ContextCompositionSegment }) {
  const { t } = useI18n();
  const isPath = segment.kind === "files" || segment.kind === "memory";
  const largest = Math.max(1, ...segment.items.map((item) => item.tokens));
  const itemLabel = (item: ContextCompositionItem) => {
    if (item.key === "rest") return t("termStats.contextComposition.item.rest", { count: item.count });
    if (item.key) return t(`termStats.contextComposition.item.${item.key}`);
    return isPath ? truncatePath(item.label, 2) : item.label;
  };

  return (
    <ul
      className="mt-0.5 space-y-1 rounded-lg border px-2 py-1.5"
      style={{ backgroundColor: TERM_PANEL.cardInner, borderColor: TERM_PANEL.border }}
    >
      {segment.items.map((item) => (
        <li key={item.key ?? item.label} title={`${item.label || itemLabel(item)}\n${formatCount(item.tokens)} Token`}>
          <div className="flex items-baseline gap-2 text-[10px] leading-4">
            <span className="min-w-0 flex-1 truncate" style={{ color: TERM_PANEL.fg }}>
              {itemLabel(item)}
              {item.key !== "rest" && item.count > 1 && <span style={{ color: TERM_PANEL.dim }}> ×{item.count}</span>}
            </span>
            <span className="shrink-0 tabular-nums" style={{ color: TERM_PANEL.dim }}>{formatCompactCount(item.tokens)}</span>
          </div>
          <div className="h-[2px] rounded-full" style={{ backgroundColor: TERM_PANEL.track }}>
            <div
              className="h-full rounded-full transition-[width] duration-500 ease-out"
              style={{ ...fillStyle(segment.kind), width: `${(item.tokens / largest) * 100}%` }}
            />
          </div>
        </li>
      ))}
    </ul>
  );
}

function CompositionBody({ composition }: { composition: ContextComposition }) {
  const { t } = useI18n();
  const [hovered, setHovered] = useState<ContextCompositionKind | null>(null);
  const [expanded, setExpanded] = useState<ContextCompositionKind | null>(null);
  const { segments, totalTokens } = composition;
  const expandedSegment = segments.find((segment) => segment.kind === expanded) ?? null;
  const active = segments.find((segment) => segment.kind === hovered) ?? expandedSegment;
  const focus = active ?? segments.reduce((max, segment) => (segment.tokens > max.tokens ? segment : max));
  const toggle = (kind: ContextCompositionKind) => setExpanded((current) => (current === kind ? null : kind));
  const kindLabel = (kind: ContextCompositionKind) => t(`termStats.contextComposition.kind.${kind}`);

  return (
    <div onMouseLeave={() => setHovered(null)}>
      {/* 读数行默认显示占用最多的分类，悬停、聚焦或展开时切换为对应分类；始终一行，避免跳动。 */}
      <div className="flex items-baseline justify-between gap-2 text-[11px] leading-5">
        <span className="min-w-0 truncate" style={{ color: TERM_PANEL.dim }}>
          {active ? kindLabel(focus.kind) : t("termStats.contextComposition.largest")}
        </span>
        <span className="flex min-w-0 gap-1.5 tabular-nums" style={{ color: TERM_PANEL.fg }}>
          <span className="truncate">{active ? formatCompactCount(focus.tokens) : kindLabel(focus.kind)}</span>
          <span className="shrink-0">{formatShare(focus.tokens, totalTokens)}</span>
        </span>
      </div>

      {/* 构成条只是图例按钮的鼠标快捷入口；键盘与读屏操作由图例承担。可点区域比 6px 的条略高。 */}
      <div className="flex w-full gap-px" aria-hidden="true">
        {segments.map(({ kind, tokens }) => (
          <div
            key={kind}
            className="group/segment flex h-[14px] min-w-[2px] cursor-pointer items-center transition-[flex-grow] duration-700 ease-out"
            style={{ flexGrow: tokens / totalTokens, flexBasis: 0 }}
            onMouseEnter={() => setHovered(kind)}
            onClick={() => toggle(kind)}
          >
            <div
              className="h-1.5 w-full transition-opacity duration-200 group-first/segment:rounded-l-full group-last/segment:rounded-r-full"
              style={{ ...fillStyle(kind), opacity: active && active.kind !== kind ? 0.32 : 1 }}
            />
          </div>
        ))}
      </div>

      {/* 字号写在容器上：Mantine 全局的 button { font: inherit } 会覆盖按钮自身的 Tailwind 字号与行高。 */}
      <div
        className="-mx-1 grid gap-x-2 text-[10px] leading-4"
        style={{ gridTemplateColumns: "repeat(auto-fit, minmax(108px, 1fr))" }}
      >
        {segments.map(({ kind, tokens }) => {
          const highlighted = active?.kind === kind;
          return (
            <button
              key={kind}
              type="button"
              className="ui-focus-ring flex min-w-0 items-center gap-1 rounded px-1 text-left transition-[background-color] duration-200"
              style={{ backgroundColor: highlighted ? panelColorTint(KIND_COLORS[kind], 16) : "transparent" }}
              aria-expanded={expanded === kind}
              title={`${kindLabel(kind)}\n${formatCount(tokens)} Token`}
              onMouseEnter={() => setHovered(kind)}
              onFocus={() => setHovered(kind)}
              onBlur={() => setHovered(null)}
              onClick={() => toggle(kind)}
            >
              <span className="h-1.5 w-1.5 shrink-0 rounded-full" style={fillStyle(kind)} />
              <span className="min-w-0 flex-1 truncate" style={{ color: highlighted ? TERM_PANEL.fg : TERM_PANEL.dim }}>
                {kindLabel(kind)}
              </span>
              <span className="shrink-0 tabular-nums" style={{ color: TERM_PANEL.fg }}>{formatShare(tokens, totalTokens)}</span>
            </button>
          );
        })}
      </div>

      {expandedSegment && expandedSegment.items.length > 0 && (
        <div className="mt-1.5 text-[10px] leading-4">
          <button
            type="button"
            className="ui-focus-ring flex w-full items-center gap-1 rounded text-left"
            style={{ color: TERM_PANEL.fg }}
            onClick={() => setExpanded(null)}
            aria-label={t("termStats.contextComposition.collapse", { name: kindLabel(expandedSegment.kind) })}
          >
            <span className="h-1.5 w-1.5 shrink-0 rounded-full" style={fillStyle(expandedSegment.kind)} />
            <span className="min-w-0 flex-1 truncate font-semibold">{kindLabel(expandedSegment.kind)}</span>
            <ChevronUp size={11} className="shrink-0" style={{ color: TERM_PANEL.dim }} />
          </button>
          <SegmentItems segment={expandedSegment} />
        </div>
      )}

      <p className="mt-1 text-[9px] leading-[14px]" style={{ color: TERM_PANEL.dim }}>
        {t(composition.coverage === "full" ? "termStats.contextComposition.noteFull" : "termStats.contextComposition.notePartial")}
      </p>
    </div>
  );
}

export function ContextCompositionCard({ composition, failed, notice }: {
  composition: ContextComposition | null;
  failed: boolean;
  /** 不发请求的原因；为空表示会话已绑定且受支持。 */
  notice: ContextCompositionNotice | null;
}) {
  const { t } = useI18n();
  const ready = !notice && composition?.status === "ready" ? composition : null;
  const animatedTotal = useCountUp(ready?.totalTokens ?? 0);
  const message = notice === "ssh"
    ? t("termStats.contextComposition.sshUnsupported")
    : notice === "agent" || composition?.status === "unsupported"
      ? t("termStats.contextComposition.agentUnsupported")
      : notice === "waiting" || composition?.status === "noRequest"
        ? t("termStats.contextComposition.waiting")
        : failed ? t("termStats.contextComposition.failed") : t("termStats.contextComposition.loading");

  return (
    <StatCard
      icon={<Layers size={13} />}
      iconColor={TERM_PANEL.blue}
      title={t("termStats.contextComposition.title")}
      headerRight={ready && <HeaderPill color={TERM_PANEL.blue}>{formatCompactCount(animatedTotal)}</HeaderPill>}
    >
      {ready ? <CompositionBody composition={ready} /> : (
        <>
          <div className="h-1.5 rounded-full" style={{ backgroundColor: TERM_PANEL.track }} aria-hidden="true" />
          <p className="mt-2 text-[10px] leading-4" style={{ color: TERM_PANEL.dim }}>{message}</p>
        </>
      )}
    </StatCard>
  );
}
