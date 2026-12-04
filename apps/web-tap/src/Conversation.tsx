import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import Markdown, { type Components, type Options as MarkdownOptions } from "react-markdown";
import remarkGfm from "remark-gfm";
import {
  ArrowDown, ArrowUpToLine, Check, ChevronDown, CircleAlert, CircleSlash, Copy, FileText,
  Image as ImageIcon, LoaderCircle, MessageSquareDashed, SquareTerminal,
} from "lucide-react";
import type {
  JsonObject, JsonValue, TerminalActivity, TerminalStream, TerminalTranscript, TranscriptMessage, WorkspaceProject,
} from "./protocol";
import { AgentIcon } from "./AgentIcon";
import { getCliAdapter, type RuntimeModelInfo } from "./cliAdapters/index.ts";
import { fill, type Translate } from "./i18n";
import { clock, duration, fullTime, modelName } from "./format";
import { stableTurns, mergeTranscript, type Turn } from "./turns";
import type { createTranscriptSignals } from "./transcriptSignals";
import { ConversationCodeBlock, ConversationCodeI18n } from "./ConversationCodeBlock";
import { ConversationActivity } from "./ConversationActivity";
import { ConversationStep } from "./ConversationStep";
import { SearchProvider, useChatSearch } from "./ChatSearch";
import { TurnRail } from "./ConversationTurnRail";
import { railPrompts, type RailPrompt } from "./rail";
import { captureAnchor, restoreAnchor, scrollToItem, type ScrollAnchor } from "./chatScroll";
import { hitIn, type Hits } from "./chatFind";
import { remarkCjkEmphasis } from "./markdown";
import { latestSessionTodos, processText, stepViews, turnChanges, turnStepBreakdown, type SessionTodos, type StepView, type TurnChanges } from "./tools";
import { getAttachmentPreview, loadAttachmentPreview, parsePromptAttachments } from "./attachments";
import { ImageLightbox, type LightboxImage } from "./ImageLightbox";

const AWAITING_TIMEOUT_MS = 15_000;
const INTERRUPT_SUPPRESS_MS = 2500;
const CHAT_WIDTH_LIMITS = { min: 600, max: 1440, default: 840 } as const;
const REMARK_PLUGINS: NonNullable<MarkdownOptions["remarkPlugins"]> = [
  [remarkGfm, { singleTilde: false }],
  remarkCjkEmphasis,
];
const MARKDOWN_COMPONENTS: Components = {
  a: ({ children, href }) => <a href={href} target="_blank" rel="noopener noreferrer">{children}</a>,
  table: ({ children }) => <div className="tap-table"><table>{children}</table></div>,
  // A stable component type preserves folding/copy state while transcript text refreshes.
  pre: ConversationCodeBlock,
};

type SentBaseline = {
  answerId?: string;
  answerText?: string;
  turnKey?: string;
  interruptedId?: string;
  settledSeq?: number;
};

export type TranscriptTurnState = {
  turnState?: "running" | "idle";
  settledSeq?: number;
};

/** Visible chats use bounded revision reads; legacy/hidden chats never poll full history. */
export function Conversation({
  sessionId, context, run, stream, active, supported, incremental = false, changes, scope = "", chatSize,
  chatWidth, phone = false, onChatWidthPreview, onChatWidthCommit,
  source, hostActivity, interruptedAt = 0, canReadAttachment = false, lastSentAt = 0,
  onTerminal, onReconnect, onBusyChange, onRuntimeModelChange, onTodosChange, onTranscriptTurnState, t,
}: {
  sessionId: string; context: JsonObject; run: (kind: string, payload: JsonObject) => Promise<JsonValue>;
  stream: TerminalStream; active: boolean; supported: boolean; chatSize: number; onTerminal: () => void; onReconnect: () => void; t: Translate;
  chatWidth?: number; phone?: boolean; onChatWidthPreview?: (width: number) => void; onChatWidthCommit?: (width: number) => void;
  incremental?: boolean; changes?: ReturnType<typeof createTranscriptSignals>; scope?: string;
  source?: string | null; hostActivity?: TerminalActivity; interruptedAt?: number;
  canReadAttachment?: boolean; lastSentAt?: number;
  onBusyChange?: (busy: boolean) => void;
  onRuntimeModelChange?: (info: RuntimeModelInfo | null) => void;
  onTodosChange?: (todos: SessionTodos | null) => void;
  onTranscriptTurnState?: (state: TranscriptTurnState | null) => void;
}) {
  const [page, setPage] = useState<TerminalTranscript>();
  const [messages, setMessages] = useState<TranscriptMessage[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState(false);
  const [lightbox, setLightbox] = useState<LightboxImage | null>(null);
  const [awaitingResponse, setAwaitingResponse] = useState(false);
  const awaitTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const handledSentAt = useRef(0);
  const handledInterruptedAt = useRef(0);
  const suppressFlowUntil = useRef(0);
  const sentBaseline = useRef<SentBaseline | undefined>(undefined);
  const handledInterruptMarker = useRef<string | undefined>(undefined);
  const previousHostActivity = useRef<TerminalActivity | undefined>(hostActivity);
  const box = useRef<HTMLDivElement>(null);
  const pinned = useRef(true);
  const [away, setAway] = useState(false);
  const [unread, setUnread] = useState(false);
  const [flowing, setFlowing] = useState(false);
  const flowTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const turnCache = useRef<Turn[]>([]);
  const turns = useMemo(() => (turnCache.current = stableTurns(messages, turnCache.current, { source })), [messages, source]);
  const latestRef = useRef({ turns, messages, page });
  latestRef.current = { turns, messages, page };
  const reading = useRef<{ height: number; top: number } | undefined>(undefined);
  // 讀更早的內容前畫面最上面那一項；換完內容後放回原處，比整體高度差準（上面那一輪重新分組時也對）。
  const anchor = useRef<ScrollAnchor | undefined>(undefined);
  const wrap = useRef<HTMLDivElement>(null);
  const list = useRef<HTMLOListElement>(null);
  const scrolling = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const binding = useRef<string | undefined>(undefined);
  const revision = useRef<string | undefined>(undefined);
  const epoch = useRef<string | undefined>(undefined);
  const generation = useRef(0);
  const identity = JSON.stringify([scope, sessionId, context.projectId, context.worktreeId]);
  const identityRef = useRef(identity);
  identityRef.current = identity;
  const previousIdentity = useRef(identity);
  const busy = useRef(false);
  const again = useRef(false);
  const queuedBefore = useRef<number | undefined>(undefined);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const alive = useRef(true);
  const options = useRef({ active, context, run }); options.current = { active, context, run };

  const clearAwaiting = useCallback(() => {
    clearTimeout(awaitTimer.current);
    awaitTimer.current = undefined;
    sentBaseline.current = undefined;
    setAwaitingResponse(false);
  }, []);

  const clearFlow = useCallback(() => {
    clearTimeout(flowTimer.current);
    flowTimer.current = undefined;
    setFlowing(false);
  }, []);

  const armAwaitingTimer = useCallback(() => {
    clearTimeout(awaitTimer.current);
    awaitTimer.current = setTimeout(() => {
      awaitTimer.current = undefined;
      sentBaseline.current = undefined;
      setAwaitingResponse(false);
    }, AWAITING_TIMEOUT_MS);
  }, []);

  const load = useCallback(async (before?: number) => {
    if (!supported || !options.current.active || document.visibilityState === "hidden") return;
    if (busy.current) { again.current = true; if (before !== undefined) queuedBefore.current = before; return; }
    const owner = generation.current;
    const owns = () => alive.current && generation.current === owner && identityRef.current === identity;
    busy.current = true;
    if (before !== undefined && box.current) {
      reading.current = { height: box.current.scrollHeight, top: box.current.scrollTop };
      anchor.current = captureAnchor(box.current);
    }
    setLoading(true);
    try {
      const result = await options.current.run("terminal.transcript", {
        ...options.current.context, sessionId, includeDetails: true, ...(before !== undefined ? { before } : {}),
        ...(incremental && before === undefined && revision.current ? { revision: revision.current } : {}),
      });
      if (!owns()) return;
      const value = result as unknown as TerminalTranscript;
      if (!value || !Array.isArray(value.messages)) throw new Error("invalid_transcript");
      const changed = value.cliSessionId !== binding.current || (value.epoch !== undefined && value.epoch !== epoch.current);
      binding.current = value.cliSessionId;
      epoch.current = value.epoch;
      revision.current = value.revision;
      if (value.unchanged && !changed) { setError(false); return; }
      setPage((old) => before !== undefined
        ? {
            ...value,
            start: value.start,
            ...(old?.runtimeModel && !value.runtimeModel ? { runtimeModel: old.runtimeModel } : {}),
            ...(old?.turnState && !value.turnState ? { turnState: old.turnState } : {}),
            ...(old?.turnSettledSeq !== undefined && value.turnSettledSeq === undefined
              ? { turnSettledSeq: old.turnSettledSeq }
              : {}),
          }
        : { ...value, start: changed ? value.start : Math.min(old?.start ?? value.start, value.start) });
      setMessages((old) => {
        return mergeTranscript(old, value, changed || !value.available);
      });
      setError(false);
    } catch (caught) {
      // 讀更早的內容失敗：不留讀取前的位置，免得之後的刷新把畫面拉回那裡。
      if (owns() && before !== undefined) { reading.current = undefined; anchor.current = undefined; }
      if (owns() && !(caught instanceof DOMException && caught.name === "AbortError")) setError(true);
    }
    finally {
      if (owns()) {
        busy.current = false;
        setLoading(false);
        if (again.current) {
          again.current = false;
          const nextBefore = queuedBefore.current; queuedBefore.current = undefined;
          timer.current = setTimeout(() => { timer.current = undefined; void load(nextBefore); }, incremental ? 0 : 2000);
        }
      }
    }
  }, [sessionId, supported, incremental, identity]);

  useEffect(() => {
    generation.current++;
    alive.current = true;
    busy.current = false; again.current = false; queuedBefore.current = undefined;
    if (previousIdentity.current !== identity) {
      previousIdentity.current = identity;
      binding.current = undefined; revision.current = undefined; epoch.current = undefined;
      reading.current = undefined; anchor.current = undefined;
      handledSentAt.current = 0; handledInterruptedAt.current = 0; suppressFlowUntil.current = 0;
      handledInterruptMarker.current = undefined; clearAwaiting(); clearFlow(); setLightbox(null);
      pinned.current = true; setMessages([]); setPage(undefined); setError(false); setAway(false); setUnread(false);
    }
    if (active) void load();
    const schedule = () => {
      if (!options.current.active || document.visibilityState === "hidden" || timer.current) return;
      if (busy.current) { again.current = true; return; }
      timer.current = setTimeout(() => { timer.current = undefined; void load(); }, incremental ? 400 : 2000);
    };
    const unsubscribe = stream.subscribe(sessionId, () => {
      if (!options.current.active || document.visibilityState === "hidden") return;
      if (Date.now() >= suppressFlowUntil.current) {
        setFlowing(true);
        clearTimeout(flowTimer.current);
        flowTimer.current = setTimeout(() => setFlowing(false), 4000);
      }
      schedule();
    });
    const unsubscribeChanges = changes?.subscribe(sessionId, schedule);
    // Renews the bounded host lease and recovers lost notifications/final delayed log writes.
    // Never turn this on for hosts whose reader still scans the complete history.
    let fallback: ReturnType<typeof setTimeout> | undefined;
    const check = () => { schedule(); fallback = setTimeout(check, 5000); };
    if (incremental && active && supported) fallback = setTimeout(check, 5000);
    const visible = () => { if (document.visibilityState === "visible") void load(); };
    document.addEventListener("visibilitychange", visible);
    return () => {
      alive.current = false; generation.current++; clearTimeout(timer.current); clearTimeout(fallback);
      timer.current = undefined; unsubscribe(); unsubscribeChanges?.(); document.removeEventListener("visibilitychange", visible);
    };
  }, [active, load, sessionId, stream, incremental, supported, changes, identity, clearAwaiting, clearFlow]);

  useEffect(() => {
    if (!lastSentAt || lastSentAt === handledSentAt.current) return;
    handledSentAt.current = lastSentAt;
    suppressFlowUntil.current = 0;
    const tail = latestRef.current.turns.at(-1);
    const lastAnswer = tail?.answer;
    sentBaseline.current = {
      answerId: lastAnswer?.id,
      answerText: lastAnswer?.text,
      settledSeq: latestRef.current.page?.turnSettledSeq ?? 0,
      ...(tail?.interrupted ? { turnKey: tail.key, interruptedId: tail.interruptMessage?.id } : {}),
    };
    setAwaitingResponse(true);
    armAwaitingTimer();
  }, [lastSentAt, identity, armAwaitingTimer]);

  useEffect(() => {
    if (!interruptedAt || interruptedAt === handledInterruptedAt.current) return;
    handledInterruptedAt.current = interruptedAt;
    suppressFlowUntil.current = Date.now() + INTERRUPT_SUPPRESS_MS;
    clearAwaiting();
    clearFlow();
  }, [interruptedAt, identity, clearAwaiting, clearFlow]);

  useEffect(() => {
    const prev = previousHostActivity.current;
    previousHostActivity.current = hostActivity;
    const settled = hostActivity === "done" || hostActivity === "failed" || hostActivity === "attention"
      || (prev === "running" && hostActivity === "idle");
    if (!settled) return;
    suppressFlowUntil.current = Date.now() + INTERRUPT_SUPPRESS_MS;
    clearAwaiting();
    clearFlow();
  }, [hostActivity, clearAwaiting, clearFlow]);

  useEffect(() => {
    const lastTurn = turns.at(-1);
    const marker = lastTurn?.interrupted
      ? `${lastTurn.key}:${lastTurn.interruptMessage?.id ?? "interrupted"}`
      : undefined;
    if (marker !== handledInterruptMarker.current) {
      handledInterruptMarker.current = marker;
      if (marker) {
        suppressFlowUntil.current = Date.now() + INTERRUPT_SUPPRESS_MS;
        clearAwaiting();
        clearFlow();
        return;
      }
    }
    if (!awaitingResponse) return;
    const base = sentBaseline.current;
    const answerArrived = Boolean(
      lastTurn?.answer && (lastTurn.answer.id !== base?.answerId || lastTurn.answer.text !== base?.answerText),
    );
    const settledByTurnEnd = Boolean(
      page?.turnState === "idle"
      && page.turnSettledSeq !== undefined
      && page.turnSettledSeq > (base?.settledSeq ?? 0),
    );
    if (answerArrived || settledByTurnEnd) {
      clearAwaiting();
      return;
    }
    if (lastTurn && !lastTurn.answer && !lastTurn.interrupted) {
      armAwaitingTimer();
    }
  }, [awaitingResponse, messages, turns, page?.turnState, page?.turnSettledSeq, clearAwaiting, clearFlow, armAwaitingTimer]);

  useLayoutEffect(() => {
    if (!box.current) return;
    if (reading.current) {
      if (!restoreAnchor(box.current, anchor.current)) box.current.scrollTop = reading.current.top + box.current.scrollHeight - reading.current.height;
      reading.current = undefined;
      anchor.current = undefined;
    } else if (pinned.current) box.current.scrollTop = box.current.scrollHeight;
    else setUnread(true);
  }, [messages, awaitingResponse]);
  useEffect(() => () => {
    clearTimeout(flowTimer.current); clearTimeout(scrolling.current); clearTimeout(awaitTimer.current);
  }, []);
  const bottom = () => { if (box.current) box.current.scrollTop = box.current.scrollHeight; setUnread(false); };

  // 跳轉點、搜尋列與對話頂端的按鈕讀更早的內容都走同一個請求，保持同一套閱讀位置。
  const start = supported && page ? page.start : 0;
  const older = useCallback(() => { if (start > 0) void load(start); }, [load, start]);
  const search = useChatSearch({ root: wrap, list, scroller: box, items: turns, more: start > 0, older: loading, onOlder: older, t });
  const railCache = useRef<RailPrompt[]>([]);
  const prompts = useMemo(() => (railCache.current = railPrompts(turns, railCache.current)), [turns]);

  const lastTurn = turns.at(-1);
  const base = sentBaseline.current;
  const sameCompletedAnswer = Boolean(
    lastTurn?.answer && lastTurn.answer.id === base?.answerId && lastTurn.answer.text === base?.answerText,
  );
  const sameInterruptedTurn = Boolean(
    lastTurn?.interrupted && base?.turnKey === lastTurn.key && base?.interruptedId === lastTurn.interruptMessage?.id,
  );
  const pendingNewPrompt = awaitingResponse && (
    turns.length === 0 || sameCompletedAnswer || sameInterruptedTurn
  );

  const openTurn = Boolean(lastTurn && lastTurn.prompt && !lastTurn.answer && !lastTurn.interrupted);
  const settledHost = hostActivity === "done" || hostActivity === "failed" || hostActivity === "attention";
  const transcriptRunning = page?.turnState === "running" && !settledHost && !lastTurn?.interrupted;
  const liveStream = flowing || hostActivity === "running";
  const conversationBusy = Boolean(
    hostActivity === "running"
    || transcriptRunning
    || awaitingResponse
    || (openTurn && flowing && !settledHost),
  );
  const busyReport = useRef(onBusyChange);
  busyReport.current = onBusyChange;
  useEffect(() => {
    busyReport.current?.(conversationBusy);
  }, [conversationBusy]);
  const turnStateReport = useRef(onTranscriptTurnState);
  turnStateReport.current = onTranscriptTurnState;
  useEffect(() => {
    turnStateReport.current?.(
      page?.available ? { turnState: page.turnState, settledSeq: page.turnSettledSeq } : null,
    );
  }, [page?.available, page?.turnState, page?.turnSettledSeq]);

  const latestRawModel = useMemo(() => {
    if (page?.runtimeModel) return page.runtimeModel;
    for (let i = turns.length - 1; i >= 0; i -= 1) {
      const turn = turns[i]!;
      if (turn.answer?.model) return turn.answer.model;
      for (let j = turn.steps.length - 1; j >= 0; j -= 1) {
        if (turn.steps[j]!.model) return turn.steps[j]!.model;
      }
    }
    return undefined;
  }, [page?.runtimeModel, turns]);
  const adapter = getCliAdapter(source);
  const runtimeModel = useMemo(
    () => adapter.parseRuntimeModel(latestRawModel),
    [adapter, latestRawModel],
  );
  const modelReport = useRef(onRuntimeModelChange);
  modelReport.current = onRuntimeModelChange;
  useEffect(() => {
    modelReport.current?.(runtimeModel);
  }, [runtimeModel]);

  const prevTodos = useRef<SessionTodos | null>(null);
  const sessionTodos = useMemo(() => {
    if (typeof latestSessionTodos !== "function") return null;
    const next = latestSessionTodos(turns);
    const prev = prevTodos.current;
    if (!next && !prev) return null;
    if (next && prev && next.items === prev.items && next.explanation === prev.explanation) return prev;
    prevTodos.current = next;
    return next;
  }, [turns]);
  const todosReport = useRef(onTodosChange);
  todosReport.current = onTodosChange;
  useEffect(() => {
    todosReport.current?.(sessionTodos);
  }, [sessionTodos]);

  const [resizingWidth, setResizingWidth] = useState(false);
  const dragRef = useRef<{
    startX: number;
    startWidth: number;
    maxWidth: number;
    latestWidth: number;
    frame: number;
  } | null>(null);
  const clampWidth = useCallback((width: number, maxWidth: number = CHAT_WIDTH_LIMITS.max) => {
    const upper = Math.max(CHAT_WIDTH_LIMITS.min, Math.min(CHAT_WIDTH_LIMITS.max, maxWidth));
    return Math.min(upper, Math.max(CHAT_WIDTH_LIMITS.min, Math.round(width)));
  }, []);
  const finishDrag = useCallback((commit: boolean) => {
    const drag = dragRef.current;
    if (!drag) return;
    dragRef.current = null;
    if (drag.frame) cancelAnimationFrame(drag.frame);
    setResizingWidth(false);
    if (commit) onChatWidthCommit?.(drag.latestWidth);
    else onChatWidthPreview?.(chatWidth ?? CHAT_WIDTH_LIMITS.default);
  }, [chatWidth, onChatWidthCommit, onChatWidthPreview]);
  useEffect(() => () => {
    if (dragRef.current?.frame) cancelAnimationFrame(dragRef.current.frame);
  }, []);

  const notice = !supported ? "noChat" : page?.available === false ? page.reason ?? "missing" : undefined;

  return <SearchProvider value={search.hits}>
    <div ref={wrap} className={`tap-chat-wrap${resizingWidth ? " is-resizing" : ""}`} style={{ "--chat-text": `${chatSize}px` } as CSSProperties}>
      {search.bar}
      {!phone && onChatWidthCommit && <button
        type="button"
        role="separator"
        aria-orientation="vertical"
        aria-label={t("resizeChatWidth")}
        title={t("resizeChatWidth")}
        aria-valuemin={CHAT_WIDTH_LIMITS.min}
        aria-valuemax={CHAT_WIDTH_LIMITS.max}
        aria-valuenow={chatWidth ?? CHAT_WIDTH_LIMITS.default}
        className={`tap-chat-resize-handle${resizingWidth ? " is-resizing" : ""}`}
        onPointerDown={(event) => {
          if (event.button !== 0) return;
          event.preventDefault();
          const containerWidth = wrap.current?.clientWidth || 0;
          const maxWidth = containerWidth > 0
            ? Math.max(CHAT_WIDTH_LIMITS.min, Math.min(CHAT_WIDTH_LIMITS.max, Math.floor(containerWidth - 48)))
            : CHAT_WIDTH_LIMITS.max;
          const columnWidth = wrap.current?.querySelector?.(".tap-chat-column")?.getBoundingClientRect?.().width;
          const startWidth = clampWidth(
            columnWidth && columnWidth > 0 ? columnWidth : (chatWidth ?? CHAT_WIDTH_LIMITS.default),
            maxWidth,
          );
          dragRef.current = { startX: event.clientX, startWidth, maxWidth, latestWidth: startWidth, frame: 0 };
          setResizingWidth(true);
          event.currentTarget.setPointerCapture?.(event.pointerId);
        }}
        onPointerMove={(event) => {
          const drag = dragRef.current;
          if (!drag) return;
          const next = clampWidth(drag.startWidth - (event.clientX - drag.startX) * 2, drag.maxWidth);
          drag.latestWidth = next;
          if (typeof requestAnimationFrame === "function") {
            if (!drag.frame) {
              drag.frame = requestAnimationFrame(() => {
                if (!dragRef.current) return;
                dragRef.current.frame = 0;
                onChatWidthPreview?.(dragRef.current.latestWidth);
              });
            }
          } else {
            onChatWidthPreview?.(next);
          }
        }}
        onPointerUp={(event) => {
          if (!dragRef.current) return;
          event.currentTarget.releasePointerCapture?.(event.pointerId);
          finishDrag(true);
        }}
        onPointerCancel={() => finishDrag(false)}
        onDoubleClick={() => {
          onChatWidthPreview?.(CHAT_WIDTH_LIMITS.default);
          onChatWidthCommit?.(CHAT_WIDTH_LIMITS.default);
        }}
        onKeyDown={(event) => {
          const current = chatWidth ?? CHAT_WIDTH_LIMITS.default;
          const containerWidth = wrap.current?.clientWidth || 0;
          const maxWidth = containerWidth > 0
            ? Math.max(CHAT_WIDTH_LIMITS.min, Math.min(CHAT_WIDTH_LIMITS.max, Math.floor(containerWidth - 48)))
            : CHAT_WIDTH_LIMITS.max;
          if (event.key === "ArrowLeft") {
            event.preventDefault();
            const next = clampWidth(current + 40, maxWidth);
            onChatWidthPreview?.(next);
            onChatWidthCommit?.(next);
          } else if (event.key === "ArrowRight") {
            event.preventDefault();
            const next = clampWidth(current - 40, maxWidth);
            onChatWidthPreview?.(next);
            onChatWidthCommit?.(next);
          } else if (event.key === "Home") {
            event.preventDefault();
            const next = clampWidth(CHAT_WIDTH_LIMITS.default, maxWidth);
            onChatWidthPreview?.(next);
            onChatWidthCommit?.(next);
          }
        }}>
        <span className="tap-chat-resize-bar" aria-hidden="true" />
      </button>}
      <div className="tap-chat" ref={box} onScroll={() => {
        const element = box.current;
        if (!element) return;
        pinned.current = element.scrollHeight - element.clientHeight - element.scrollTop < 48;
        setAway(!pinned.current);
        if (pinned.current) setUnread(false);
        // 往上翻閱時先藏起右上角的搜尋鈕，停下來再出現；跟著新內容捲到底時不動它。
        const frame = wrap.current;
        if (frame && !pinned.current) {
          frame.classList.add("is-scrolling");
          clearTimeout(scrolling.current);
          scrolling.current = setTimeout(() => frame.classList.remove("is-scrolling"), 800);
        }
      }}>
        <div className="tap-chat-column">
          {supported && page && page.start > 0 && <div className="tap-load-older">
            {loading ? <LoaderCircle size={15} className="tap-spin" aria-label={t("loading")} />
              : <button type="button" onClick={() => void load(page.start)}>{t("older")}</button>}
          </div>}
          {notice && <div className="tap-chat-notice" role="status"><MessageSquareDashed size={14} /><p>{t(notice as "noChat")}</p>
            {!supported && <button type="button" className="tap-text-button" onClick={onReconnect}>{t("reconnect")}</button>}
            <button type="button" className="tap-text-button" onClick={onTerminal}><SquareTerminal size={14} />{t("openTerminal")}</button>
          </div>}
          {error && <div className="tap-chat-notice is-error" role="alert"><CircleAlert size={14} aria-hidden /><p>{t("error")}</p>
            <button type="button" className="tap-text-button" onClick={() => void load()}>{t("retry")}</button></div>}
          {loading && !page && <p className="tap-chat-empty" role="status">{t("loading")}</p>}
          {page?.available && !messages.length && !awaitingResponse && <p className="tap-chat-empty">{t("chatEmpty")}</p>}
          <ol className="tap-chat-list" ref={list}>
            {turns.map((turn, index) => <MemoTurnView key={turn.key} turn={turn} source={source}
              isLatest={index === turns.length - 1}
              hostRunning={hostActivity === "running"}
              live={liveStream && index === turns.length - 1}
              awaiting={awaitingResponse && index === turns.length - 1 && !turn.answer && !turn.interrupted}
              canReadAttachment={canReadAttachment} run={run} scope={scope} onPreview={setLightbox}
              hits={search.hits} t={t} />)}
          </ol>
          {pendingNewPrompt && <div className="tap-agent-row is-trailing">
            <div className="tap-agent-avatar is-live" aria-hidden="true">
              <AgentIcon source={source as WorkspaceProject["source"]} size={18} />
            </div>
            <div className="tap-agent-body">
              <div className="tap-agent-head">
                <span className="tap-agent-name">{adapter.displayName}</span>
              </div>
              <div className="tap-turn-live is-trailing" role="status" aria-live="polite">
                <LoaderCircle size={13} className="tap-spin" aria-hidden />
                <span>{t("thinking")}</span>
              </div>
            </div>
          </div>}
        </div>
        {search.layer}
      </div>
      {messages.length > 0 && search.button}
      {supported && <TurnRail prompts={prompts} scroller={box} more={start > 0} older={loading} onOlder={older} t={t} />}
      {away && <button type="button" className="tap-jump" aria-label={t("jumpLatest")} title={t("jumpLatest")} onClick={bottom}>
        <ArrowDown size={17} />{unread && <i aria-hidden />}
      </button>}
      <ImageLightbox image={lightbox} onClose={() => setLightbox(null)} t={t} />
    </div>
  </SearchProvider>;
}

function liveActivityLabel(turn: Turn, views: ReadonlyMap<string, StepView>, t: Translate): string {
  const lastStep = turn.steps.at(-1);
  if (lastStep) {
    const view = views.get(lastStep.id);
    if (view && !view.results.length) {
      const verb = view.label ? t(view.label) : view.rawLabel || view.name;
      return view.summary ? `${verb} · ${view.summary}` : verb;
    }
    if (lastStep.parts?.[0]?.kind === "reasoning") return t("reasoningDetails");
  }
  return t("thinking");
}

/**
 * Process details open automatically while a turn is actively running (and auto-expand
 * reasoning text), then fold cleanly once the final answer arrives.
 * hits：對話搜尋命中收起來的過程或長提問時暫時展開；關掉搜尋就回到使用者原本的選擇。
 */
const MemoTurnView = memo(TurnView);
function TurnView({
  turn, live, awaiting = false, isLatest = true, hostRunning = false, source, canReadAttachment = false,
  run, scope = "", onPreview, hits, t,
}: {
  turn: Turn; live: boolean; awaiting?: boolean; isLatest?: boolean; hostRunning?: boolean; source?: string | null; canReadAttachment?: boolean;
  run?: (kind: string, payload: JsonObject) => Promise<JsonValue>; scope?: string;
  onPreview?: (image: LightboxImage) => void; hits?: Hits | null; t: Translate;
}) {
  const steps = turn.steps.length;
  const hasAnswer = Boolean(turn.answer);
  // 工具步驟的摘要只在這一輪的內容換了時重算；同一個呼叫與結果沿用上一次推導的結果。
  const views = useMemo(() => stepViews(turn.steps), [turn.steps]);
  const changes = useMemo(() => turnChanges(turn, views), [turn, views]);
  const breakdown = useMemo(() => turnStepBreakdown(turn.steps, views), [turn.steps, views]);
  const hasFailedStep = breakdown.failed > 0;
  const promptParsed = useMemo(() => turn.prompt ? parsePromptAttachments(turn.prompt.text) : undefined, [turn.prompt]);
  const processHit = useMemo(() => Boolean(hits) && hitIn(processText(turn.steps, views), hits), [hits, turn.steps, views]);
  const model = modelName(turn.answer?.model ?? turn.steps.at(-1)?.model);
  const showLive = (live || awaiting) && !turn.answer && !turn.interrupted && !turn.recaps?.length;
  const turnInProgress = Boolean(
    isLatest && !turn.interrupted && !turn.recaps?.length
    && (hostRunning || (!hasAnswer && (live || awaiting || steps > 0))),
  );

  const [autoOpen, setAutoOpen] = useState<boolean>(() => turnInProgress);
  const [userOpen, setUserOpen] = useState<boolean | null>(null);
  const prevInProgress = useRef(turnInProgress);
  useEffect(() => {
    if (turnInProgress && !prevInProgress.current) {
      setAutoOpen(true);
    } else if (!turnInProgress && prevInProgress.current) {
      setAutoOpen(false);
      setUserOpen(null);
    }
    prevInProgress.current = turnInProgress;
  }, [turnInProgress]);
  const open = userOpen ?? autoOpen;
  const expanded = open || processHit;
  const [mounted, setMounted] = useState(expanded);
  useEffect(() => { if (expanded) setMounted(true); }, [expanded]);

  const renderReasoning = useCallback((text: string) => renderMarkdown(text, t), [t]);
  const label = steps
    ? (showLive
      ? fill(t("workingSteps"), { n: steps })
      : turn.elapsed !== undefined
        ? fill(t("completedIn"), { time: duration(turn.elapsed) })
        : fill(t("completedSteps"), { n: steps }))
    : turn.elapsed !== undefined ? fill(t("workedFor"), { time: duration(turn.elapsed) }) : "";
  const categorizedSteps = breakdown.read + breakdown.edited + breakdown.ran + breakdown.searched;
  const summaryParts = [
    breakdown.read > 0 && t("stepSummaryRead"),
    breakdown.edited > 0 && t("stepSummaryEdit"),
    breakdown.ran > 0 && t("stepSummaryRun"),
    breakdown.searched > 0 && t("stepSummarySearch"),
    views.size > categorizedSteps && t("stepSummaryTool"),
  ].filter((part): part is string => Boolean(part));
  const processSummary = summaryParts.join(t("stepSummarySep"));
  const liveLabel = showLive ? liveActivityLabel(turn, views, t) : "";
  const changeLabel = changes && fill(t(changes.approximate ? "turnChangesApprox" : "turnChanges"), { added: changes.added, removed: changes.removed });
  const adapter = getCliAdapter(source);
  const hasProcess = Boolean(steps > 0 || (label && model));
  const hasAgentContent = Boolean(hasProcess || turn.answer || turn.interrupted || showLive || turn.recaps?.length);

  return <li className="tap-turn" data-key={turn.key}>
    {turn.prompt && <UserBubble message={turn.prompt} parsed={promptParsed}
      hit={hitIn(promptParsed?.text ?? turn.prompt.text, hits)}
      canReadAttachment={canReadAttachment} run={run} scope={scope} onPreview={onPreview} t={t} />}
    {hasAgentContent && <div className="tap-agent-row">
      <div className={`tap-agent-avatar${showLive ? " is-live" : ""}`} aria-hidden="true">
        <AgentIcon source={source as WorkspaceProject["source"]} size={18} />
      </div>
      <div className="tap-agent-body">
        <div className="tap-agent-head">
          <span className="tap-agent-name">{adapter.displayName}</span>
          {!hasProcess && model && <span className="tap-agent-model">{model}</span>}
        </div>
        {hasProcess && <div className={`tap-fold-card${expanded ? " is-open" : ""}${turnInProgress ? " is-live" : ""}${hasFailedStep ? " is-failed" : ""}`}>
          <button type="button" className="tap-fold" aria-expanded={expanded}
            disabled={!steps} onClick={() => setUserOpen(!expanded)}>
            <span className="tap-fold-primary">
              {turnInProgress && <LoaderCircle size={13} className="tap-spin tap-fold-status is-live" aria-label={t("statusRunning")} />}
              {label && <span className="tap-fold-label">{label}</span>}
              {steps > 0 && <ChevronDown size={13} className={`tap-fold-chevron${expanded ? " is-open" : ""}`} aria-hidden />}
            </span>
            {(breakdown.failed > 0 || model || changes) && <span className="tap-fold-right">
              {breakdown.failed > 0 && <span className="tap-fold-failures">
                <i aria-hidden />{fill(t("stepsFailed"), { n: breakdown.failed })}
              </span>}
              {model && <span className="tap-fold-model">{model}</span>}
              {changes && <span className="tap-fold-changes" aria-label={changeLabel} title={changeLabel}>
                {changes.approximate && <span>{t("approx")}</span>}
                <b className="tap-add">+{changes.added}</b>
                <b className="tap-del">−{changes.removed}</b>
              </span>}
            </span>}
          </button>
          {(mounted || expanded) && processSummary && <p className="tap-process-summary" hidden={!expanded}>{processSummary}</p>}
          <div className="tap-process" hidden={!expanded}>
            {(mounted || expanded) && turn.steps.map((message) => {
              const view = views.get(message.id);
              if (view) return <ConversationStep key={message.id} view={view} t={t} />;
              return message.parts
                ? <ConversationActivity key={message.id} message={message} t={t}
                  defaultOpen={false} renderReasoning={renderReasoning}
                  hit={Boolean(hits) && hitIn(message.parts.map((part) => part.text).join("\n"), hits)} />
                : <Message key={message.id} message={message} t={t} />;
            })}
          </div>
        </div>}
        {turn.answer && <div className="tap-agent-bubble">
          <Message message={turn.answer} t={t} />
        </div>}
        {turn.interrupted && <div className="tap-turn-interrupted" role="status">
          <CircleSlash size={13} aria-hidden />
          <span>{t("interruptedByUser")}</span>
        </div>}
        {showLive && <div className="tap-turn-live" role="status" aria-live="polite">
          <LoaderCircle size={13} className="tap-spin" aria-hidden />
          <span>{liveLabel}</span>
        </div>}
        {turn.answer && <Footer message={turn.answer} turn={turn} changes={changes} t={t} />}
        {turn.recaps?.map((recap) => (
          <aside key={recap.id} className="tap-recap" data-anchor={recap.id} aria-label={t("recapLabel")}>
            <div className="tap-recap-head">
              <span className="tap-recap-badge"><span className="tap-recap-mark" aria-hidden>※</span>{t("recapLabel")}</span>
              {clock(recap.at) && <time dateTime={recap.at ?? undefined} title={fullTime(recap.at)}>{clock(recap.at)}</time>}
            </div>
            <div className="tap-recap-body" data-find="">{renderMarkdown(recap.text, t)}</div>
          </aside>
        ))}
      </div>
    </div>}
  </li>;
}

function UserBubble({
  message, parsed: providedParsed, hit = false, canReadAttachment = false, run, scope = "", onPreview, t,
}: {
  message: TranscriptMessage; parsed?: ReturnType<typeof parsePromptAttachments>; hit?: boolean;
  canReadAttachment?: boolean; run?: (kind: string, payload: JsonObject) => Promise<JsonValue>;
  scope?: string; onPreview?: (image: LightboxImage) => void; t: Translate;
}) {
  const parsed = useMemo(() => providedParsed ?? parsePromptAttachments(message.text), [providedParsed, message.text]);
  const displayText = parsed.text;
  const long = displayText.length > 900 || displayText.split("\n").length > 12;
  const [open, setOpen] = useState(false);
  const expanded = open || hit;
  const [copied, setCopied] = useState<"idle" | "done" | "failed">("idle");
  const [previews, setPreviews] = useState<Record<string, string | null>>({});
  const attempted = useRef(new Set<string>());

  useEffect(() => {
    if (copied === "idle") return;
    const timer = setTimeout(() => setCopied("idle"), copied === "failed" ? 3000 : 1500);
    return () => clearTimeout(timer);
  }, [copied]);

  useEffect(() => {
    attempted.current.clear();
    setPreviews({});
  }, [canReadAttachment, scope, message.id]);

  useEffect(() => {
    if (!canReadAttachment || !run || !parsed.attachments.length) return;
    let alive = true;
    for (const attachment of parsed.attachments) {
      if (attachment.kind !== "image" || getAttachmentPreview(attachment.fileName) || attempted.current.has(attachment.fileName)) {
        continue;
      }
      attempted.current.add(attachment.fileName);
      void loadAttachmentPreview(attachment.fileName, run, scope).then((url) => {
        if (!alive) return;
        setPreviews((old) => (old[attachment.fileName] === url ? old : { ...old, [attachment.fileName]: url }));
      });
    }
    return () => { alive = false; };
  }, [canReadAttachment, run, scope, parsed.attachments]);

  const copyLabel = t(copied === "failed" ? "copyAnswerFailed" : copied === "done" ? "promptCopied" : "copyPrompt");

  return <div className="tap-user" data-anchor={message.id}>
    <div className={`tap-bubble${long && !expanded ? " is-clamped" : ""}`} data-find="">
      {parsed.attachments.length > 0 && <div className="tap-user-attachments">
        {parsed.attachments.map((attachment) => {
          if (attachment.kind === "file") {
            return <span key={attachment.fileName} className="tap-attachment-pill is-file"
              aria-label={`${t("fileAttachment")}: ${attachment.fileName}`} title={attachment.fileName}>
              <FileText size={13} aria-hidden /><span>{attachment.fileName}</span>
            </span>;
          }
          const cached = previews[attachment.fileName];
          const src = cached === undefined ? getAttachmentPreview(attachment.fileName) : cached;
          if (src) {
            return <button type="button" key={attachment.fileName} className="tap-user-thumb"
              aria-label={fill(t("previewImage"), { name: attachment.fileName })}
              title={attachment.fileName}
              onClick={() => onPreview?.({ src, alt: attachment.fileName, fileName: attachment.fileName })}>
              <img src={src} alt={attachment.fileName} loading="lazy" />
            </button>;
          }
          return <span key={attachment.fileName} className="tap-attachment-pill"
            aria-label={`${t("imageAttachment")}: ${attachment.fileName}`} title={attachment.fileName}>
            <ImageIcon size={13} aria-hidden /><span>{attachment.fileName}</span>
          </span>;
        })}
      </div>}
      {displayText && <div className="tap-bubble-text">{displayText}</div>}
    </div>
    {(long || displayText) && <div className="tap-user-actions">
      {displayText && <button type="button" className="tap-user-action" aria-label={copyLabel} title={copyLabel}
        onClick={() => void copyText(displayText).then((done) => setCopied(done ? "done" : "failed"))}>
        {copied === "done" ? <Check size={12} aria-hidden /> : <Copy size={12} aria-hidden />}
      </button>}
      {long && <button type="button" className="tap-bubble-more" onClick={() => setOpen(!expanded)}>{t(expanded ? "collapse" : "expand")}</button>}
    </div>}
  </div>;
}

function renderMarkdown(text: string, t: Translate) {
  return <ConversationCodeI18n value={t}>
    <Markdown remarkPlugins={REMARK_PLUGINS} components={MARKDOWN_COMPONENTS}>{text}</Markdown>
  </ConversationCodeI18n>;
}

/** Message HTML remains escaped; links can only navigate through Markdown's safe URL handling. */
function Message({ message, t }: { message: TranscriptMessage; t: Translate }) {
  return <article className="tap-message" data-anchor={message.id} data-find="">
    {renderMarkdown(message.text, t)}
    {message.truncated && <small className="tap-truncated">{t("truncated")}</small>}
  </article>;
}

/** 複製到剪貼簿；不是安全連線（例如內網的 http）時沒有 Clipboard API，改用選取文字複製。 */
async function copyText(text: string): Promise<boolean> {
  try {
    if (window.isSecureContext && navigator.clipboard) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch { /* 改用下方的相容做法。 */ }
  const area = document.createElement("textarea");
  area.value = text;
  area.setAttribute("readonly", "");
  area.style.cssText = "position:fixed;top:0;left:0;opacity:0;";
  document.body.append(area);
  area.select();
  let copied = false;
  try { copied = document.execCommand("copy"); } catch { copied = false; }
  area.remove();
  return copied;
}

/**
 * 一輪的收尾列：複製最終回答、回到這一輪的提問、完成時刻（24 小時制）、用時（提問到最終回答）與本輪增刪行數。
 * 回答超過主機的 4000 字上限時只複製得到顯示的部分，回饋文字會說明；行數不完整時標「約」並說明原因。
 */
function Footer({ message, turn, changes, t }: { message: TranscriptMessage; turn: Turn; changes?: TurnChanges; t: Translate }) {
  const [copied, setCopied] = useState<"idle" | "done" | "failed">("idle");
  useEffect(() => {
    if (copied === "idle") return;
    const timer = setTimeout(() => setCopied("idle"), copied === "failed" ? 3000 : 1500);
    return () => clearTimeout(timer);
  }, [copied]);
  const time = clock(message.at);
  const copyLabel = t(copied === "failed" ? "copyAnswerFailed" : copied === "done" ? (message.truncated ? "answerCopiedPartial" : "answerCopied") : "copyAnswer");
  const changeLabel = changes && fill(t(changes.approximate ? "turnChangesApprox" : "turnChanges"), { added: changes.added, removed: changes.removed });
  // 一般的複製成功只換圖示；只複製到一部分或失敗時另外寫出來。
  const feedback = copied === "failed" || (copied === "done" && message.truncated) ? copyLabel : "";
  return <footer className="tap-turn-foot">
    <button type="button" aria-label={copyLabel} title={copyLabel}
      onClick={() => void copyText(message.text).then((done) => setCopied(done ? "done" : "failed"))}>
      {copied === "done" ? <Check size={13} /> : <Copy size={13} />}
    </button>
    {turn.prompt && <button type="button" aria-label={t("toPrompt")} title={t("toPrompt")}
      onClick={(event) => scrollToItem(turn.key, event.currentTarget)}><ArrowUpToLine size={13} /></button>}
    {time && <time className="tap-meta" dateTime={message.at ?? undefined} title={fill(t("finishedAt"), { time: fullTime(message.at) })}>{time}</time>}
    {turn.elapsed !== undefined && <span className="tap-meta" title={fill(t("turnTime"), { time: duration(turn.elapsed) })}>{duration(turn.elapsed)}</span>}
    {changes && <span className="tap-turn-changes" aria-label={changeLabel} title={changeLabel}>
      {changes.approximate && <span>{t("approx")}</span>}<b className="tap-add">+{changes.added}</b><b className="tap-del">−{changes.removed}</b>
    </span>}
    {feedback && <span className="tap-turn-feedback" role="status">{feedback}</span>}
  </footer>;
}
