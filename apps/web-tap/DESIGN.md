---
name: CLI-Manager Tap workspace
description: Quiet session-oriented workspace with a native dark terminal
colors:
  primary: "oklch(.54 .2 280)"
  primary-soft: "primary at 9%"
  background: "oklch(1 0 0)"
  surface: "oklch(.985 .002 285.82)"
  muted: "oklch(.965 .003 285.82)"
  foreground: "oklch(.145 .014 285.82)"
  secondary: "oklch(.52 .014 285.82)"
  line: "oklch(.922 .003 285.82)"
  bubble: "oklch(.935 .04 283)"
  terminal: "#1c1b22"
  terminal-text: "#e4e4e7"
  terminal-cursor: "#c4b5fd"
  dark-background: "oklch(.165 .012 285.82)"
  dark-primary: "oklch(.72 .14 280)"
typography:
  body:
    fontFamily: '-apple-system, BlinkMacSystemFont, "SF Pro Text", "Segoe UI", "PingFang SC", "Microsoft YaHei", system-ui, sans-serif'
    fontSize: "14px desktop, 13px phone"
    lineHeight: 1.5
  conversation: "15px desktop, 14px phone (12-22, user setting), line-height 1.6"
  composer: "14px desktop, 15px phone"
  title: "14px/600 desktop, 13.5px/600 phone"
  meta: "12px desktop, 10.5px mono phone subtitle"
  terminal: "13px system mono (desktop), 12px Tap Mono (phone), 9-22"
rounded:
  key: "8px (7px phone)"
  control: "8px"
  menu: "10px"
  terminal: "12px (10px phone)"
  bubble: "12px"
  composer: "16px (14px phone)"
  sheet: "14px desktop, 16px top corners phone"
spacing:
  key-gap: "6px (4px phone)"
  stage: "12px 16px (6px phone)"
  chat-column: "min(100%, max(760px, 78cqi), 1180px)"
layout:
  sidebar: "272px"
  side-panel: "320px, docked at >= 1152px"
  phone-drawer: "min(86vw, 340px)"
---

# Design System: Tap workspace

## Overview

This Operate surface preserves the user's established Tap-Code direction: quiet neutral workspace, folder-grouped sessions, native dark terminal, a bottom composer with a two-row key strip, and phone-first gestures. Product truth and constraints live in `PRODUCT.md`; this record describes the implemented visual system, not additional feature promises.

This scope is `apps/web-tap` only. Classic Web keeps its own glass/blue visual guidelines. Source of truth: `src/styles.css` (tokens, shell, menus, overlays), `src/session.css` (terminal, conversation, dock) and `src/panels.css` (sidebar, side panel, settings).

## Colors

Violet marks selection, running state, focus and the send action. Neutral tonal surfaces carry hierarchy; muted foreground is readable content, not disabled decoration. Status colors always accompany text or an icon: green connection dot, red blinking dot when the link drops, violet running dot, hollow ring when ended. The user bubble is a violet tint, never dark, so it cannot be confused with code.

Dark mode replaces surface/text/border tokens without changing composition. The native terminal and code blocks stay `#1c1b22` in either theme.

## Typography

System sans carries UI and conversation text; mono carries terminal geometry, paths, branch names and the phone subtitle. The OFL Inconsolata face (Tap Mono) narrows Latin glyphs on phones. Times are 24-hour; counts use tabular numbers. Meta rows use one font with 3px CSS-drawn dots so separators align.

## Layout

Desktop: a collapsible 272px sidebar, the session column, and an optional 320px side panel that docks when the window is at least 1152px wide and floats over a light scrim otherwise. Chat and composer share one column width that grows with the window; in desktop terminal view without a draft, the bottom composer collapses into a single-row compact terminal bar (`TerminalCompactBar`) to maximize vertical terminal space. Phone: the topbar holds only the navigation button, title block, view toggle, side-panel button and the ⋯ menu; the sidebar and side panel become edge-swipe drawers.

The dock is ordered key strip → composer (or compact terminal bar) → one status row. The key strip appears only in terminal view (default on for touch) and steps aside while a message is being written. The status row shows clickable terminal size/mode, project/files shortcut, Git branch and +N −M only; data CLI-Manager does not report (model, usage, limits) is absent rather than explained.

The keyboard translates the app shell rather than shrinking content. Desktop PTY ownership yields on desktop blur/hide and can be toggled manually via `Fit browser / Follow desktop`; mirrored desktop grids render in a centered framed canvas (`--term-stage-bg`), while the phone reading view reflows text and clips drawn rules instead of wrapping them.

## Elevation & Depth

The workspace is flat with one-pixel borders. The composer, floating buttons and menus use a soft float shadow; sheets, drawers and the floating side panel use the overlay shadow with a scrim. Menus open in 200ms, sheets in 250-320ms, drawers in 320ms; exits are shorter. Reduced motion disables all of it.

## Components

- Session rows & workspace navigation: pinned "Active" running sessions section at top with `.is-live` running pulse, `+` parallel launch and two-step inline confirm `×` close (`.tap-row-end.is-confirm`); project tree deduplicates same-folder projects via compact CLI badges instead of repeating paths, keeps idle projects (no sessions or worktrees) chevron-free with direct click-to-start, and always renders an explicit `.tap-folder-caret` expand/collapse chevron on projects with ≥1 session or worktree alongside numbered child sessions (`#1`/`#2`), two-step inline confirm `×` close, and unstarted worktree rows; `NewSession` provides a sticky-search, CLI-filtered, keyboard-navigable Quick Launcher with clickable worktree branch pills; when no session is selected, the empty workspace presents quick-resume active cards, a quick-start project grid (up to 6 startable projects), and a "Browse all projects…" trigger.
- Topbar: sidebar expand trigger (when collapsed), status glyph + title + inline CLI/worktree badges (status text shown only when non-running/disconnected), segmented chat/terminal toggle, +N −M changes chip, and ⋯ menu.
- ⋯ menu: "New session in this project" parallel launcher (`onNewProjectSession`), terminal font stepper, settings, and a danger "End session…" that turns the menu into an inline confirmation tied to that session.
- Composer: optional horizontal pending-attachment strip above the textarea (56x56 image thumbnail tiles with immediate local preview + lightbox, or compact AGY file chips showing `FileText`, filename and formatted size for general files up to 20 MiB, upload spinner, hover/focus/touch `×` remove, never raw host paths in the field), drag-and-drop highlight (`.is-dragging`), multiline textarea with agent-specific placeholder, "+" menu (`Upload file`, `Type directly`), direct Paperclip upload button, optional AGY Model & Reasoning Effort pills with upward `useOverlay` popovers (`ModelControls` with `.tap-model-header` manual `RefreshCw` reload, auto-refresh on empty open, clear loading/host-upgrade/retry hints, search when > 6 items, custom ID apply, disabled while running; hidden when model switching is unsupported), and a fused Send/Interrupt slot at bottom-right (primary stop button `.tap-send.is-stop` when executing with empty input, compact `.tap-send-stop` beside `.tap-send` when executing with input, normal `.tap-send` when idle, driven strictly by `hostActivity === "running"`, `awaitingResponse`, or an open turn); disabled state keeps the draft and attachments and names the reason.
- Conversation: right-aligned AGY User Prompt Card with subtle elevated surface and crisp border in light/dark themes, inline clickable thumbnail gallery for images + clean filename pill fallback (and `.tap-attachment-pill.is-file` for non-image files), quiet copy-prompt action, and long-prompt clamp with "Show more"; live thinking/working indicator (`.tap-turn-live`) beneath the latest turn while awaiting a reply (cleared immediately upon interrupt or settled host `TerminalStatus.activity`); quiet `.tap-turn-interrupted` pill when a turn is aborted/interrupted (without creating a user prompt card for interrupt markers); unboxed assistant Markdown, a footer with copy and 24-hour time, and a "jump to latest" button with an unread dot.
- Process steps (from Tap-Code): structured AGY collapsible progress container (`.tap-fold-card` / `.tap-fold`) with status icon or live spinner, step count, model pill, duration, and inline `+N −M` summary; inside `.tap-process`, one compact row per tool call behind a thin left rule (chevron, muted icon, localized verb, mono key parameter, right-aligned +N −M or exit code). Details stay folded; diffs use tinted add/delete lines with a sign column (line numbers only when known), command output sits in the same `#1c1b22` block as the terminal, task lists use status circles. The turn footer adds elapsed time and +N −M ("~" when incomplete); a tick rail on the right and a search bar above the column navigate loaded turns.
- Side panel: segmented Details / Changes / Files tabs, Git status letters, file and diff previews with a back header.
- Overlays: portal layer (`#overlays`) with fixed backdrop siblings (`Sheet`, `Menu`, `Drawer`, `ImageLightbox`); no `inert`/`showModal()`. Only the top overlay handles Escape and Tab; touch never steals focus or reopens the keyboard.

## Do's and Don'ts

- Do preserve hierarchy, spacing and action positions in both languages and themes.
- Do keep offline, ended, unsupported and uncertain-delivery states explicit.
- Do use the native terminal for native permissions and menus.
- Don't show controls for unavailable queue/Push/usage capabilities or unadvertised model switch controls on old hosts/generic shells.
- Don't use native `<select>` menus or one-tap destructive actions.
- Don't import Classic Web view/state modules to approximate this identity.
- Don't shrink a desktop-owned terminal into unreadable phone text; offer the explicit reading/native toggle.
