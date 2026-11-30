import {
  useCallback,
  useEffect,
  useId,
  useRef,
  useState,
  type FocusEvent,
  type MouseEvent,
  type PointerEvent,
} from "react";
import { toast } from "sonner";
import { useI18n } from "../../../shared/i18n/index";
import { copyTextToClipboard } from "../../../shared/platform/systemClipboard";
import { Button } from "../../../shared/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "../../../shared/ui/popover";
import {
  HOVER_POPOVER_CLOSE_DELAY_MS,
  INITIAL_HOVER_CLICK_POPOVER_STATE,
  reduceHoverClickPopoverState,
  shouldScheduleHoverClose,
  type HoverClickPopoverAction,
  type HoverClickPopoverState,
} from "../lib/hoverClickPopover";

const ENVIRONMENT_VARIABLES_JSON_EXAMPLE = `{
  "HTTP_PROXY": "http://127.0.0.1:7897",
  "HTTPS_PROXY": "http://127.0.0.1:7897"
}`;

export function EnvVarsHelpPopover() {
  const { t } = useI18n();
  const helpId = useId();
  const [state, setState] = useState<HoverClickPopoverState>(INITIAL_HOVER_CLICK_POPOVER_STATE);
  const stateRef = useRef<HoverClickPopoverState>(INITIAL_HOVER_CLICK_POPOVER_STATE);
  const triggerRef = useRef<HTMLButtonElement | null>(null);
  const contentRef = useRef<HTMLDivElement | null>(null);
  const copyButtonRef = useRef<HTMLButtonElement | null>(null);
  const closeTimerRef = useRef<number | null>(null);
  const hoveringTriggerRef = useRef(false);
  const hoveringContentRef = useRef(false);
  const suppressNextFocusOpenRef = useRef(false);
  const focusContentOnOpenRef = useRef(false);
  const returnFocusOnCloseRef = useRef(false);

  const clearCloseTimer = useCallback(() => {
    if (closeTimerRef.current !== null) {
      window.clearTimeout(closeTimerRef.current);
      closeTimerRef.current = null;
    }
  }, []);

  useEffect(() => clearCloseTimer, [clearCloseTimer]);

  const applyAction = useCallback((action: HoverClickPopoverAction) => {
    const next = reduceHoverClickPopoverState(stateRef.current, action);
    if (!next.open) {
      hoveringContentRef.current = false;
    }
    stateRef.current = next;
    setState(next);
    return next;
  }, []);

  const isNodeInsideHelp = useCallback((node: EventTarget | null) => {
    return (
      node instanceof Node &&
      Boolean(triggerRef.current?.contains(node) || contentRef.current?.contains(node))
    );
  }, []);

  const scheduleClose = useCallback(() => {
    clearCloseTimer();
    if (!shouldScheduleHoverClose(stateRef.current)) return;
    closeTimerRef.current = window.setTimeout(() => {
      closeTimerRef.current = null;
      const trigger = triggerRef.current;
      const isTriggerFocusVisible = Boolean(
        trigger && document.activeElement === trigger && trigger.matches(":focus-visible"),
      );
      applyAction({
        type: "hoverCloseTimeout",
        isHovering: hoveringTriggerRef.current || hoveringContentRef.current,
        isTriggerFocusVisible,
      });
    }, HOVER_POPOVER_CLOSE_DELAY_MS);
  }, [applyAction, clearCloseTimer]);

  const handleTriggerPointerEnter = (event: PointerEvent<HTMLButtonElement>) => {
    if (event.pointerType === "touch") return;
    hoveringTriggerRef.current = true;
    clearCloseTimer();
    applyAction({ type: "pointerEnter" });
  };

  const handleTriggerPointerLeave = (event: PointerEvent<HTMLButtonElement>) => {
    if (event.pointerType === "touch") return;
    hoveringTriggerRef.current = false;
    scheduleClose();
  };

  const handleContentPointerEnter = (event: PointerEvent<HTMLDivElement>) => {
    if (event.pointerType === "touch") return;
    hoveringContentRef.current = true;
    clearCloseTimer();
    applyAction({ type: "pointerEnter" });
  };

  const handleContentPointerLeave = (event: PointerEvent<HTMLDivElement>) => {
    if (event.pointerType === "touch") return;
    hoveringContentRef.current = false;
    scheduleClose();
  };

  const handleTriggerClick = (event: MouseEvent<HTMLButtonElement>) => {
    event.preventDefault();
    clearCloseTimer();
    const prev = stateRef.current;
    const next = applyAction({ type: "triggerClick" });
    if (event.detail === 0 && next.open && next.pinned) {
      if (prev.open) {
        copyButtonRef.current?.focus();
      } else {
        focusContentOnOpenRef.current = true;
      }
    }
  };

  const handleTriggerFocus = (event: FocusEvent<HTMLButtonElement>) => {
    const suppressed = suppressNextFocusOpenRef.current;
    suppressNextFocusOpenRef.current = false;
    const isFocusVisible = event.currentTarget.matches(":focus-visible");
    if (!suppressed && isFocusVisible) {
      clearCloseTimer();
    }
    applyAction({ type: "triggerFocus", isFocusVisible, suppressed });
  };

  const handleHelpBlur = (event: FocusEvent<HTMLElement>) => {
    if (event.currentTarget === triggerRef.current) {
      suppressNextFocusOpenRef.current = false;
    }
    if (isNodeInsideHelp(event.relatedTarget)) return;
    applyAction({
      type: "blurOutside",
      isHovering: hoveringTriggerRef.current || hoveringContentRef.current,
    });
  };

  const handleCopyEnvVarsExample = async () => {
    try {
      await copyTextToClipboard(ENVIRONMENT_VARIABLES_JSON_EXAMPLE);
      toast.success(t("configModal.envVarsHelp.copySuccess"));
    } catch (copyError) {
      toast.error(t("configModal.envVarsHelp.copyFailed"), { description: String(copyError) });
    }
  };

  return (
    <Popover
      open={state.open}
      onOpenChange={(nextOpen) => {
        if (!nextOpen) {
          clearCloseTimer();
          applyAction({ type: "dismiss" });
        }
      }}
    >
      <PopoverTrigger asChild>
        <button
          ref={triggerRef}
          type="button"
          className={`ui-focus-ring inline-flex h-4 w-4 shrink-0 items-center justify-center rounded-full border text-[10px] font-bold leading-none transition-colors hover:border-primary/60 hover:bg-primary/10 hover:text-primary ${
            state.open ? "border-primary/60 bg-primary/10 text-primary" : "border-border/70 text-text-muted"
          }`}
          aria-label={t("configModal.a11y.envVarsHelp")}
          aria-describedby={state.open ? helpId : undefined}
          onPointerEnter={handleTriggerPointerEnter}
          onPointerLeave={handleTriggerPointerLeave}
          onClick={handleTriggerClick}
          onFocus={handleTriggerFocus}
          onBlur={handleHelpBlur}
        >
          ?
        </button>
      </PopoverTrigger>
      <PopoverContent
        ref={contentRef}
        id={helpId}
        aria-label={t("configModal.a11y.envVarsHelp")}
        side="bottom"
        align="start"
        className="z-[60] w-[min(22rem,calc(100vw-3rem))] p-3 text-xs text-text-secondary"
        onPointerEnter={handleContentPointerEnter}
        onPointerLeave={handleContentPointerLeave}
        onBlur={handleHelpBlur}
        onEscapeKeyDown={() => {
          returnFocusOnCloseRef.current = true;
        }}
        onOpenAutoFocus={(event) => {
          if (!focusContentOnOpenRef.current) {
            event.preventDefault();
          }
          focusContentOnOpenRef.current = false;
        }}
        onCloseAutoFocus={(event) => {
          if (!returnFocusOnCloseRef.current) {
            event.preventDefault();
            return;
          }
          returnFocusOnCloseRef.current = false;
          if (document.activeElement !== triggerRef.current) {
            suppressNextFocusOpenRef.current = true;
          }
        }}
      >
        <p className="leading-relaxed">{t("configModal.envVarsHelp")}</p>
        <div className="mt-2 overflow-hidden rounded-lg border border-border/60 bg-surface-container-high">
          <div className="flex items-center justify-end border-b border-border/50 px-2 py-1">
            <Button
              ref={copyButtonRef}
              type="button"
              variant="ghost"
              size="sm"
              className="h-6 px-2 text-[11px]"
              onClick={() => void handleCopyEnvVarsExample()}
            >
              {t("common.copy")}
            </Button>
          </div>
          <pre className="overflow-x-auto px-3 py-2 font-mono text-[11px] leading-5 text-text-primary">
            {ENVIRONMENT_VARIABLES_JSON_EXAMPLE}
          </pre>
        </div>
      </PopoverContent>
    </Popover>
  );
}
