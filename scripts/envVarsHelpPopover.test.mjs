import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
  INITIAL_HOVER_CLICK_POPOVER_STATE,
  reduceHoverClickPopoverState,
  shouldScheduleHoverClose,
} from "../src/features/projects/lib/hoverClickPopover.ts";

test("hovering trigger opens without pinning and allows hover-leave -> content-enter transition", () => {
  let state = reduceHoverClickPopoverState(INITIAL_HOVER_CLICK_POPOVER_STATE, {
    type: "pointerEnter",
  });
  assert.deepEqual(state, { open: true, pinned: false });
  assert.equal(shouldScheduleHoverClose(state), true);

  // Moving into popover content keeps it open and timer check while hovering preserves open state
  state = reduceHoverClickPopoverState(state, { type: "pointerEnter" });
  state = reduceHoverClickPopoverState(state, {
    type: "hoverCloseTimeout",
    isHovering: true,
    isTriggerFocusVisible: false,
  });
  assert.deepEqual(state, { open: true, pinned: false });

  // Once pointer leaves both trigger and content and trigger is not focus-visible, timeout closes it
  state = reduceHoverClickPopoverState(state, {
    type: "hoverCloseTimeout",
    isHovering: false,
    isTriggerFocusVisible: false,
  });
  assert.deepEqual(state, { open: false, pinned: false });
});

test("clicking trigger after hovering pins popover open instead of toggling closed", () => {
  let state = reduceHoverClickPopoverState(INITIAL_HOVER_CLICK_POPOVER_STATE, {
    type: "pointerEnter",
  });
  state = reduceHoverClickPopoverState(state, { type: "triggerClick" });
  assert.deepEqual(state, { open: true, pinned: true });
  assert.equal(shouldScheduleHoverClose(state), false);

  // Leaving the trigger or blurring outside keeps pinned popover open so Copy remains clickable
  state = reduceHoverClickPopoverState(state, {
    type: "hoverCloseTimeout",
    isHovering: false,
    isTriggerFocusVisible: false,
  });
  state = reduceHoverClickPopoverState(state, {
    type: "blurOutside",
    isHovering: false,
  });
  assert.deepEqual(state, { open: true, pinned: true });

  // Clicking the trigger a second time toggles the pinned popover closed
  state = reduceHoverClickPopoverState(state, { type: "triggerClick" });
  assert.deepEqual(state, { open: false, pinned: false });
});

test("direct click without prior hover pins open and dismiss resets state", () => {
  let state = reduceHoverClickPopoverState(INITIAL_HOVER_CLICK_POPOVER_STATE, {
    type: "triggerClick",
  });
  assert.deepEqual(state, { open: true, pinned: true });

  state = reduceHoverClickPopoverState(state, { type: "dismiss" });
  assert.deepEqual(state, { open: false, pinned: false });
});

test("keyboard focus-visible opens unpinned, handles blur/timeout/escape-suppression correctly", () => {
  // Non-focus-visible focus (e.g. pointer focus) does not open
  let state = reduceHoverClickPopoverState(INITIAL_HOVER_CLICK_POPOVER_STATE, {
    type: "triggerFocus",
    isFocusVisible: false,
    suppressed: false,
  });
  assert.deepEqual(state, { open: false, pinned: false });

  // Suppressed focus (e.g. Escape returning focus to trigger) does not reopen
  state = reduceHoverClickPopoverState(INITIAL_HOVER_CLICK_POPOVER_STATE, {
    type: "triggerFocus",
    isFocusVisible: true,
    suppressed: true,
  });
  assert.deepEqual(state, { open: false, pinned: false });

  // Keyboard Tab (:focus-visible) opens unpinned
  state = reduceHoverClickPopoverState(INITIAL_HOVER_CLICK_POPOVER_STATE, {
    type: "triggerFocus",
    isFocusVisible: true,
    suppressed: false,
  });
  assert.deepEqual(state, { open: true, pinned: false });

  // Hover leave while trigger remains focus-visible keeps popover open
  state = reduceHoverClickPopoverState(state, {
    type: "hoverCloseTimeout",
    isHovering: false,
    isTriggerFocusVisible: true,
  });
  assert.deepEqual(state, { open: true, pinned: false });

  // Blur outside while hovering still keeps popover open
  state = reduceHoverClickPopoverState(state, {
    type: "blurOutside",
    isHovering: true,
  });
  assert.deepEqual(state, { open: true, pinned: false });

  // Blur outside when neither hovering nor pinned closes popover
  state = reduceHoverClickPopoverState(state, {
    type: "blurOutside",
    isHovering: false,
  });
  assert.deepEqual(state, { open: false, pinned: false });
});

test("ConfigModal wires EnvVarsHelpPopover and interactive dialog semantics", () => {
  const modalSource = readFileSync(
    new URL("../src/features/projects/components/ConfigModal.tsx", import.meta.url),
    "utf8",
  );
  const popoverSource = readFileSync(
    new URL("../src/features/projects/components/EnvVarsHelpPopover.tsx", import.meta.url),
    "utf8",
  );
  const focusControlsCss = readFileSync(
    new URL("../src/styles/components/focus-controls.css", import.meta.url),
    "utf8",
  );

  assert.match(modalSource, /<EnvVarsHelpPopover\s*\/>/);
  assert.doesNotMatch(modalSource, /envVarsHelpOpen/);
  assert.match(modalSource, /className="ui-config-form-label-row"/);
  assert.doesNotMatch(modalSource, /ui-config-form-label mb-0/);
  assert.match(
    focusControlsCss,
    /\.ui-config-form-label-row\s*>\s*\.ui-config-form-label\s*\{[^}]*margin-bottom:\s*0;/,
  );
  assert.match(popoverSource, /onOpenAutoFocus=/);
  assert.match(popoverSource, /onCloseAutoFocus=/);
  assert.match(popoverSource, /onEscapeKeyDown=/);
  assert.match(popoverSource, /clearTimeout/);
  assert.doesNotMatch(popoverSource, /role="tooltip"/);
});
