# Settings visual contracts

- `SettingsModal` owns a `SettingsThemeProvider` and a `settings-scope` surface. The nested provider uses `MantineThemeProvider`, not another root-writing provider. User palette/font preferences remain authoritative.
- Shared settings UI lives in the settings feature. `SettingsSection` and `SettingsRow` own presentation only; store writes, pending-operation guards and accordion persistence stay in the owning pages.
- Navigation order and IDs remain stable. The compact Select and desktop navigation must call the same guarded `onTabChange`; do not set the active tab directly from compact navigation.
- Below 760px, show the compact category selector. Form rows use available content width (560px) rather than viewport width. Complex tables and editors own horizontal scrolling.
- Mantine Portal content receives `settings-scope` through theme classNames. Select/MultiSelect/Autocomplete replace Combobox's staticSelector, so their dropdown classes must be registered individually. Test real rendered components, not only the theme object.
- Radix dialog surfaces owned by settings carry `settings-scope settings-radix-dialog`. `DialogPresentationProvider` passes the optional scope and translated close label through React context, including `useAppConfirm` dialogs whose DOM is portaled outside settings. Shared dialogs outside the provider keep their defaults. Do not move Portals into a clipping/transforming ancestor. Preserve focus, Escape ownership and z-index.
- Page content is left-aligned beside the navigation and fills the pane fluidly (no centered `max-width` cap), using responsive horizontal padding (`clamp(24px, 3vw, 40px)`) on desktop and full width below `760px`. Layout follows Linear / Raycast minimal grouped surfaces: `--settings-nav-bg` sits quietly beside `--settings-canvas`, groups use `--settings-group-bg` with low-noise `--settings-card-border` hairlines, subtle elevation (`--settings-card-shadow`), and `10px` radius; dark themes lift groups above the canvas instead of darkening them. Multi-column choice/toggle grids inside settings use `auto-fill` CSS grids and `@container settings-page` queries instead of `SimpleGrid` `sm` container breakpoints so columns expand cleanly in fullscreen and collapse gracefully in compact windows.
- Selected and keyboard-focus states are separate. Use theme-derived shallow fills, single borders and a visible focus ring. Preserve error, disabled and semantic status colors; normal groups have no elevation.
- Focus traversal must exclude controls hidden by an ancestor. A child's computed `display` alone cannot establish visibility: check layout rectangles and visibility on entry and each Tab event. Keep the shell fallback when no controls are visible.
- Keep settings opaque when workspace backgrounds are active. Use inherited system/user fonts, 400/500/600 weights and font-size tokens; no remote font requirement.
- Sponsors configuration shared with the project sidebar lives in the narrow `features/settings/api/sponsors` module, without UI/state imports.
- Settings icon style is a user preference (`settingsIconStyle`, default `refined`). `refined` renders hand-drawn 24-grid SVG: category tiles (`NavTile`) use Raycast-style low-saturation translucent surfaces, hairline borders, and theme-adaptive `currentColor` glyphs driven by `--nav-tile-color` (exempt from `--primary` selected-state recoloring), while in-page structure icons go through `SettingsGlyph` with a lucide fallback. `classic` keeps the original lucide icons at 17px/1.65 stroke. Do not hand-replace action icons (save/refresh/trash/copy) or brand icons.

## Validation

Run `node --test scripts/settingsDialog.test.mjs scripts/settingsFocus.test.mjs scripts/settingsPresentation.test.mjs scripts/extensionsSettingsLayout.test.mjs scripts/extensionsMcpSaving.test.mjs scripts/nativeProviderCatalogSelection.test.mjs scripts/defaultThemeSettings.test.mjs scripts/workspaceBackgroundLayout.test.mjs`, frontend build, and strict architecture checks.

Per quality-guidelines.md, agents do not start application services or the desktop app for visual verification. Human checks cover light/dark and zh-CN/en-US, 1200×800/900×600/350×600, UI font 13/18px, keyboard focus, nested menus/dialogs, dirty-leave confirmation and workspace images. Static rendering is not a substitute for desktop visual acceptance.

## Homepage icon scope

- `shared/ui/homeIcons.tsx` owns opt-in homepage function glyphs and reads the existing `settingsIconStyle` preference. Do not globally replace `shared/ui/icons` exports or import private settings UI from other features.
- Refined glyphs use the Apple system palette: identity/tool icons carry a fixed `color`, while warning/check/sync/stop/filter/link glyphs keep `currentColor` so status styling still works. Caller-provided `style.color` overrides the palette.
- Project folder glyphs derive their gradient from `var(--node-accent, fallback)` so per-project accent colors survive the switch; the terminal glyph keeps the fixed dark gradient from the design. Model/vendor/CLI/Shell identities and custom project marks remain outside the switch.
- `shared/ui/CliToolIcon.tsx` frames every CLI brand logo in the same 18/24 safe area as the refined glyphs. Do not compensate icon sizes at call sites (`NodeAppearanceIcon` renders every branch at the requested `size`). Kimi uses the mono mark so the white-backed color variant does not disappear in light theme.
- `NodeAppearanceIcon.homeStyle` only opts homepage fallback folder/terminal shapes in; history and stats defaults remain unchanged.
- Preserve classic SVG props unchanged. Refined glyphs retain size, transforms, aria overrides and refs.
- Toolbar triggers and drag overlays share the same icon components. Nested panel contents retain their existing icons.
- The terminal action rail (incl. template and background-task triggers) uses `shared/ui/terminalActionIcons.tsx`, not homeIcons: one hierarchical construction (1.7 stroke outline + 18% `currentColor` wash), no fixed colors, solid blobs, sheens or knockouts, so `--terminal-action-color` tones and disabled opacity apply uniformly.
