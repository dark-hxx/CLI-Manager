import { lazy, Suspense, useCallback, useEffect, useRef, useState, type CSSProperties } from "react";
import { flushSync } from "react-dom";
import { Terminal, type TerminalHandle, type TerminalInfo } from "./Terminal";
import { Composer, MAX_ATTACHMENT_BYTES } from "./Composer";
import { KeyBar } from "./KeyBar";
import { SessionHeader, type SessionStatus } from "./SessionHeader";
import { DockStatus, TerminalCompactBar } from "./Dock";
import { ModelControls } from "./ModelControls";
import { TaskDrawer, TerminalTaskPill } from "./TaskDrawer";
import { AgentMascot, type MascotMood } from "./AgentMascot";
import type { SessionTodos } from "./tools";
import { useSessionModels } from "./useSessionModels";
import { getCliAdapter, type RuntimeModelInfo } from "./cliAdapters/index.ts";
import { gitKey, useGit } from "./git";
import { dataUrlFromBase64, extractAttachmentFileName, rememberAttachmentPreview } from "./attachments";
import { api } from "./protocol";
import { prepareWebImage } from "../../../src/shared/lib/webImageUpload";
import { CHAT_WIDTHS, resolved, TERMINAL_SIZES, type Preferences, type ViewMode } from "./preferences";
import type { WorkspaceModel } from "./useWorkspace";
import type { Translate } from "./i18n";
import { isImageFile, type Modifiers } from "./input";

const Conversation = lazy(() => import("./Conversation").then((module) => ({ default: module.Conversation })));
import type { TranscriptTurnState } from "./Conversation";
export type PanelTab = "details" | "changes" | "files";

/** A mounted session retains terminal state and its own composer while other sessions are selected. */
export function SessionView({ id, active, model, prefs, setPrefs, phone, panelOpen, sidebarOpen = true, onDrawer,
  onToggleSidebar, onPanel, onNewSession, onSettings, onInfo, t }: {
  id: string; active: boolean; model: WorkspaceModel; prefs: Preferences; setPrefs: (prefs: Preferences) => void; phone: boolean;
  panelOpen: boolean; sidebarOpen?: boolean; onDrawer: () => void; onToggleSidebar?: () => void; onPanel: (tab?: PanelTab) => void;
  onNewSession: () => void; onSettings: () => void; onInfo: (id: string, info: TerminalInfo) => void; t: Translate;
}) {
  const sessionRef = useRef<HTMLElement>(null);
  const terminal = useRef<TerminalHandle>(null);
  const defaults = resolved(prefs);
  const chatWidth = defaults.chatWidth ?? CHAT_WIDTHS?.default ?? 840;
  const previewChatWidth = useCallback((width: number) => {
    sessionRef.current?.style?.setProperty?.("--chat-width", `${width}px`);
  }, []);
  const commitChatWidth = useCallback((width: number) => {
    const min = CHAT_WIDTHS?.min ?? 600;
    const max = CHAT_WIDTHS?.max ?? 1440;
    const clamped = Math.min(max, Math.max(min, Math.round(width)));
    sessionRef.current?.style?.setProperty?.("--chat-width", `${clamped}px`);
    setPrefs({ ...prefs, chatWidth: clamped });
  }, [prefs, setPrefs]);
  const [chosen, setChosen] = useState<ViewMode>();
  const [chatOpened, setChatOpened] = useState(false);
  const [modifiers, setModifiers] = useState<Modifiers>({ ctrl: false, alt: false });
  const [info, setInfo] = useState<TerminalInfo>({ size: "", direct: false, webOwned: false });
  const [writing, setWriting] = useState(false);
  const [focusComposer, setFocusComposer] = useState(false);
  const [lastSentAt, setLastSentAt] = useState(0);
  const [interruptedAt, setInterruptedAt] = useState(0);
  const [chatBusy, setChatBusy] = useState(false);
  const [runtimeModel, setRuntimeModel] = useState<RuntimeModelInfo | null>(null);
  const [sessionTodos, setSessionTodos] = useState<SessionTodos | null>(null);
  const [tasksOpen, setTasksOpen] = useState(false);
  const [suppressedRunningCycle, setSuppressedRunningCycle] = useState(false);
  const [transcriptTurn, setTranscriptTurn] = useState<TranscriptTurnState | null>(null);
  const runningCycleSeenActive = useRef(false);
  const runningCycleBaselineSeq = useRef(0);
  const runningCycleStartedAt = useRef(0);
  const settledSeqRef = useRef(0);
  settledSeqRef.current = transcriptTurn?.settledSeq ?? 0;
  const localCommandGuardUntil = useRef(0);
  const sendingModelCommand = useRef(false);
  const session = model.workspace.terminals?.find((item) => item.sessionId === id);
  const project = model.workspace.projects.find((item) => item.id === session?.projectId);
  const worktree = model.workspace.worktrees.find((item) => item.id === session?.worktreeId);
  const state = model.states[id] ?? { status: "connecting", controlMode: "desktop" as const };
  const prevActivity = useRef(state.activity);
  const linkOk = model.link === "open";
  const online = model.device?.status === "online";
  const ended = ["exited", "closed"].includes(state.status);
  const running = ["running", "attached"].includes(state.status);
  const disabled = !active || !linkOk || !online || !running;
  const hostRunning = state.activity === "running" && !suppressedRunningCycle;
  const executing = running && (hostRunning || chatBusy);
  const status: SessionStatus = ended ? "ended" : !online ? "offline" : !linkOk || !running ? "connecting" : "running";
  const supported = Boolean(model.device?.capabilities.includes("terminal.transcript"));
  const canReadAttachment = Boolean(model.device?.capabilities.includes("terminal.read_attachment"));
  const view: ViewMode = chosen ?? defaults.view;
  const inputScope = JSON.stringify([model.user?.id, model.deviceId, id, session?.projectId, session?.worktreeId]);
  const draftKey = JSON.stringify(["cli-manager.tap.draft", model.user?.id, model.deviceId, id]);
  const [hasDraft, setHasDraft] = useState(() => {
    try { return Boolean(localStorage.getItem(draftKey)); } catch { return false; }
  });
  const terminalVisible = view === "terminal";
  const currentView = useRef({ active, view, scope: inputScope, disabled });
  currentView.current = { active, view, scope: inputScope, disabled };
  const viewMounted = useRef(true);
  const context = { projectId: session?.projectId ?? "", ...(session?.worktreeId ? { worktreeId: session.worktreeId } : {}) };
  const git = useGit(session ? gitKey(model.user?.id, model.deviceId, session.projectId, session.worktreeId) : undefined, context, model.run, active);
  const clearModifiers = () => setModifiers({ ctrl: false, alt: false });
  const latched = modifiers.ctrl || modifiers.alt;
  const compactTerminalDock = !phone && terminalVisible && !defaults.terminalComposerOpen && !hasDraft && !info.direct && !latched;
  const showKeys = defaults.keys && !disabled && terminalVisible && (info.direct || latched || !writing);
  if (view === "chat" && !chatOpened) setChatOpened(true);
  const choose = (next: ViewMode) => {
    setChosen(next);
    if (next !== defaults.view || prefs.view) setPrefs({ ...prefs, view: next });
  };
  const report = useRef(onInfo);
  report.current = onInfo;
  const receive = useCallback((next: TerminalInfo) => { setInfo(next); report.current(id, next); }, [id]);
  // Re-read the branch and +N −M a little after each message; the CLI usually edits files in response.
  const later = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => {
    viewMounted.current = true;
    return () => { clearTimeout(later.current); viewMounted.current = false; };
  }, []);
  useEffect(() => {
    setChatBusy(false);
    setRuntimeModel(null);
    setSessionTodos(null);
    setTasksOpen(false);
    setSuppressedRunningCycle(false);
    setTranscriptTurn(null);
    runningCycleSeenActive.current = false;
    runningCycleBaselineSeq.current = 0;
    runningCycleStartedAt.current = 0;
    localCommandGuardUntil.current = 0;
    sendingModelCommand.current = false;
    prevActivity.current = state.activity;
  }, [id, model.deviceId]);
  useEffect(() => {
    const previous = prevActivity.current;
    prevActivity.current = state.activity;
    if (state.activity !== "running") {
      setSuppressedRunningCycle(false);
      runningCycleSeenActive.current = false;
      runningCycleStartedAt.current = 0;
    } else if (previous !== "running") {
      runningCycleBaselineSeq.current = settledSeqRef.current;
      runningCycleSeenActive.current = false;
      runningCycleStartedAt.current = Date.now();
      setSuppressedRunningCycle(sendingModelCommand.current || Date.now() < localCommandGuardUntil.current);
    }
  }, [state.activity]);
  useEffect(() => {
    if (state.activity !== "running" || !transcriptTurn) return;
    if (transcriptTurn.turnState === "running") {
      runningCycleSeenActive.current = true;
      return;
    }
    if (transcriptTurn.turnState === "idle") {
      const settledSeq = transcriptTurn.settledSeq ?? 0;
      const settledAfterStart = runningCycleSeenActive.current || settledSeq > runningCycleBaselineSeq.current;
      const mountedAlreadyRunning = runningCycleStartedAt.current === 0 && lastSentAt === 0;
      if (settledAfterStart || mountedAlreadyRunning) {
        setSuppressedRunningCycle(true);
      }
    }
  }, [state.activity, transcriptTurn?.turnState, transcriptTurn?.settledSeq, lastSentAt]);
  const adapter = getCliAdapter(session?.cliTool ?? project?.source);
  const effectiveSource: "claude" | "codex" | null = adapter.id === "claude" || adapter.id === "codex" ? adapter.id : null;
  const agent = adapter.displayName;
  const mascotMood: MascotMood = ended || !online ? "sleeping" : executing ? "working" : "idle";
  const mascotNode = view === "chat" && (defaults.mascot ?? true)
    ? <AgentMascot source={effectiveSource} mood={mascotMood} label={agent} />
    : undefined;
  const title = session?.title || project?.name || t("app");
  const blocked = ended ? t("blockedEnded") : !online ? t("blockedOffline") : !linkOk || !running ? t("blockedConnecting") : undefined;
  const interrupt = useCallback(() => {
    setInterruptedAt((prev) => Math.max(Date.now(), prev + 1));
    if (state.activity === "running") setSuppressedRunningCycle(true);
    model.input(id, adapter.interruptBytes);
  }, [model, id, adapter, state.activity]);
  const attachFile = async (file: File) => {
    if (file.size > MAX_ATTACHMENT_BYTES) throw new Error("file_too_large");
    const isImage = isImageFile(file);
    const capabilities = model.device?.capabilities ?? [];
    if (capabilities.includes("terminal.attach_file") && model.deviceId) {
      const uploaded = await api.uploadAttachment(model.deviceId, file);
      const result = await model.run("terminal.attach_file", {
        sessionId: id,
        uploadId: uploaded.uploadId,
        fileName: uploaded.fileName,
      });
      if (!result || typeof result !== "object" || Array.isArray(result)
        || result.delivery !== "browser_paste" || result.sessionId !== id || typeof result.pasteText !== "string") {
        throw new Error("file_upload_failed");
      }
      if (isImage) {
        const extracted = extractAttachmentFileName(result.pasteText, { imageOnly: true });
        if (extracted && typeof URL !== "undefined" && typeof URL.createObjectURL === "function") {
          try {
            const url = URL.createObjectURL(file);
            if (url) rememberAttachmentPreview(extracted, url);
          } catch { /* Ignore environments where object URL creation fails. */ }
        }
      }
      return result.pasteText;
    }
    if (!isImage) throw new Error("file_upload_upgrade_required");
    const upload = await prepareWebImage(file);
    const result = await model.run("terminal.attach_image", { sessionId: id, ...upload });
    if (!result || typeof result !== "object" || Array.isArray(result)
      || result.delivery !== "browser_paste" || result.sessionId !== id || typeof result.pasteText !== "string") {
      throw new Error("image_bridge_upgrade_required");
    }
    const fileName = extractAttachmentFileName(result.pasteText, { imageOnly: true });
    if (fileName) rememberAttachmentPreview(fileName, dataUrlFromBase64(upload.dataBase64, upload.fileName, file.type));
    return result.pasteText;
  };
  const sendModelCommand = useCallback(async (command: string) => {
    if (!viewMounted.current || currentView.current.scope !== inputScope || currentView.current.disabled) return false;
    const guardScope = inputScope;
    sendingModelCommand.current = true;
    localCommandGuardUntil.current = Date.now() + 8000;
    try {
      const handle = terminal.current;
      const ok = await (handle?.controlCommand
        ? handle.controlCommand(command)
        : handle?.message(command) ?? Promise.resolve(false));
      if (!ok && currentView.current.scope === guardScope) localCommandGuardUntil.current = 0;
      return ok;
    } catch {
      if (currentView.current.scope === guardScope) localCommandGuardUntil.current = 0;
      return false;
    } finally {
      if (currentView.current.scope === guardScope) sendingModelCommand.current = false;
    }
  }, [inputScope]);
  const sessionModels = useSessionModels({
    enabled: !disabled && Boolean(session?.projectId),
    scope: `${model.user?.id}:${model.deviceId}`,
    source: effectiveSource,
    sessionId: id,
    projectId: session?.projectId ?? "",
    worktreeId: session?.worktreeId,
    capabilities: model.device?.capabilities ?? [],
    runtimeModel,
    run: model.run,
    onSwitchCommand: sendModelCommand,
  });
  return <section ref={sessionRef} className={`tap-session${active ? " is-visible" : ""} is-${view}`}
    style={{ "--chat-width": `${chatWidth}px` } as CSSProperties} aria-hidden={!active}>
    <SessionHeader sessionId={id} active={active} title={title}
      project={worktree ? `${project?.name ?? ""} · ${worktree.name}` : project?.name ?? ""}
      worktreeName={worktree?.name} source={effectiveSource}
      agent={adapter.id} status={status} linkOk={linkOk && online} view={view} size={info.size}
      phone={phone} panelOpen={panelOpen} sidebarOpen={sidebarOpen} git={git.summary} fontSize={defaults.fontSize}
      onFontSize={(size) => setPrefs({ ...prefs, fontSize: Math.min(TERMINAL_SIZES.max, Math.max(TERMINAL_SIZES.min, size)) })}
      onView={choose} onDrawer={onDrawer} onToggleSidebar={onToggleSidebar}
      onPanel={() => onPanel(phone ? undefined : "changes")}
      onNewProjectSession={project ? () => { void model.start(project, session?.worktreeId ?? undefined); } : undefined}
      newProjectSessionDisabled={Boolean(model.starting || !online || project?.environmentType === "ssh")}
      onNewSession={onNewSession}
      onSettings={onSettings} onEnd={() => model.end(id)} t={t} />
    <div className="tap-session-content">
      <div id={`terminal-${id}`} className="tap-terminal-panel" role="tabpanel"
        aria-labelledby={`terminal-tab-${id}`} hidden={!terminalVisible}>
        <Terminal key={id} ref={terminal} sessionId={id} stream={model.stream} active={active} visible={terminalVisible}
          connected={!disabled} state={state} fontSize={defaults.fontSize} sizePref={defaults.terminalSize} monoFont={defaults.monoFont} phone={phone}
          taskPill={sessionTodos ? <TerminalTaskPill todos={sessionTodos} active={tasksOpen} onClick={() => setTasksOpen((v) => !v)} t={t} /> : undefined}
          t={t} onInfo={receive}
          onInput={(text) => model.input(id, text)} onResize={(cols, rows, claim) => model.resize(id, cols, rows, claim)}
          onFile={attachFile} onImage={attachFile}
          onError={(code) => { if (!code.startsWith("terminal_")) model.setError(code); }} onRetry={() => model.reopen(id)} />
      </div>
      <div id={`chat-${id}`} className="tap-chat-panel" role="tabpanel" aria-labelledby={`chat-tab-${id}`} hidden={view !== "chat"}>
        {chatOpened && <Suspense fallback={<p className="tap-chat-empty" role="status">{t("loading")}</p>}>
          <Conversation sessionId={id} stream={model.stream} context={context} run={model.run} chatSize={defaults.chatSize}
            chatWidth={chatWidth} phone={phone}
            onChatWidthPreview={previewChatWidth} onChatWidthCommit={commitChatWidth}
            scope={`${model.user?.id}:${model.deviceId}`} source={effectiveSource}
            hostActivity={hostRunning ? "running" : state.activity === "running" ? "idle" : state.activity} interruptedAt={interruptedAt}
            changes={model.transcripts}
            incremental={model.device?.capabilities.includes("terminal.transcript.incremental") ?? false}
            canReadAttachment={canReadAttachment} lastSentAt={lastSentAt}
            onBusyChange={setChatBusy} onRuntimeModelChange={setRuntimeModel} onTodosChange={setSessionTodos}
            onTranscriptTurnState={setTranscriptTurn}
            active={active && view === "chat"} supported={supported} onTerminal={() => choose("terminal")} onReconnect={model.reconnect} t={t} />
        </Suspense>}
      </div>
    </div>
    <div className={`tap-dock${compactTerminalDock ? " is-compact" : ""}`}>
      {sessionTodos && (view === "chat" || tasksOpen) && (
        <div className="tap-dock-task-wrap">
          {mascotNode && <div className="tap-dock-mascot">{mascotNode}</div>}
          <TaskDrawer todos={sessionTodos} open={tasksOpen} onToggle={() => setTasksOpen((v) => !v)} t={t} />
        </div>
      )}
      {showKeys && <KeyBar key={id} disabled={disabled} modifiers={modifiers} onModifiers={setModifiers} t={t} onKey={(key) => {
        if (terminal.current?.key(key, modifiers)) clearModifiers();
      }} />}
      {compactTerminalDock && (
        <TerminalCompactBar
          disabled={disabled} blocked={blocked} linkOk={linkOk} size={info.size} webOwned={info.webOwned}
          keysOpen={defaults.keys} git={git} project={project?.name ?? ""}
          onOpenComposer={() => { setFocusComposer(true); setPrefs({ ...prefs, terminalComposerOpen: true }); }}
          onInterrupt={interrupt}
          onToggleKeys={() => setPrefs({ ...prefs, keys: !defaults.keys })}
          onToggleSize={() => terminal.current?.toggleSizeOwner()}
          onReconnect={model.reconnect} onFiles={() => onPanel("files")} onChanges={() => onPanel("changes")} t={t} />
      )}
      <div hidden={compactTerminalDock}>
        <Composer key={`${model.user?.id}:${model.deviceId}:${id}`} storageKey={draftKey}
          disabled={disabled} blocked={blocked} phone={phone} cli={agent} modifiers={modifiers} clearModifiers={clearModifiers}
          autoFocus={focusComposer} executing={executing}
          completion={{ enabled: view === "chat" && adapter.supportsSkills,
            source: effectiveSource ?? "", sessionId: id, ...context, capabilities: model.device?.capabilities ?? [], run: model.run }}
          onPresence={(focused, drafting) => { setWriting(focused && drafting); setHasDraft(drafting); if (focused) setFocusComposer(false); }}
          onCharacter={(text) => model.input(id, text)}
          onSend={async (text) => {
            if (!viewMounted.current || currentView.current.scope !== inputScope || currentView.current.disabled) return false;
            localCommandGuardUntil.current = 0;
            // The terminal stays mounted in chat mode, so paste still reads the real CLI modes.
            const accepted = await (terminal.current?.message(text) ?? Promise.resolve(false));
            if (accepted) {
              runningCycleBaselineSeq.current = settledSeqRef.current;
              runningCycleSeenActive.current = false;
              runningCycleStartedAt.current = Date.now();
              setSuppressedRunningCycle(false);
              setLastSentAt((prev) => Math.max(Date.now(), prev + 1));
              clearTimeout(later.current);
              later.current = setTimeout(git.refresh, 8000);
            }
            return accepted;
          }}
          onInterrupt={interrupt}
          onDirect={() => { flushSync(() => choose("terminal")); terminal.current?.focus(); }}
          onOpenTerminal={view === "chat" ? () => choose("terminal") : undefined}
          onFile={attachFile} onImage={attachFile}
          modelControls={sessionModels.supported ? <ModelControls models={sessionModels} disabled={disabled} executing={executing} t={t} /> : undefined}
          mascot={!sessionTodos ? mascotNode : undefined}
          t={t} />
      </div>
      {!compactTerminalDock && <DockStatus linkOk={linkOk} size={terminalVisible ? info.size : undefined} webOwned={info.webOwned}
        project={project?.name ?? ""} title={title} git={git} phone={phone}
        onToggleSize={terminalVisible ? () => terminal.current?.toggleSizeOwner() : undefined}
        onCollapseComposer={!phone && terminalVisible && !hasDraft && !info.direct ? () => {
          setFocusComposer(false);
          setPrefs({ ...prefs, terminalComposerOpen: false });
        } : undefined}
        onReconnect={model.reconnect} onFiles={() => onPanel("files")} onChanges={() => onPanel("changes")} t={t} />}
    </div>
  </section>;
}
