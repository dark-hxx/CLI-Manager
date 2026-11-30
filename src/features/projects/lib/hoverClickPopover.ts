export const HOVER_POPOVER_CLOSE_DELAY_MS = 200;

export interface HoverClickPopoverState {
  open: boolean;
  pinned: boolean;
}

export const INITIAL_HOVER_CLICK_POPOVER_STATE: HoverClickPopoverState = {
  open: false,
  pinned: false,
};

export type HoverClickPopoverAction =
  | { type: "pointerEnter" }
  | { type: "hoverCloseTimeout"; isHovering: boolean; isTriggerFocusVisible: boolean }
  | { type: "triggerClick" }
  | { type: "triggerFocus"; isFocusVisible: boolean; suppressed: boolean }
  | { type: "blurOutside"; isHovering: boolean }
  | { type: "dismiss" };

export function shouldScheduleHoverClose(state: HoverClickPopoverState): boolean {
  return state.open && !state.pinned;
}

export function reduceHoverClickPopoverState(
  state: HoverClickPopoverState,
  action: HoverClickPopoverAction,
): HoverClickPopoverState {
  switch (action.type) {
    case "pointerEnter":
      return { ...state, open: true };
    case "hoverCloseTimeout":
      if (state.pinned || action.isHovering || action.isTriggerFocusVisible) {
        return state;
      }
      return INITIAL_HOVER_CLICK_POPOVER_STATE;
    case "triggerClick":
      if (state.open && state.pinned) {
        return INITIAL_HOVER_CLICK_POPOVER_STATE;
      }
      return { open: true, pinned: true };
    case "triggerFocus":
      if (action.suppressed || !action.isFocusVisible) {
        return state;
      }
      return { ...state, open: true };
    case "blurOutside":
      if (state.pinned || action.isHovering) {
        return state;
      }
      return INITIAL_HOVER_CLICK_POPOVER_STATE;
    case "dismiss":
      return INITIAL_HOVER_CLICK_POPOVER_STATE;
  }
}
