import { useId, useState } from "react";
import { Bot, Brain, ChevronRight, Wrench } from "lucide-react";
import type { TranscriptMessage } from "./protocol";
import type { Translate } from "./i18n";

/**
 * Read-only recorded activity. Receiving new output never opens a disclosure.
 * hit：對話搜尋命中這張卡的內容時由上層傳入，暫時展開；關掉搜尋就回到使用者原本的選擇。
 */
export function ConversationActivity({ message, t, hit = false }: { message: TranscriptMessage; t: Translate; hit?: boolean }) {
  const [open, setOpen] = useState(false);
  const bodyId = useId();
  const parts = message.parts ?? [];
  if (!parts.length) return <small className="tap-truncated">{t("activityTruncated")}</small>;
  const expanded = open || hit;
  const reasoning = parts[0]?.kind === "reasoning";
  const call = parts.find((part) => part.kind === "tool_call");
  const name = call?.toolName ?? parts.find((part) => part.toolName)?.toolName;
  const subagent = !reasoning && !call && parts.some((part) => part.kind === "tool_result" && part.toolName === "Agent");
  const label = t(reasoning ? "reasoningDetails" : call ? "toolCall" : subagent ? "subagentFinished" : "toolResult");
  const Icon = reasoning ? Brain : subagent ? Bot : Wrench;
  return <section className={`tap-activity${reasoning ? " is-reasoning" : ""}`} data-anchor={message.id}>
    <button type="button" className="tap-activity-toggle" aria-expanded={expanded} aria-controls={bodyId}
      onClick={() => setOpen(!expanded)}>
      <Icon size={14} className="tap-activity-icon" aria-hidden />
      <span>{label}{name && !subagent ? ` · ${name}` : ""}</span>
      <small>{t(expanded ? "collapse" : "expand")}</small>
      <ChevronRight size={13} className={`tap-activity-caret${expanded ? " is-open" : ""}`} aria-hidden />
    </button>
    <div id={bodyId} className="tap-activity-body" hidden={!expanded}>
      {expanded && parts.map((part) => <div className="tap-activity-part" key={part.id}>
        {!reasoning && !subagent && <p>{t(part.kind === "tool_call" ? "toolInput" : "toolOutput")}</p>}
        <pre data-find=""><code>{part.text}</code></pre>
        {part.truncated && <small className="tap-truncated">{t("truncated")}</small>}
      </div>)}
    </div>
  </section>;
}
