import { useEffect, useLayoutEffect, useRef, useState, type DragEvent, type PointerEvent, type ReactNode } from "react";
import {
  ArrowUp, CircleAlert, FileText, Image as ImageIcon, Keyboard, LoaderCircle, Paperclip, Plus, Square, X,
} from "lucide-react";
import { clipboardFiles, composerAction, isImageFile, modifyCharacter, type Modifiers } from "./input";
import { composePromptWithAttachments, extractAttachmentFileName, getAttachmentPreview } from "./attachments";
import { formatFileSize } from "./format";
import { ImageLightbox, type LightboxImage } from "./ImageLightbox";
import { Menu } from "./Menu";
import { fill, type Translate } from "./i18n";
import { DRAFT_LIMIT } from "./completion";
import { useComposerCompletion, type CompletionContext } from "./useComposerCompletion";
import { ComposerCompletion } from "./ComposerCompletion";

export const MAX_ATTACHMENT_BYTES = 20 * 1024 * 1024;

type PendingAttachment = {
  id: string;
  fileName: string;
  kind: "image" | "file";
  sizeBytes: number;
  previewUrl?: string;
  objectUrl?: string;
  pasteText?: string;
  status: "uploading" | "ready";
};

function revokeUrl(url: string | undefined) {
  if (url && typeof URL !== "undefined" && typeof URL.revokeObjectURL === "function") {
    try { URL.revokeObjectURL(url); } catch { /* Ignore mock or already-revoked URLs. */ }
  }
}

function createImmediateObjectUrl(file: File): string | undefined {
  if (typeof URL === "undefined" || typeof URL.createObjectURL !== "function") return undefined;
  try {
    const url = URL.createObjectURL(file);
    return typeof url === "string" && url ? url : undefined;
  } catch {
    return undefined;
  }
}

function readFallbackDataUrl(file: File, onReady: (dataUrl: string) => void) {
  if (typeof FileReader === "undefined") return;
  try {
    if (typeof Blob !== "undefined" && !(file instanceof Blob)) return;
    const reader = new FileReader();
    reader.onload = () => { if (typeof reader.result === "string") onReady(reader.result); };
    reader.readAsDataURL(file);
  } catch { /* Ignore environments without Blob/FileReader support. */ }
}

function hasTransferFiles(dataTransfer: DataTransfer | null | undefined): boolean {
  if (!dataTransfer) return false;
  if (dataTransfer.files && dataTransfer.files.length > 0) return true;
  const types = dataTransfer.types;
  return Boolean(types && Array.from(types).includes("Files"));
}

/** Draft ownership is per account/device/session, independent of selected display mode. */
export function Composer({
  storageKey, disabled, blocked, phone, cli, modifiers, clearModifiers, autoFocus = false, executing = false,
  onPresence, onCharacter, onSend, onSent, onInterrupt, onDirect, onOpenTerminal, onFile, onImage, modelControls, mascot, completion, t,
}: {
  storageKey: string; disabled: boolean; blocked?: string; phone: boolean; cli: string;
  modifiers: Modifiers; clearModifiers: () => void; autoFocus?: boolean; executing?: boolean;
  /** Focus and draft presence; the key strip steps aside while a message is being written. */
  onPresence?: (focused: boolean, drafting: boolean) => void;
  onCharacter: (bytes: string) => boolean; onSend: (text: string) => Promise<boolean>; onSent?: () => void;
  onInterrupt: () => void; onDirect: () => void; onOpenTerminal?: () => void;
  onFile?: (file: File) => Promise<string>;
  onImage?: (file: File) => Promise<string>;
  modelControls?: ReactNode;
  mascot?: ReactNode;
  completion?: CompletionContext;
  t: Translate;
}) {
  const [draft, setDraft] = useState(() => { try { return localStorage.getItem(storageKey) ?? ""; } catch { return ""; } });
  const [pendingAttachments, setPendingAttachments] = useState<PendingAttachment[]>([]);
  const [lightbox, setLightbox] = useState<LightboxImage | null>(null);
  const [sending, setSending] = useState(false);
  const [error, setError] = useState("");
  const [adding, setAdding] = useState(false);
  const [dragging, setDragging] = useState(false);
  const input = useRef<HTMLTextAreaElement>(null);
  const filePicker = useRef<HTMLInputElement>(null);
  const dragDepth = useRef(0);
  const composing = useRef(false);
  const [ime, setIme] = useState(false);
  const [caret, setCaret] = useState<[number, number]>([draft.length, draft.length]);
  const pendingCaret = useRef<number | undefined>(undefined);
  const busy = useRef(false);
  const uploadingRef = useRef(false);
  const mounted = useRef(true);
  const draftRef = useRef(draft);
  draftRef.current = draft;
  const attachmentsRef = useRef(pendingAttachments);
  attachmentsRef.current = pendingAttachments;
  const activeIds = useRef(new Set<string>());
  const nextAttachmentId = useRef(0);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      activeIds.current.clear();
      for (const item of attachmentsRef.current) revokeUrl(item.objectUrl);
    };
  }, []);
  useEffect(() => { if (autoFocus) input.current?.focus(); }, [autoFocus]);
  useEffect(() => {
    if (disabled) {
      dragDepth.current = 0;
      setDragging(false);
    }
  }, [disabled]);
  useEffect(() => {
    try { if (draft) localStorage.setItem(storageKey, draft); else localStorage.removeItem(storageKey); } catch { /* Storage may be disabled. */ }
    const element = input.current;
    if (element) {
      element.style.height = "auto";
      element.style.height = `${Math.min(phone ? 150 : 168, element.scrollHeight)}px`;
    }
  }, [draft, storageKey, phone]);

  const removeAttachment = (id: string) => {
    activeIds.current.delete(id);
    const target = attachmentsRef.current.find((item) => item.id === id);
    if (target) {
      revokeUrl(target.objectUrl);
      if (lightbox && target.previewUrl && lightbox.src === target.previewUrl) setLightbox(null);
    }
    setPendingAttachments((current) => current.filter((item) => item.id !== id));
  };

  const uploadFiles = async (files: File[]) => {
    if (!files.length || busy.current || uploadingRef.current || disabled) return;
    const validFiles: File[] = [];
    let tooLarge = false;
    for (const file of files) {
      if (file.size > MAX_ATTACHMENT_BYTES) {
        tooLarge = true;
      } else {
        validFiles.push(file);
      }
    }
    if (!validFiles.length) {
      if (tooLarge) setError(t("fileTooLarge"));
      return;
    }

    const uploadHandler = onFile ?? onImage;
    uploadingRef.current = true;
    setError(tooLarge ? t("fileTooLarge") : "");
    const items: Array<{ id: string; file: File; kind: "image" | "file" }> = [];
    const created: PendingAttachment[] = validFiles.map((file) => {
      const id = `att-${++nextAttachmentId.current}`;
      const kind = isImageFile(file) ? "image" : "file";
      activeIds.current.add(id);
      const objectUrl = kind === "image" ? createImmediateObjectUrl(file) : undefined;
      items.push({ id, file, kind });
      if (kind === "image" && !objectUrl) {
        readFallbackDataUrl(file, (dataUrl) => {
          if (!mounted.current || !activeIds.current.has(id)) return;
          setPendingAttachments((current) => current.map((entry) => entry.id === id && !entry.previewUrl
            ? { ...entry, previewUrl: dataUrl } : entry));
        });
      }
      return {
        id,
        fileName: file.name || (kind === "image" ? "image" : "file"),
        kind,
        sizeBytes: typeof file.size === "number" ? file.size : 0,
        previewUrl: objectUrl,
        objectUrl,
        status: "uploading",
      };
    });
    setPendingAttachments((current) => [...current, ...created]);
    try {
      for (const { id, file, kind } of items) {
        if (!mounted.current || !activeIds.current.has(id)) continue;
        try {
          if (!uploadHandler) throw new Error("upload_unavailable");
          if (kind === "file" && !onFile) throw new Error("file_upload_upgrade_required");
          const pasteText = await uploadHandler(file);
          if (!mounted.current || !activeIds.current.has(id)) continue;
          const fileName = extractAttachmentFileName(pasteText) ?? (file.name || (kind === "image" ? "image" : "file"));
          const cachedPreview = kind === "image" ? getAttachmentPreview(fileName) : undefined;
          const readySoFar = attachmentsRef.current.filter((entry) => entry.status === "ready" && entry.pasteText);
          if (composePromptWithAttachments([...readySoFar, pasteText], draftRef.current).length > DRAFT_LIMIT) {
            removeAttachment(id);
            setError(t("completionTooLong"));
            continue;
          }
          setPendingAttachments((current) => current.map((entry) => entry.id === id
            ? {
                ...entry,
                fileName,
                pasteText,
                status: "ready",
                previewUrl: entry.previewUrl ?? cachedPreview,
              }
            : entry));
        } catch (caught) {
          if (!mounted.current) return;
          removeAttachment(id);
          const code = caught instanceof Error ? caught.message : "";
          setError(
            code === "file_upload_upgrade_required" ? t("fileUploadUpgradeRequired")
              : code === "file_too_large" ? t("fileTooLarge")
                : t(kind === "image" ? "imageFailed" : "fileUploadFailed"),
          );
        }
      }
    } finally {
      uploadingRef.current = false;
    }
  };

  const uploading = pendingAttachments.some((item) => item.status === "uploading");
  const readyAttachments = pendingAttachments.filter((item) => item.status === "ready" && Boolean(item.pasteText));
  const hasInput = Boolean(draft.trim()) || readyAttachments.length > 0;
  const canSend = !disabled && !sending && !uploading && hasInput;

  const send = async () => {
    if (busy.current || disabled || composing.current || uploading) return;
    const ready = attachmentsRef.current.filter((item) => item.status === "ready" && Boolean(item.pasteText));
    if (!draft.trim() && !ready.length) return;
    const submittedDraft = draft;
    const payload = composePromptWithAttachments(ready, submittedDraft);
    if (payload.length > DRAFT_LIMIT) {
      setError(t("completionTooLong"));
      return;
    }
    const submittedIds = new Set(ready.map((item) => item.id));
    busy.current = true;
    setSending(true);
    setError("");
    try {
      const accepted = await onSend(payload);
      if (!mounted.current) return;
      if (accepted) {
        if (draftRef.current === submittedDraft) setDraft("");
        if (submittedIds.size > 0) {
          for (const item of attachmentsRef.current) {
            if (submittedIds.has(item.id)) {
              activeIds.current.delete(item.id);
              revokeUrl(item.objectUrl);
            }
          }
          setPendingAttachments((current) => current.filter((item) => !submittedIds.has(item.id)));
        }
        onSent?.();
      } else {
        setError(t("sendFailed"));
      }
    } catch (caught) {
      if (mounted.current) {
        setError(caught instanceof Error && caught.message === "multiline_paste_unavailable"
          ? t("multiline_paste_unavailable") : t("unknownDelivery"));
      }
    } finally {
      busy.current = false;
      if (mounted.current) setSending(false);
    }
  };

  // Tool buttons keep the textarea focused, so the phone keyboard does not drop and come back.
  const keepFocus = (event: PointerEvent) => event.preventDefault();
  const placeholder = blocked ?? fill(t("nextStep"), { agent: cli }) + (phone ? "" : t("desktopHint"));
  const [focused, setFocused] = useState(false);
  const menu = useComposerCompletion({ context: completion, scope: storageKey, text: draft, caret,
    enabled: focused && !disabled && !sending && !ime && !adding,
    onReplace: (text, position) => { pendingCaret.current = position; setDraft(text); setCaret([position, position]); },
  });
  useLayoutEffect(() => {
    if (pendingCaret.current === undefined) return;
    input.current?.focus();
    input.current?.setSelectionRange(pendingCaret.current, pendingCaret.current);
    pendingCaret.current = undefined;
  }, [draft, caret]);
  const presence = useRef(onPresence);
  presence.current = onPresence;
  const drafting = Boolean(draft || pendingAttachments.length);
  useEffect(() => { presence.current?.(focused, drafting); }, [focused, drafting]);

  const onDragEnter = (event: DragEvent<HTMLDivElement>) => {
    if (disabled || !hasTransferFiles(event.dataTransfer)) return;
    event.preventDefault();
    dragDepth.current += 1;
    setDragging(true);
  };
  const onDragOver = (event: DragEvent<HTMLDivElement>) => {
    if (disabled || !hasTransferFiles(event.dataTransfer)) return;
    event.preventDefault();
    if (event.dataTransfer) event.dataTransfer.dropEffect = "copy";
  };
  const onDragLeave = (event: DragEvent<HTMLDivElement>) => {
    if (!hasTransferFiles(event.dataTransfer) && !dragging) return;
    dragDepth.current = Math.max(0, dragDepth.current - 1);
    if (dragDepth.current === 0) setDragging(false);
  };
  const onDrop = (event: DragEvent<HTMLDivElement>) => {
    if (!hasTransferFiles(event.dataTransfer) && !dragging) return;
    event.preventDefault();
    dragDepth.current = 0;
    setDragging(false);
    if (disabled) return;
    const files = Array.from(event.dataTransfer?.files ?? []);
    if (files.length) void uploadFiles(files);
  };

  return <div className="tap-composer-wrap" onBlurCapture={(event) => {
    if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setFocused(false);
  }}>
    <ComposerCompletion menu={menu} t={t} />
    {error && <div className="tap-inline-error" role="alert">
      <CircleAlert size={15} className="tap-inline-error-icon" aria-hidden />
      <span className="tap-inline-error-text">{error}</span>
      {onOpenTerminal && (
        <button type="button" className="tap-inline-error-action" onClick={onOpenTerminal}>
          {t("openTerminal")}
        </button>
      )}
      <button type="button" className="tap-inline-error-close" aria-label={t("dismissAlert")} title={t("dismissAlert")} onClick={() => setError("")}>
        <X size={14} aria-hidden />
      </button>
    </div>}
    {!menu.open && !error && mascot && <div className="tap-composer-mascot">{mascot}</div>}
    <div
      className={`tap-composer${disabled ? " is-disabled" : ""}${dragging ? " is-dragging" : ""}`}
      onDragEnter={onDragEnter}
      onDragOver={onDragOver}
      onDragLeave={onDragLeave}
      onDrop={onDrop}>
      {pendingAttachments.length > 0 && <div className="tap-composer-attachments">
        {pendingAttachments.map((item) => item.kind === "image"
          ? <div className="tap-composer-chip" key={item.id}>
            <button type="button" className="tap-composer-chip-preview"
              aria-label={fill(t("previewImage"), { name: item.fileName })}
              title={item.fileName}
              disabled={!item.previewUrl}
              onPointerDown={keepFocus}
              onClick={() => { if (item.previewUrl) setLightbox({ src: item.previewUrl, alt: item.fileName, fileName: item.fileName }); }}>
              {item.previewUrl ? <img src={item.previewUrl} alt={item.fileName} /> : <ImageIcon size={18} aria-hidden />}
            </button>
            {item.status === "uploading" && <span className="tap-composer-chip-spinner" aria-label={t("uploadingImage")}>
              <LoaderCircle size={15} className="tap-spin" aria-hidden />
            </span>}
            <button type="button" className="tap-composer-chip-remove"
              aria-label={fill(t("removeAttachment"), { name: item.fileName })}
              title={fill(t("removeAttachment"), { name: item.fileName })}
              onPointerDown={keepFocus}
              onClick={() => removeAttachment(item.id)}>
              <X size={12} aria-hidden />
            </button>
          </div>
          : <div className={`tap-composer-file-chip${item.status === "uploading" ? " is-uploading" : ""}`} key={item.id}>
            <span className="tap-composer-file-icon" aria-hidden>
              {item.status === "uploading" ? <LoaderCircle size={15} className="tap-spin" /> : <FileText size={15} />}
            </span>
            <span className="tap-composer-file-meta">
              <span className="tap-composer-file-name" title={item.fileName}>{item.fileName}</span>
              <span className="tap-composer-file-size">
                {item.status === "uploading" ? t("uploadingFile") : formatFileSize(item.sizeBytes)}
              </span>
            </span>
            <button type="button" className="tap-composer-file-remove"
              aria-label={fill(t("removeFileAttachment"), { name: item.fileName })}
              title={fill(t("removeFileAttachment"), { name: item.fileName })}
              onPointerDown={keepFocus}
              onClick={() => removeAttachment(item.id)}>
              <X size={12} aria-hidden />
            </button>
          </div>)}
      </div>}
      <textarea ref={input} value={draft} maxLength={DRAFT_LIMIT} rows={1} aria-label={t("input")}
        role={completion?.enabled ? "combobox" : undefined} aria-autocomplete={completion?.enabled ? "list" : undefined}
        aria-expanded={completion?.enabled ? menu.open : undefined} aria-controls={menu.open ? menu.id : undefined}
        aria-activedescendant={menu.open && menu.items[menu.index] ? `${menu.id}-${menu.index}` : undefined}
        placeholder={placeholder} enterKeyHint={phone ? "enter" : "send"}
        onChange={(event) => {
          const { value, selectionStart, selectionEnd } = event.target;
          setDraft(value); setCaret([selectionStart, selectionEnd]);
        }}
        onSelect={(event) => setCaret([event.currentTarget.selectionStart, event.currentTarget.selectionEnd])}
        onFocus={() => setFocused(true)}
        onPaste={(event) => {
          const files = clipboardFiles(event.clipboardData);
          if (!files.length) return;
          event.preventDefault();
          void uploadFiles(files);
        }}
        onCompositionStart={() => { composing.current = true; setIme(true); }}
        onCompositionEnd={(event) => {
          composing.current = false; setIme(false); setCaret([event.currentTarget.selectionStart, event.currentTarget.selectionEnd]);
        }}
        onKeyDown={(event) => {
          if (composing.current || event.nativeEvent.isComposing || event.keyCode === 229) return;
          if (event.key === "Enter" && event.repeat) { event.preventDefault(); return; }
          if ((modifiers.ctrl || modifiers.alt) && event.key.length === 1 && !event.ctrlKey && !event.metaKey) {
            event.preventDefault();
            if (onCharacter(modifyCharacter(event.key, modifiers))) clearModifiers();
            return;
          }
          if (menu.key(event)) { event.preventDefault(); event.stopPropagation(); return; }
          if (composerAction(event, phone) === "send") { event.preventDefault(); void send(); }
        }} />
      <div className="tap-composer-row">
        <div className="tap-composer-tools">
          <span className="tap-menu-anchor">
            <button type="button" className="tap-tool is-icon" aria-label={t("add")} title={t("add")}
              aria-haspopup="menu" aria-expanded={adding} disabled={disabled || sending} onPointerDown={keepFocus} onClick={() => setAdding(!adding)}>
              <Plus size={17} />
            </button>
            <Menu open={adding} onClose={() => setAdding(false)} label={t("add")} placement="up-start">
              <button type="button" role="menuitem" onClick={() => { setAdding(false); filePicker.current?.click(); }}>
                <Paperclip size={16} /><span>{t("uploadFile")}</span>
              </button>
              <button type="button" role="menuitem" onClick={() => { setAdding(false); onDirect(); }}>
                <Keyboard size={16} /><span>{t("direct")}</span>
              </button>
            </Menu>
          </span>
          <button type="button" className="tap-tool is-icon" aria-label={t("uploadFile")} title={t("uploadFile")}
            disabled={disabled || sending} onPointerDown={keepFocus} onClick={() => filePicker.current?.click()}>
            <Paperclip size={16} />
          </button>
        </div>
        <div className="tap-composer-actions">
          {modelControls}
          <div className="tap-composer-send">
          {executing && hasInput && (
            <button type="button" className="tap-send-stop" aria-label={t("interrupt")} title={t("interruptExecution")}
              disabled={disabled} onPointerDown={keepFocus} onClick={onInterrupt}>
              <Square size={14} fill="currentColor" aria-hidden />
            </button>
          )}
          {executing && !hasInput ? (
            <button type="button" className="tap-send is-stop" aria-label={t("interrupt")} title={t("interruptExecution")}
              disabled={disabled} onPointerDown={keepFocus} onClick={onInterrupt}>
              <Square size={14} fill="currentColor" aria-hidden />
            </button>
          ) : (
            <button type="button" className="tap-send" aria-label={t("send")} title={t("send")}
              disabled={!canSend} onPointerDown={keepFocus} onClick={() => void send()}>
              {sending ? <LoaderCircle size={17} className="tap-spin" /> : <ArrowUp size={18} strokeWidth={2.3} />}
            </button>
          )}
          </div>
        </div>
      </div>
      <input ref={filePicker} type="file" multiple hidden onChange={(event) => {
        const files = Array.from(event.target.files ?? []);
        event.target.value = "";
        void uploadFiles(files);
      }} />
    </div>
    <ImageLightbox image={lightbox} onClose={() => setLightbox(null)} t={t} />
  </div>;
}
