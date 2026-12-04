import { useEffect, useState } from "react";
import type { Language } from "./i18n";

export type ViewMode = "chat" | "terminal";
export type TerminalSizeMode = "auto" | "web" | "desktop";
export type UiFontPreset = "system" | "sans" | "serif" | "mono";
export type MonoFontPreset = "system" | "tap" | "cascadia" | "jetbrains" | "fira";
export const UI_FONT_PRESETS: readonly UiFontPreset[] = ["system", "sans", "serif", "mono"];
export const MONO_FONT_PRESETS: readonly MonoFontPreset[] = ["system", "tap", "cascadia", "jetbrains", "fira"];
export type Preferences = {
  theme: "light" | "dark" | "system";
  language: Language;
  /** Terminal font size; undefined follows the device default. */
  fontSize?: number;
  /** Conversation text size; undefined follows the device default. */
  chatSize?: number;
  /** Last chosen session view; undefined follows the device default. */
  view?: ViewMode;
  /** Show the native key strip in terminal view; undefined follows the device default. */
  keys?: boolean;
  /** Desktop sidebar visibility; undefined defaults to open. */
  sidebarOpen?: boolean;
  /** Terminal grid size ownership mode; undefined defaults to auto on desktop, desktop on touch. */
  terminalSize?: TerminalSizeMode;
  /** Desktop terminal view bottom composer visibility; undefined defaults to compact bar. */
  terminalComposerOpen?: boolean;
  /** UI/conversation font preset; undefined defaults to system. */
  uiFont?: UiFontPreset;
  /** Terminal/code monospace font preset; undefined defaults to system. */
  monoFont?: MonoFontPreset;
  /** Show the agent mascot above the chat composer; undefined defaults to true. */
  mascot?: boolean;
  /** Desktop conversation column width in px; undefined defaults to 840. */
  chatWidth?: number;
};

const KEY = "cli-manager.tap.preferences";
export const PHONE_QUERY = "(max-width: 767px), (pointer: coarse) and (max-height: 500px)";
export const TERMINAL_SIZES = { min: 9, max: 22 } as const;
export const CHAT_SIZES = { min: 12, max: 22 } as const;
export const CHAT_WIDTHS = { min: 600, max: 1440, default: 840 } as const;

const DESKTOP_TERMINAL_MONO =
  "ui-monospace, 'SF Mono', SFMono-Regular, Menlo, Monaco, 'Cascadia Mono', Consolas, 'Liberation Mono', 'Noto Sans Mono CJK SC', monospace";
const PHONE_TERMINAL_MONO = "'Tap Mono', 'Noto Sans Mono CJK SC', monospace";

const isUiFontPreset = (value: unknown): value is UiFontPreset =>
  typeof value === "string" && (UI_FONT_PRESETS as readonly string[]).includes(value);
const isMonoFontPreset = (value: unknown): value is MonoFontPreset =>
  typeof value === "string" && (MONO_FONT_PRESETS as readonly string[]).includes(value);

/** Map a user monospace font preset to an xterm-ready fontFamily stack. */
export function resolveTerminalFontFamily(preset: MonoFontPreset, coarse: boolean): string {
  switch (preset) {
    case "tap":
      return "'Tap Mono', 'Noto Sans Mono CJK SC', ui-monospace, 'SF Mono', SFMono-Regular, Menlo, Consolas, monospace";
    case "cascadia":
      return "'Cascadia Mono', 'Cascadia Code', ui-monospace, 'SF Mono', SFMono-Regular, Menlo, Consolas, 'Noto Sans Mono CJK SC', monospace";
    case "jetbrains":
      return "'JetBrains Mono', ui-monospace, 'SF Mono', SFMono-Regular, Menlo, Consolas, 'Noto Sans Mono CJK SC', monospace";
    case "fira":
      return "'Fira Code', 'Fira Mono', ui-monospace, 'SF Mono', SFMono-Regular, Menlo, Consolas, 'Noto Sans Mono CJK SC', monospace";
    default:
      return coarse ? PHONE_TERMINAL_MONO : DESKTOP_TERMINAL_MONO;
  }
}

const touch = () => matchMedia("(pointer: coarse)").matches;
const clamp = (value: unknown, range: { min: number; max: number }) =>
  typeof value === "number" && Number.isFinite(value) ? Math.min(range.max, Math.max(range.min, Math.round(value))) : undefined;

/** Device defaults stay implicit so a phone and a desktop can share one stored preference. */
export function resolved(prefs: Preferences) {
  const coarse = touch();
  return {
    fontSize: prefs.fontSize ?? (coarse ? 12 : 13),
    chatSize: prefs.chatSize ?? (coarse ? 14 : 15),
    view: prefs.view ?? (coarse ? "chat" : "terminal") as ViewMode,
    keys: prefs.keys ?? coarse,
    sidebarOpen: prefs.sidebarOpen ?? true,
    terminalSize: prefs.terminalSize ?? (coarse ? "desktop" : "auto") as TerminalSizeMode,
    terminalComposerOpen: prefs.terminalComposerOpen ?? false,
    uiFont: isUiFontPreset(prefs.uiFont) ? prefs.uiFont : "system",
    monoFont: isMonoFontPreset(prefs.monoFont) ? prefs.monoFont : "system",
    mascot: prefs.mascot ?? true,
    chatWidth: prefs.chatWidth ?? CHAT_WIDTHS.default,
  };
}

/** Invalid/blocked storage must never keep the workspace from opening. */
export function usePreferences() {
  const [prefs, setPrefs] = useState<Preferences>(() => {
    let saved: Partial<Preferences> = {};
    try { saved = JSON.parse(localStorage.getItem(KEY) ?? "{}") ?? {}; } catch { /* Optional persistence. */ }
    return {
      theme: saved.theme === "light" || saved.theme === "dark" ? saved.theme : "system",
      language: saved.language === "en-US" ? "en-US" : "zh-CN",
      fontSize: clamp(saved.fontSize, TERMINAL_SIZES),
      chatSize: clamp(saved.chatSize, CHAT_SIZES),
      view: saved.view === "chat" || saved.view === "terminal" ? saved.view : undefined,
      keys: typeof saved.keys === "boolean" ? saved.keys : undefined,
      sidebarOpen: typeof saved.sidebarOpen === "boolean" ? saved.sidebarOpen : undefined,
      terminalSize: saved.terminalSize === "auto" || saved.terminalSize === "web" || saved.terminalSize === "desktop"
        ? saved.terminalSize : undefined,
      terminalComposerOpen: typeof saved.terminalComposerOpen === "boolean" ? saved.terminalComposerOpen : undefined,
      uiFont: isUiFontPreset(saved.uiFont) ? saved.uiFont : undefined,
      monoFont: isMonoFontPreset(saved.monoFont) ? saved.monoFont : undefined,
      mascot: typeof saved.mascot === "boolean" ? saved.mascot : undefined,
      chatWidth: clamp(saved.chatWidth, CHAT_WIDTHS),
    };
  });
  const [phone, setPhone] = useState(() => matchMedia(PHONE_QUERY).matches);
  useEffect(() => {
    const media = matchMedia(PHONE_QUERY);
    const change = () => setPhone(media.matches);
    media.addEventListener("change", change);
    return () => media.removeEventListener("change", change);
  }, []);
  useEffect(() => {
    try { localStorage.setItem(KEY, JSON.stringify(prefs)); } catch { /* Optional persistence. */ }
    const media = matchMedia("(prefers-color-scheme: dark)");
    const apply = () => {
      const dark = prefs.theme === "dark" || (prefs.theme === "system" && media.matches);
      const root = document.documentElement;
      if (root.dataset.theme !== (dark ? "dark" : "light")) root.dataset.theme = dark ? "dark" : "light";
      root.lang = prefs.language;
      const nextUiFont = isUiFontPreset(prefs.uiFont) ? prefs.uiFont : "system";
      const nextMonoFont = isMonoFontPreset(prefs.monoFont) ? prefs.monoFont : "system";
      if (root.dataset.uiFont !== nextUiFont) root.dataset.uiFont = nextUiFont;
      if (root.dataset.monoFont !== nextMonoFont) root.dataset.monoFont = nextMonoFont;
      // Browsers color their bars from these hints; keep both aligned with the chosen theme.
      for (const meta of document.querySelectorAll<HTMLMetaElement>('meta[name="theme-color"]')) {
        meta.content = dark ? "#121110" : "#ffffff";
      }
    };
    apply();
    media.addEventListener("change", apply);
    return () => media.removeEventListener("change", apply);
  }, [prefs]);
  return { prefs, setPrefs, phone };
}
