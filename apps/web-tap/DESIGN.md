---
name: CLI-Manager Tap workspace
description: Warm Obsidian Dark & Warm Paper Light session-oriented workspace with terracotta accents and a native dark terminal
colors:
  primary: "oklch(.58 .16 36)"
  primary-solid: "oklch(.58 .16 36)"
  primary-soft: "primary at 9% (14% dark)"
  background: "#ffffff"
  surface: "#fbfaf8"
  surface-elevated: "#ffffff"
  muted: "#f4f2ef"
  foreground: "#181715"
  secondary: "#6b655e"
  line: "#ece9e4"
  line-strong: "#ded9d1"
  bubble: "#fff6f2 (8% brand over surface dark)"
  warning-surface: "#fffbeb"
  terminal: "#151412"
  terminal-stage: "#0e0d0c"
  terminal-text: "#ece8e2"
  terminal-cursor: "#d47451"
  dark-background: "#121110"
  dark-surface: "#191816"
  dark-surface-elevated: "#22201d"
  dark-primary: "oklch(.67 .135 42)"
  dark-primary-solid: "oklch(.58 .135 40)"
  dark-warning-surface: "#241d15"
typography:
  body:
    fontFamily: '-apple-system, BlinkMacSystemFont, "SF Pro Text", "Segoe UI", "PingFang SC", "Microsoft YaHei", system-ui, sans-serif'
    fontSize: "14px desktop, 13px phone"
    lineHeight: 1.5
  conversation: "15px desktop, 14px phone (12-22, user setting), line-height 1.75"
  composer: "14px desktop, 15px phone"
  title: "14px/600 desktop and phone"
  meta: "12px desktop, 11px mono phone subtitle"
  terminal: "13px system mono (desktop), 12px Tap Mono (phone), 9-22"
rounded:
  key: "9px"
  control: "8px"
  menu: "10px"
  terminal: "12px (10px phone)"
  bubble: "14px"
  composer: "18px (16px phone)"
  sheet: "14px desktop, 16px top corners phone"
spacing:
  key-gap: "6px (4px phone)"
  stage: "10px 14px (6px phone)"
  chat-column: "min(100%, var(--chat-width, 840px)) centered (desktop user-resizable 600-1440px via left-edge hairline)"
layout:
  sidebar: "272px"
  side-panel: "320px, docked at >= 1152px"
  phone-drawer: "min(86vw, 340px)"
---

# Design System: Tap workspace

## Overview

This Operate surface preserves the user's established single-session Tap-Code direction—folder-grouped sessions, native dark terminal, a bottom composer with a two-row key strip, and phone-first gestures—rendered in a Warm Obsidian Dark + bright Warm Paper Light + Terracotta palette. Product truth and constraints live in `PRODUCT.md`; this record describes the implemented visual system, not additional feature promises.

This scope is `apps/web-tap` only (`index.html` and `src/`). Classic Web keeps its own visual guidelines. Source of truth: `src/styles.css` (warm tokens, shell, header, menus, overlays), `src/session.css` (terminal stage, mascot perch, task drawer, key strip, composer, dock status), `src/chat.css` (process fold cards, command rows, reasoning hairlines, diffs, chat search), `src/turnRail.css` (turn rail ticks/list), `src/completion.css` (completion popover), and `src/panels.css` (sidebar, side panel, settings, quick launcher).

## Colors

Terracotta (`--brand`: `oklch(.58 .16 36)` sunlit light / `oklch(.67 .135 42)` dark; `--brand-solid`: `oklch(.58 .16 36)` light / `oklch(.58 .135 40)` dark with `--brand-fg: #ffffff` light / `#fffaf6` dark) marks selection, running state, focus, active turn rail ticks, task meter fill, and the primary send action. Bright sunlit Warm Paper (`--bg: #ffffff`, `--surface: #fbfaf8`, `--surface-elevated: #ffffff`, `--muted: #f4f2ef`, `--border: #ece9e4`, `--border-strong: #ded9d1`, `--fg: #181715`) and Warm Obsidian (`--bg: #121110`, `--surface: #191816`, `--surface-elevated: #22201d`, `--fg: #ece8e2`) carry surface hierarchy; muted foreground (`#6b655e` light / `#8e877e` dark) is readable content, not disabled decoration.

Status colors always accompany text or an icon: green connection dot (`--success`), red blinking dot when the link drops (`--danger`), terracotta running dot (`--brand`), and hollow ring (`--ring`) when ended. Warm amber notice surfaces (`--warning-surface`: `#fffbeb` with `--warning-border: #f3d28e` light / `#241d15` dark) style offline, inline alert, and transcript error banners. User prompt bubbles stay crisp and bright in light mode (`--prompt-bg: #fff6f2` with `--bubble: #fff6f2` and `--bubble-fg: #261b16`) and gently warm in dark mode (`8%` brand tint over surface), never heavy dark, so they stay distinct from code.

Dark mode keeps its Warm Obsidian surface/text/border palette unchanged, and browser `meta[name="theme-color"]` follows `#ffffff` (light) / `#121110` (dark). The native xterm terminal (`#151412` bg, `#ece8e2` text, `#d47451` cursor, `#d4745144` selection), mirrored terminal stage (`#0e0d0c`), `ansi.ts` `TERMINAL_THEME` (`#151412` / `#ece8e2`), and `.tap-term` command output blocks stay warm obsidian dark in either theme.

## Typography

System sans carries UI and conversation text; mono carries terminal geometry, paths, branch names, command summaries, and the phone subtitle. Users can switch UI font presets (`uiFont`: `system` / `sans` / `serif` / `mono`) via `:root[data-ui-font]` (`--sans`) and terminal/code monospace presets (`monoFont`: `system` / `tap` / `cascadia` / `jetbrains` / `fira`) via `:root[data-mono-font]` (`--mono`) and `resolveTerminalFontFamily`. The OFL Inconsolata face (Tap Mono) narrows Latin glyphs on phones. Times are 24-hour; counts use tabular numbers. Meta rows use one font with 3px CSS-drawn dots so separators align.

## Layout

Desktop: a collapsible 272px sidebar (`--surface`), the session column (`--bg`), and an optional 320px side panel (`--surface`) that docks when the window is at least 1152px wide and floats over a warm scrim otherwise. Chat and composer share one column width; in desktop terminal view without a draft, the bottom composer collapses into a single-row compact terminal bar (`TerminalCompactBar`) to maximize vertical terminal space. Phone: the topbar holds the navigation button, a clean two-line title + `11px` mono subtitle block, compact segmented view toggle, side-panel button, and ⋯ menu; the sidebar and side panel become edge-swipe drawers. On narrow/phone viewports (`<= 767px`), `.tap-terminal-chips` sits as a non-overlapping top strip above `.tap-terminal-screen` (and `.tap-terminal-reader` offsets `top: 34px`) so terminal row 1 is never occluded.

The dock is ordered task drawer (when transcript todos exist) → key strip → composer (or compact terminal bar) → one status row. The key strip appears only in terminal view (default on for touch) and steps aside while a message is being written. `DockStatus` and `TerminalCompactBar` display strictly real host data (`linkOk`, terminal `size` / `webOwned` toggle, project/files shortcut, Git branch and `+N −M`, and desktop collapse button); quota or usage percentages the host does not report are never fabricated.

The keyboard translates the app shell rather than shrinking content. Desktop PTY ownership yields on desktop blur/hide and can be toggled manually via `Fit browser / Follow desktop`; mirrored desktop grids render in a centered framed canvas (`--term-stage-bg`), while the phone reading view reflows text and clips drawn rules instead of wrapping them.

## Elevation & Depth

The workspace relies on warm tonal separation and 1px `--border` / `--border-strong` lines. Elevated menus, popovers, the composer card, floating buttons, and the turn rail list use `--surface-elevated` (or `--surface` for the dark composer) with `--shadow-float` / `--shadow-overlay`; sheets and drawers use `--scrim`. Menus open in 200ms, sheets in 250-320ms, drawers in 320ms; exits are shorter. Reduced motion disables all of it.

## Components

- Session rows & workspace navigation: pinned "Active" running sessions section at top with `.is-live` terracotta pulse, `+` parallel launch and two-step inline confirm `×` close (`.tap-row-end.is-confirm`); calm neutral active row selection (`--surface-elevated` with 1px `--border` inset stroke in dark, clean `#f1efec` in light) marked by a 2px terracotta left pill bar (`.tap-open-mark`), crisp `.tap-search` (`#ffffff` light / `--bg` dark), calm neutral `.tap-cli-tag` and `.tap-count` pills, unified `18px` `.tap-folder-caret` / `.tap-folder-indent` alignment, `34px` comfortable row height, softer group folder icons (`opacity: 0.65`), and subtle `.tap-folder-items` tree hairlines; project tree deduplicates same-folder projects via compact CLI badges instead of repeating paths, keeps idle projects chevron-free with direct click-to-start, and always renders an explicit `.tap-folder-caret` expand/collapse chevron on projects with ≥1 session or worktree alongside numbered child sessions (`#1`/`#2`), two-step inline confirm `×` close, and unstarted worktree rows; `NewSession` provides a sticky-search, CLI-filtered, keyboard-navigable Quick Launcher with clickable worktree branch pills; when no session is selected, the empty workspace presents quick-resume active cards, a quick-start project grid (up to 6 startable projects), and a "Browse all projects…" trigger.
- Topbar (`SessionHeader.tsx`): sidebar expand trigger (when collapsed), terracotta running dot with soft halo (`.tap-status.is-running`) + title + inline CLI/worktree badges (status text shown only when non-running/disconnected), crisp segmented `[Chat | Terminal]` toggle (`1px solid var(--border-strong)` on `--surface` track with `--surface-elevated` active pill), `+N −M` changes chip, and ⋯ menu; clean two-line title + mono subtitle hierarchy on mobile.
- ⋯ menu & Settings (`Settings.tsx`): "New session in this project" parallel launcher (`onNewProjectSession`), terminal font stepper, settings, and a danger "End session…" that turns the menu into an inline confirmation tied to that session; Settings Display card adds wrapping `role="radiogroup"` / `role="radio"` selectors (with per-chip font previews) for `uiFont` (`System` / `Sans` / `Serif` / `Mono`) and `monoFont` (`System` / `Tap Mono` / `Cascadia` / `JetBrains` / `Fira`) synced to `root.dataset.uiFont` / `root.dataset.monoFont` and `Terminal.tsx` (`resolveTerminalFontFamily`), plus the `showMascot` / `showMascotHint` switch bound to `preferences.ts` `mascot` (default `true`).
- Task drawer & terminal task pill (`TaskDrawer.tsx`): real-data `SessionTodos` derived via `latestSessionTodos(turns)` from transcript `TodoWrite` / `update_plan` tool steps (never fabricated). In `SessionView`, `TaskDrawer` (`.tap-task-card`) docks directly above `KeyBar` / `Composer` with a `ListTodo` icon, `taskProgress` label (`任务 done/total` / `Tasks done/total`), 4px rounded `--brand` progress meter (`.tap-task-meter`), current `in_progress`/`pending` task preview, and collapsible `.tap-task-list` (`.is-completed`, `.is-in_progress`, `.is-pending`, `.is-other`). In terminal view, `TerminalTaskPill` renders first inside `.tap-terminal-chips` (`Terminal.tsx` `taskPill` prop) showing `done/total` and toggling the drawer open.
- Agent mascot & icons (`AgentMascot.tsx`, `AgentIcon.tsx`, `SessionView.tsx`, `Composer.tsx`): `AgentIcon.tsx` renders crisp inline `24x24` marks for `claude-code` (official terracotta `#D97757` Clawd silhouette) and `codex` (frameless periwinkle-to-cobalt blossom + `>_` prompt with per-instance `useId()` gradient) across the header, sidebar, inspector, launchpad, and quick launcher while delegating other CLIs to `CliToolIcon` / `TerminalSquare`. In chat view when enabled (`defaults.mascot ?? true`), `AgentMascot.tsx` renders a crisp `24x20` (`shapeRendering="crispEdges"`, `38x32px` desktop / `34x28px` phone) pixel companion matching the active session CLI (`claude`/`claude-code` official terracotta Clawd pixel silhouette with charcoal eyes, `codex` 6-lobe periwinkle-indigo blossom-prompt pixel buddy with white `>_` glyph and perched feet, `gemini`/`agy` honey-gold & indigo bee, `kimi` mint bunny, or default `cli` `>_` bot). Reflects `mood` (`idle` breathing, `working` bounce + spark pixels, `sleeping` dimmed + `zZ`), supports non-focusing 450ms boop hops (`tabIndex={-1}`, `onPointerDown` `preventDefault()`), obeys `@media (prefers-reduced-motion: reduce)`, perches above `.tap-task-card` (`.tap-dock-mascot` inside `.tap-dock-task-wrap`) whenever `sessionTodos` is shown or directly on `.tap-composer` (`.tap-composer-mascot`) otherwise, and auto-hides whenever completion popups (`menu.open`) or `.tap-inline-error` banners appear.
- KeyBar & Composer (`KeyBar.tsx`, `Composer.tsx`, `ModelControls.tsx`, `modelPicker.ts`): tactile `KeyBar` keycaps (`--keycap-bg`, `--keycap-border`, `9px` radius, `32px` desktop / `34px` phone height, subtle top highlight and bottom edge shadow, terracotta `.is-enter` icon and `.is-latched` Ctrl/Alt ring). Warm elevated `Composer` card (`--surface-elevated` light / `--surface` dark, `1px solid var(--border-strong)`, `18px` desktop / `16px` phone radius, subtle terracotta `:focus-within` ring), optional horizontal pending-attachment strip above the textarea (56×56 image thumbnail tiles with immediate local preview + lightbox, or `.tap-composer-file-chip` for general files up to 20 MiB), drag-and-drop highlight (`.is-dragging`), left tools (`+` menu and `Paperclip` upload), right-aligned `modelControls` (featuring normalized model matching, active `.tap-model-current` summary banner, provider tags, family grouping, auto-scroll to `[aria-selected="true"]`, and search clear) directly beside the circular terracotta Send/Stop button (`--brand-solid` + `#fffaf6` arrow; fused `.tap-send.is-stop` / `.tap-send-stop` when executing, reconciled with transcript turn completion), and warm amber `.tap-inline-error` alert banner (`--warning-surface`, `--warning-border`, `12px` radius, `CircleAlert` icon, optional `onOpenTerminal` `"Open terminal"` action button, and `×` dismiss button with `dismissAlert`).
- Conversation & Process steps (`Conversation.tsx`, `ConversationStep.tsx`, `ConversationActivity.tsx`, `markdown.ts`): chat-style turn layout (desktop left-edge hover hairline resize handle `.tap-chat-resize-handle` adjusting `--chat-width` 600–1440px symmetrically) pairing right-aligned User Prompt Cards (`--prompt-bg`, `--prompt-border`, `16px 16px 4px 16px`) with left-aligned Agent rows (`.tap-agent-row` featuring a `32×32px` desktop / `26×26px` mobile `.tap-agent-avatar` rendering `AgentIcon` with subtle terracotta `.is-live` halo, `.tap-agent-head` displaying the adapter name, and dedicated `.tap-agent-bubble` answer cards `4px 16px 16px 16px` over `--surface`, followed by optional warm terracotta-accented `.tap-recap` callouts for Claude `away_summary` session recaps). `Message` and reasoning Markdown render via `remarkGfm` (`singleTilde: false`) + `remarkCjkEmphasis` (`markdown.ts`) so CJK punctuation-adjacent emphasis/strong/strikethrough and inline-code-adjacent delimiters format reliably without corrupting literal expressions or search indexing. Live turns auto-expand the bordered outer process card (`.tap-agent-body > .tap-fold-card`) to show compact single-line reasoning (`思考 / 摘要`) and tool step rows (individual reasoning/tool details expand on demand) and automatically collapse when the turn ends; completed turns start folded. `<task-notification>` messages project as clean Agent `tool_result` steps (`subagentFinished`) and local-command XML blocks are filtered without generating user prompt bubbles.
- Side panel: segmented Details / Changes / Files tabs (`--surface-elevated` active pill over `--muted` light / `--bg` dark track), Git status letters, file and diff previews with a back header.
- Overlays: portal layer (`#overlays`) with fixed backdrop siblings (`Sheet`, `Menu`, `Drawer`, `ImageLightbox`); no `inert`/`showModal()`. Only the top overlay handles Escape and Tab; touch never steals focus or reopens the keyboard.

## Do's and Don'ts

- Do preserve hierarchy, spacing, and bilingual (`zh-CN` / `en-US`) + dual-theme (`light` / `dark`) parity.
- Do keep offline, ended, unsupported, and uncertain-delivery states explicit.
- Do use the native terminal for native permissions and menus.
- Don't fabricate task lists, quota percentages, usage counters, or unavailable capabilities; keep `TaskDrawer` and `DockStatus` strictly grounded in host data.
- Don't truncate final assistant answers or auto-expand completed/historical process cards or individual tool step details by default; live turns auto-expand process & reasoning while running and collapse when answered.
- Don't use native `<select>` menus or one-tap destructive actions.
- Don't import Classic Web (`apps/web`) UI or state modules into `apps/web-tap`.
- Don't shrink a desktop-owned terminal into unreadable phone text; offer the explicit reading/native toggle.
