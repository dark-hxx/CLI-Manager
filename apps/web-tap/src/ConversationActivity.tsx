import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { Bot, Brain, ChevronRight, Wrench } from "lucide-react";
import type { TranscriptMessage } from "./protocol";
import type { Translate } from "./i18n";

/**
 * Activity item disclosure: reasoning expands automatically during live execution
 * (`defaultOpen`), then collapses once the turn completes unless pinned open by search.
 * Tool items remain folded until clicked or matched by search.
 */
export function ConversationActivity({
  message, t, hit = false, defaultOpen = false, renderReasoning,
}: {
  message: TranscriptMessage;
  t: Translate;
  hit?: boolean;
  defaultOpen?: boolean;
  renderReasoning?: (text: string) => ReactNode;
}) {
  const parts = message.parts ?? [];
  const reasoning = parts[0]?.kind === "reasoning";
  const autoOpen = Boolean(defaultOpen && reasoning);
  const [userOpen, setUserOpen] = useState<boolean | null>(null);
  const prevAutoOpen = useRef(autoOpen);
  useEffect(() => {
    if (prevAutoOpen.current && !autoOpen) {
      setUserOpen(null);
    }
    prevAutoOpen.current = autoOpen;
  }, [autoOpen]);
  const bodyId = useId();
  if (!parts.length) return <small className="tap-truncated">{t("activityTruncated")}</small>;
  const expanded = (userOpen ?? autoOpen) || hit;
  const call = parts.find((part) => part.kind === "tool_call");
  const name = call?.toolName ?? parts.find((part) => part.toolName)?.toolName;
  const subagent = !reasoning && !call && parts.some((part) => part.kind === "tool_result" && part.toolName === "Agent");
  const label = t(reasoning ? "reasoningDetails" : call ? "toolCall" : subagent ? "subagentFinished" : "toolResult");
  const Icon = reasoning ? Brain : subagent ? Bot : Wrench;
  return <section className={`tap-activity${reasoning ? " is-reasoning" : ""}`} data-anchor={message.id}>
    <button type="button" className="tap-activity-toggle" aria-expanded={expanded} aria-controls={bodyId}
      onClick={() => setUserOpen(!expanded)}>
      <Icon size={14} className="tap-activity-icon" aria-hidden />
      <span>{label}{name && !subagent ? ` · ${name}` : ""}</span>
      <small>{t(expanded ? "collapse" : "expand")}</small>
      <ChevronRight size={13} className={`tap-activity-caret${expanded ? " is-open" : ""}`} aria-hidden />
    </button>
    <div id={bodyId} className="tap-activity-body" hidden={!expanded}>
      {expanded && parts.map((part) => <div className="tap-activity-part" key={part.id}>
        {!reasoning && !subagent && <p>{t(part.kind === "tool_call" ? "toolInput" : "toolOutput")}</p>}
        {reasoning && renderReasoning
          ? <div className="tap-reasoning-md" data-find="">{renderReasoning(part.text)}</div>
          : <pre data-find=""><code>{part.text}</code></pre>}
        {part.truncated && <small className="tap-truncated">{t("truncated")}</small>}
      </div>)}
    </div>
  </section>;
}
