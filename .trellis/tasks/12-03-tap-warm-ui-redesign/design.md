# Design: Tap Workbench Warm Obsidian & Terracotta Redesign

## 1. Visual Tokens (`apps/web-tap/src/styles.css`)

### Light (`:root` — Warm Paper White + Terracotta)
- `--bg: #faf8f5`
- `--surface: #f3efe9`
- `--surface-elevated: #ffffff`
- `--fg: #1d1a17`
- `--fg-2: #4b443d`
- `--muted: #ece7df`
- `--muted-fg: #766e65`
- `--border: #e3ddd4`
- `--border-strong: #d1c9be`
- `--ring: #a39a8e`
- `--brand: oklch(.56 .145 38)`
- `--brand-solid: oklch(.56 .145 38)`
- `--brand-fg: #fffaf6`
- `--brand-soft: color-mix(in oklch, var(--brand) 10%, transparent)`
- `--success: oklch(.52 .14 148)`
- `--warning: oklch(.64 .145 68)`
- `--warning-soft: color-mix(in oklch, var(--warning) 12%, transparent)`
- `--warning-surface: #fbf3e4`
- `--warning-border: color-mix(in oklch, var(--warning) 40%, var(--border))`
- `--danger: oklch(.56 .19 25)`
- `--bubble: color-mix(in oklch, var(--brand) 7%, var(--surface))`
- `--bubble-fg: #2a1d17`
- `--term-bg: #151412`
- `--term-stage-bg: #0e0d0c`
- `--term-border: #322e2a`
- `--keycap-bg: #ffffff`
- `--keycap-border: #dad3c8`

### Dark (`:root[data-theme="dark"]` — Warm Obsidian + Terracotta)
- `--bg: #121110`
- `--surface: #191816`
- `--surface-elevated: #22201d`
- `--fg: #ece8e2`
- `--fg-2: #c2bbb2`
- `--muted: #23211e`
- `--muted-fg: #8e877e`
- `--border: #2c2926`
- `--border-strong: #3b3632`
- `--ring: #5a534c`
- `--brand: oklch(.67 .135 42)`
- `--brand-solid: oklch(.58 .135 40)`
- `--brand-fg: #fffaf6`
- `--brand-soft: color-mix(in oklch, var(--brand) 14%, transparent)`
- `--success: oklch(.72 .135 148)`
- `--warning: oklch(.78 .135 72)`
- `--warning-soft: color-mix(in oklch, var(--warning) 13%, transparent)`
- `--warning-surface: #241d15`
- `--warning-border: color-mix(in oklch, var(--warning) 42%, var(--border))`
- `--danger: oklch(.68 .17 24)`
- `--bubble: color-mix(in oklch, var(--brand) 8%, var(--surface))`
- `--bubble-fg: var(--fg)`
- `--term-bg: #151412`
- `--term-stage-bg: #0e0d0c`
- `--term-border: #2c2926`
- `--keycap-bg: #1e1c1a`
- `--keycap-border: #322e2a`

## 2. Component Contracts & Architecture

1. **Header & Terminal (`SessionHeader.tsx`, `Terminal.tsx`, `panels.css`, `turnRail.css`, `completion.css`)**:
   - Remove all residual cool violet hues (`280`, `283`, `285`, `#a78bfa`, `#c4b5fd`, `#1c1b22`).
   - `Terminal.tsx` Xterm theme updated to `#151412` background, `#ece8e2` foreground, `#d47451` cursor, `#d4745144` selection, plus optional `taskPill` slot inside `.tap-terminal-chips`.
2. **Process Steps & Real-Data Task Drawer (`tools.ts`, `TaskDrawer.tsx`, `Conversation.tsx`, `ConversationStep.tsx`, `ConversationActivity.tsx`, `chat.css`)**:
   - `tools.ts` exports `SessionTodos`, `latestSessionTodos(turns)`, `StepBreakdown`, `turnStepBreakdown(steps, views)`.
   - `TaskDrawer.tsx` exports `TaskDrawer` (collapsible dock task list card with terracotta progress bar) and `TerminalTaskPill` (compact terminal overlay chip).
   - `Conversation.tsx` keeps process folds default-collapsed and emits `onTodosChange?.(latestTodos)`.
   - `ConversationStep.tsx` adds `.is-command` card styling and failure badges; `ConversationActivity.tsx` adds `.is-reasoning` left border styling.
3. **Dock, KeyBar, Composer & Wiring (`i18n.ts`, `session.css`, `Composer.tsx`, `KeyBar.tsx`, `Dock.tsx`, `ModelControls.tsx`, `SessionView.tsx`)**:
   - `i18n.ts` adds bilingual `zh-CN`/`en-US` keys for tasks, step breakdowns, command summaries, and alert dismissal.
   - `Composer.tsx` renders warm amber `.tap-inline-error` with optional `onOpenTerminal` action and places `modelControls` directly beside the circular terracotta Send/Stop button.
   - `KeyBar.tsx` and `session.css` implement tactile dark/light rounded keycaps and real-data-only `DockStatus` / `TerminalCompactBar`.
   - `SessionView.tsx` manages `sessionTodos` + `tasksOpen` state, connecting `Conversation`, `Terminal`, and `TaskDrawer`.
