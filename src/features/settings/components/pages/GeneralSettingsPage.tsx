import { SettingsSection, SettingsRow } from "../SettingsPrimitives";
import { useEffect, useMemo, useState } from "react";
import {
  Box,
  Button,
  Group,
  NumberInput,
  SegmentedControl,
  Select,
  Slider,
  Stack,
  Switch,
  Text,
  TextInput,
  UnstyledButton,
} from "@mantine/core";
import { toast } from "sonner";
import { Check } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { debugConsoleWarn } from "../../../../shared/platform/debugConsole";
import {
  useSettingsStore,
  UI_FONT_SIZE_MAX,
  UI_FONT_SIZE_MIN,
  type DarkThemePalette,
  type LanguagePreference,
  type LightThemePalette,
  type ThemeMode,
} from "../../../../shared/preferences/settingsStore";
import { LANGUAGE_OPTIONS, useI18n, type TranslationKey } from "../../../../shared/i18n/index";
import {
  getContrastRatioFromHex,
  MIN_APPLY_CONTRAST_RATIO,
  MIN_READABLE_CONTRAST_RATIO,
} from "../../../../shared/lib/contrast";
import {
  listSystemFonts,
  mergeFontFamilyOptions,
  normalizeFontFamilyStack,
  type SystemFontFamily,
} from "../../../../shared/platform/systemFonts";
import { getOsPlatform } from "../../../../shared/platform/shell";
import { FontFamilySelect } from "../FontFamilySelect";
import { DataStorageSection } from "./DataStorageSection";
import { PerformanceSettingsSection } from "./PerformanceSettingsSection";

const LIGHT_PALETTE_OPTIONS: {
  value: LightThemePalette;
  labelKey: TranslationKey;
  descriptionKey: TranslationKey;
  swatches: [string, string, string];
}[] = [
  {
    value: "code-daylight",
    labelKey: "settings.palette.light.codeDaylight.label",
    descriptionKey: "settings.palette.light.codeDaylight.description",
    swatches: ["#f5f7fa", "#24292f", "#0969da"],
  },
  {
    value: "nord-snow",
    labelKey: "settings.palette.light.nordSnow.label",
    descriptionKey: "settings.palette.light.nordSnow.description",
    swatches: ["#eceff4", "#2e3440", "#356779"],
  },
  {
    value: "rose-dawn",
    labelKey: "settings.palette.light.roseDawn.label",
    descriptionKey: "settings.palette.light.roseDawn.description",
    swatches: ["#faf4ed", "#464261", "#96506b"],
  },
  {
    value: "warm-paper",
    labelKey: "settings.palette.light.warmPaper.label",
    descriptionKey: "settings.palette.light.warmPaper.description",
    swatches: ["#f8f4ec", "#2d261d", "#c46a2d"],
  },
  {
    value: "cream-green",
    labelKey: "settings.palette.light.creamGreen.label",
    descriptionKey: "settings.palette.light.creamGreen.description",
    swatches: ["#f6f7f1", "#1f2a20", "#3f7a4f"],
  },
  {
    value: "ink-red",
    labelKey: "settings.palette.light.inkRed.label",
    descriptionKey: "settings.palette.light.inkRed.description",
    swatches: ["#f7f7f5", "#1f1f1c", "#c43d2f"],
  },
  {
    value: "emerald-mist",
    labelKey: "settings.palette.light.emeraldMist.label",
    descriptionKey: "settings.palette.light.emeraldMist.description",
    swatches: ["#fbfdfc", "#18211d", "#039d74"],
  },
  {
    value: "saas-analytics-dashboard",
    labelKey: "settings.palette.light.saasAnalyticsDashboard.label",
    descriptionKey: "settings.palette.light.saasAnalyticsDashboard.description",
    swatches: ["#f8fbff", "#1e293b", "#3b82f6"],
  },
  {
    value: "apple-pure",
    labelKey: "settings.palette.light.applePure.label",
    descriptionKey: "settings.palette.light.applePure.description",
    swatches: ["#ffffff", "#1d1d1f", "#007aff"],
  },
  {
    value: "apple-mist",
    labelKey: "settings.palette.light.appleMist.label",
    descriptionKey: "settings.palette.light.appleMist.description",
    swatches: ["#fcfcfd", "#1c1f23", "#0a84ff"],
  },
  {
    value: "apple-warm",
    labelKey: "settings.palette.light.appleWarm.label",
    descriptionKey: "settings.palette.light.appleWarm.description",
    swatches: ["#fdfcf9", "#1f1d1a", "#ff9f0a"],
  },
  {
    value: "apple-mono",
    labelKey: "settings.palette.light.appleMono.label",
    descriptionKey: "settings.palette.light.appleMono.description",
    swatches: ["#ffffff", "#1d1d1f", "#3a3a3c"],
  },
];

const DARK_PALETTE_OPTIONS: {
  value: DarkThemePalette;
  labelKey: TranslationKey;
  descriptionKey: TranslationKey;
  swatches: [string, string, string];
}[] = [
  {
    value: "code-midnight",
    labelKey: "settings.palette.dark.codeMidnight.label",
    descriptionKey: "settings.palette.dark.codeMidnight.description",
    swatches: ["#1f1f1f", "#e3e3e3", "#75bfff"],
  },
  {
    value: "nord-frost",
    labelKey: "settings.palette.dark.nordFrost.label",
    descriptionKey: "settings.palette.dark.nordFrost.description",
    swatches: ["#2e3440", "#eceff4", "#88c0d0"],
  },
  {
    value: "rose-moon",
    labelKey: "settings.palette.dark.roseMoon.label",
    descriptionKey: "settings.palette.dark.roseMoon.description",
    swatches: ["#232136", "#e0def4", "#ebbcba"],
  },
  {
    value: "night-indigo",
    labelKey: "settings.palette.dark.nightIndigo.label",
    descriptionKey: "settings.palette.dark.nightIndigo.description",
    swatches: ["#1a1b26", "#c0caf5", "#7aa2f7"],
  },
  {
    value: "forest-night",
    labelKey: "settings.palette.dark.forestNight.label",
    descriptionKey: "settings.palette.dark.forestNight.description",
    swatches: ["#111714", "#d8e5dc", "#52a36e"],
  },
  {
    value: "graphite-red",
    labelKey: "settings.palette.dark.graphiteRed.label",
    descriptionKey: "settings.palette.dark.graphiteRed.description",
    swatches: ["#171616", "#e6dfdb", "#c95b4a"],
  },
  {
    value: "investment-platform",
    labelKey: "settings.palette.dark.investmentPlatform.label",
    descriptionKey: "settings.palette.dark.investmentPlatform.description",
    swatches: ["#0f172a", "#f8fafc", "#f59e0b"],
  },
  {
    value: "github-dark",
    labelKey: "settings.palette.dark.githubDark.label",
    descriptionKey: "settings.palette.dark.githubDark.description",
    swatches: ["#24292f", "#f0f3f6", "#58a6ff"],
  },
  {
    value: "catppuccin-mocha",
    labelKey: "settings.palette.dark.catppuccinMocha.label",
    descriptionKey: "settings.palette.dark.catppuccinMocha.description",
    swatches: ["#1e1e2e", "#cdd6f4", "#89b4fa"],
  },
  {
    value: "terminal-green",
    labelKey: "settings.palette.dark.terminalGreen.label",
    descriptionKey: "settings.palette.dark.terminalGreen.description",
    swatches: ["#0a0a0a", "#e2e2e2", "#3dd68c"],
  },
  {
    value: "dracula-purple",
    labelKey: "settings.palette.dark.draculaPurple.label",
    descriptionKey: "settings.palette.dark.draculaPurple.description",
    swatches: ["#282a36", "#f8f8f2", "#bd93f9"],
  },
  {
    value: "carbon-black",
    labelKey: "settings.palette.dark.carbonBlack.label",
    descriptionKey: "settings.palette.dark.carbonBlack.description",
    swatches: ["#161616", "#f2f4f8", "#78a9ff"],
  },
];

const HEX_COLOR_PATTERN = /^#[0-9a-fA-F]{6}$/;

function clampUiFontSize(value: number) {
  if (!Number.isFinite(value)) return UI_FONT_SIZE_MIN;
  return Math.min(UI_FONT_SIZE_MAX, Math.max(UI_FONT_SIZE_MIN, value));
}

const LIGHT_TEXT_COLORS: Record<LightThemePalette, string> = {
  "code-daylight": "#24292f",
  "nord-snow": "#2e3440",
  "rose-dawn": "#464261",
  "warm-paper": "#2e3336",
  "cream-green": "#25302a",
  "ink-red": "#1f1f1c",
  "emerald-mist": "#18211d",
  "saas-analytics-dashboard": "#1e293b",
  "apple-pure": "#1d1d1f",
  "apple-mist": "#1c1f23",
  "apple-warm": "#1f1d1a",
  "apple-mono": "#0f0f10",
};

const DARK_TEXT_COLORS: Record<DarkThemePalette, string> = {
  "code-midnight": "#e3e3e3",
  "nord-frost": "#eceff4",
  "rose-moon": "#e0def4",
  "night-indigo": "#c0caf5",
  "forest-night": "#d8e5dc",
  "graphite-red": "#e6dfdb",
  "investment-platform": "#f8fafc",
  "github-dark": "#f0f3f6",
  "catppuccin-mocha": "#cdd6f4",
  "terminal-green": "#e2e2e2",
  "dracula-purple": "#f8f8f2",
  "carbon-black": "#f2f4f8",
};

function getDefaultUiTextColor(
  resolvedTheme: "dark" | "light",
  lightPalette: LightThemePalette,
  darkPalette: DarkThemePalette
) {
  return resolvedTheme === "dark" ? DARK_TEXT_COLORS[darkPalette] : LIGHT_TEXT_COLORS[lightPalette];
}

// 与 App.css 各配色块的 --bg-primary 保持一致（同 LIGHT_TEXT_COLORS 的维护方式）。
// 用纯映射而非 getComputedStyle：data-theme/data-*-palette 由 App.tsx 的 effect 在
// render 之后才更新，render 期间读 computed style 会在切换主题/配色时拿到旧背景色。
const LIGHT_BG_COLORS: Record<LightThemePalette, string> = {
  "code-daylight": "#f5f7fa",
  "nord-snow": "#eceff4",
  "rose-dawn": "#faf4ed",
  "warm-paper": "#f9f9fb",
  "cream-green": "#f7faf7",
  "ink-red": "#f7f6f4",
  "emerald-mist": "#fbfdfc",
  "saas-analytics-dashboard": "#f8fafc",
  "apple-pure": "#ffffff",
  "apple-mist": "#fcfcfd",
  "apple-warm": "#fdfcf9",
  "apple-mono": "#ffffff",
};

const DARK_BG_COLORS: Record<DarkThemePalette, string> = {
  "code-midnight": "#1f1f1f",
  "nord-frost": "#2e3440",
  "rose-moon": "#232136",
  "night-indigo": "#1a1b26",
  "forest-night": "#111714",
  "graphite-red": "#171616",
  "investment-platform": "#0f172a",
  "github-dark": "#24292f",
  "catppuccin-mocha": "#1e1e2e",
  "terminal-green": "#0a0a0a",
  "dracula-purple": "#282a36",
  "carbon-black": "#161616",
};

function getDefaultUiBgColor(
  resolvedTheme: "dark" | "light",
  lightPalette: LightThemePalette,
  darkPalette: DarkThemePalette
) {
  return resolvedTheme === "dark" ? DARK_BG_COLORS[darkPalette] : LIGHT_BG_COLORS[lightPalette];
}

const UI_FONT_FALLBACK = "\"PingFang SC\", \"Microsoft YaHei\", sans-serif";

const UI_FONT_FAMILY_OPTIONS: { value: string; label: string; labelKey?: TranslationKey }[] = [
  {
    value:
      "\"Segoe UI Variable\", \"Segoe UI\", -apple-system, BlinkMacSystemFont, \"PingFang SC\", \"Microsoft YaHei\", sans-serif",
    label: "System Default (Segoe UI + CJK fallback)",
    labelKey: "settings.uiFont.systemDefault",
  },
  {
    value: "Inter, \"Segoe UI\", \"PingFang SC\", \"Microsoft YaHei\", sans-serif",
    label: "Inter",
  },
  {
    value: "\"HarmonyOS Sans\", \"PingFang SC\", \"Microsoft YaHei\", sans-serif",
    label: "HarmonyOS Sans",
  },
  {
    value: "\"PingFang SC\", \"Microsoft YaHei\", sans-serif",
    label: "苹方 PingFang SC",
    labelKey: "settings.uiFont.pingFang",
  },
  {
    value: "\"Microsoft YaHei\", \"PingFang SC\", sans-serif",
    label: "微软雅黑 Microsoft YaHei",
    labelKey: "settings.uiFont.microsoftYaHei",
  },
  {
    value: "\"Source Han Sans SC\", \"Noto Sans CJK SC\", \"PingFang SC\", \"Microsoft YaHei\", sans-serif",
    label: "思源黑体 / Source Han Sans",
    labelKey: "settings.uiFont.sourceHanSans",
  },
  {
    value: "system-ui, -apple-system, BlinkMacSystemFont, sans-serif",
    label: "纯系统 UI 字体",
    labelKey: "settings.uiFont.systemUi",
  },
  {
    value: "\"Cascadia Code\", \"PingFang SC\", \"Microsoft YaHei\", monospace",
    label: "Cascadia Code",
  },
  {
    value: "\"JetBrains Mono\", \"PingFang SC\", \"Microsoft YaHei\", monospace",
    label: "JetBrains Mono",
  },
  {
    value: "\"Fira Code\", \"PingFang SC\", \"Microsoft YaHei\", monospace",
    label: "Fira Code",
  },
  {
    value: "Consolas, \"PingFang SC\", \"Microsoft YaHei\", monospace",
    label: "Consolas",
  },
  {
    value: "\"Courier New\", \"PingFang SC\", \"Microsoft YaHei\", monospace",
    label: "Courier New",
  },
];

function PaletteCard({
  active,
  label,
  description,
  activeLabel,
  swatches,
  onClick,
}: {
  active: boolean;
  label: string;
  description: string;
  activeLabel: string;
  swatches: [string, string, string];
  onClick: () => void;
}) {
  const [surface, ink, accent] = swatches;
  return (
    <UnstyledButton
      type="button"
      onClick={onClick}
      className="settings-choice settings-palette-card"
      data-selected={active ? "true" : "false"}
      aria-pressed={active}
      w="100%"
    >
      <Box className="settings-palette-preview" style={{ backgroundColor: surface }} aria-hidden="true">
        <Box
          className="settings-palette-preview-nav"
          style={{ backgroundColor: `color-mix(in srgb, ${ink} 5%, ${surface})` }}
        >
          <Box className="settings-palette-preview-line" style={{ width: "78%", backgroundColor: accent, opacity: 0.9 }} />
          <Box className="settings-palette-preview-line" style={{ width: "62%", backgroundColor: ink, opacity: 0.24 }} />
          <Box className="settings-palette-preview-line" style={{ width: "70%", backgroundColor: ink, opacity: 0.18 }} />
        </Box>
        <Box className="settings-palette-preview-main">
          <Stack gap={4}>
            <Box className="settings-palette-preview-line" style={{ width: "58%", backgroundColor: ink, opacity: 0.72 }} />
            <Box className="settings-palette-preview-line" style={{ width: "82%", backgroundColor: ink, opacity: 0.28 }} />
          </Stack>
          <Box className="settings-palette-preview-accent" style={{ backgroundColor: accent }} />
        </Box>
      </Box>
      <Group justify="space-between" align="flex-start" gap={6} wrap="nowrap">
        <Stack gap={2} style={{ minWidth: 0, flex: 1 }}>
          <Text
            size="sm"
            fw={600}
            c="var(--on-surface)"
            style={{ whiteSpace: "normal", overflowWrap: "anywhere", lineHeight: 1.3 }}
          >
            {label}
          </Text>
          <Text
            size="xs"
            lh={1.45}
            lineClamp={2}
            c="var(--settings-muted)"
            style={{ whiteSpace: "normal", overflowWrap: "anywhere" }}
          >
            {description}
          </Text>
        </Stack>
        {active && (
          <span className="settings-palette-check" role="img" aria-label={activeLabel}>
            <Check size={11} strokeWidth={2.5} aria-hidden="true" />
          </span>
        )}
      </Group>
    </UnstyledButton>
  );
}

export function GeneralSettingsPage() {
  const { t } = useI18n();
  const language = useSettingsStore((s) => s.language);
  const theme = useSettingsStore((s) => s.theme);
  const resolvedTheme = useSettingsStore((s) => s.resolvedTheme);
  const lightThemePalette = useSettingsStore((s) => s.lightThemePalette);
  const darkThemePalette = useSettingsStore((s) => s.darkThemePalette);
  const uiFontFamily = useSettingsStore((s) => s.uiFontFamily);
  const settingsIconStyle = useSettingsStore((s) => s.settingsIconStyle);
  const uiFontSize = useSettingsStore((s) => s.uiFontSize);
  const uiTextColor = useSettingsStore((s) => s.uiTextColor);
  const windowsExplorerContextMenuEnabled = useSettingsStore((s) => s.windowsExplorerContextMenuEnabled);
  const sidebarToolbarVisibility = useSettingsStore((s) => s.sidebarToolbarVisibility);
  const setTheme = useSettingsStore((s) => s.setTheme);
  const update = useSettingsStore((s) => s.update);
  const normalizedUiFontFamily = normalizeFontFamilyStack(uiFontFamily, UI_FONT_FALLBACK);
  const [uiFontSizeDraft, setUiFontSizeDraft] = useState(uiFontSize);
  const [uiTextColorDraft, setUiTextColorDraft] = useState(uiTextColor);
  const [systemFonts, setSystemFonts] = useState<SystemFontFamily[]>([]);
  const [systemFontsLoading, setSystemFontsLoading] = useState(false);
  const [systemFontsError, setSystemFontsError] = useState<string | null>(null);
  const [isWindows, setIsWindows] = useState<boolean | null>(null);
  const themeOptions = useMemo<{ value: ThemeMode; label: string }[]>(
    () => [
      { value: "light", label: t("settings.options.theme.light") },
      { value: "dark", label: t("settings.options.theme.dark") },
      { value: "system", label: t("settings.options.theme.system") },
    ],
    [t]
  );
  useEffect(() => {
    let cancelled = false;
    setSystemFontsLoading(true);
    setSystemFontsError(null);

    void listSystemFonts()
      .then((fonts) => {
        if (!cancelled) setSystemFonts(fonts);
      })
      .catch((err) => {
        debugConsoleWarn("Failed to list system fonts:", err);
        if (!cancelled) setSystemFontsError(t("settings.general.uiFontError"));
      })
      .finally(() => {
        if (!cancelled) setSystemFontsLoading(false);
      });

    return () => {
      cancelled = true;
    };
  }, [t]);

  useEffect(() => {
    let cancelled = false;
    void getOsPlatform().then((platform) => {
      if (!cancelled) setIsWindows(platform === "windows");
    });
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    setUiFontSizeDraft(uiFontSize);
  }, [uiFontSize]);

  useEffect(() => {
    setUiTextColorDraft(uiTextColor);
  }, [uiTextColor]);

  const defaultUiTextColor = getDefaultUiTextColor(resolvedTheme, lightThemePalette, darkThemePalette);
  const normalizedUiTextColorDraft = uiTextColorDraft.trim();
  const uiTextColorDraftInvalid = normalizedUiTextColorDraft !== "" && !HEX_COLOR_PATTERN.test(normalizedUiTextColorDraft);
  const colorPickerValue = HEX_COLOR_PATTERN.test(normalizedUiTextColorDraft) ? normalizedUiTextColorDraft : defaultUiTextColor;
  const commitUiTextColor = (value = uiTextColorDraft) => {
    const next = value.trim();
    if (next !== "" && !HEX_COLOR_PATTERN.test(next)) return;
    if (next !== uiTextColor) {
      void update("uiTextColor", next);
    }
  };
  const commitUiFontSize = (value = uiFontSizeDraft) => {
    const next = clampUiFontSize(value);
    setUiFontSizeDraft(next);
    if (next !== uiFontSize) {
      void update("uiFontSize", next);
    }
  };
  // 对已提交的自定义颜色按当前配色的 --bg-primary（纯映射）计算对比度，
  // 给出可见反馈（消除“静默未应用”）；计算量极小，无需 memo。
  const uiBackgroundColor = getDefaultUiBgColor(resolvedTheme, lightThemePalette, darkThemePalette);
  const uiTextColorContrastRatio = uiTextColor ? getContrastRatioFromHex(uiTextColor, uiBackgroundColor) : null;
  let uiTextColorHint = t("settings.general.uiTextColorDefaultHint");
  let uiTextColorHintColor = "var(--text-muted)";
  if (uiTextColorDraftInvalid) {
    uiTextColorHint = t("settings.general.uiTextColorInvalid");
    uiTextColorHintColor = "var(--danger)";
  } else if (uiTextColorContrastRatio !== null && uiTextColorContrastRatio < MIN_APPLY_CONTRAST_RATIO) {
    uiTextColorHint = t("settings.general.uiTextColorTooClose");
    uiTextColorHintColor = "var(--danger)";
  } else if (uiTextColorContrastRatio !== null && uiTextColorContrastRatio < MIN_READABLE_CONTRAST_RATIO) {
    uiTextColorHint = t("settings.general.uiTextColorLowContrast");
    uiTextColorHintColor = "var(--warning)";
  }
  const uiFontFamilyOptions = useMemo(
    () =>
      mergeFontFamilyOptions(
        normalizedUiFontFamily,
        UI_FONT_FAMILY_OPTIONS.map((option) => ({
          value: option.value,
          label: option.labelKey ? t(option.labelKey) : option.label,
        })),
        systemFonts,
        UI_FONT_FALLBACK
      ),
    [systemFonts, t, normalizedUiFontFamily]
  );
  const showLightPalettes = theme === "light" || theme === "system";
  const showDarkPalettes = theme === "dark" || theme === "system";
  return (
    <Stack gap="md">
      <SettingsSection title={t("settings.general.appearance")}>
        <Stack gap="md">
            <SettingsRow title={t("settings.general.language")} description={t("settings.general.languageDescription")}>
            <Select<LanguagePreference>
              value={language}
              onChange={(value) => {
                if (value) void update("language", value);
              }}
              data={LANGUAGE_OPTIONS}
              allowDeselect={false}
              size="xs"
              aria-label={t("settings.general.language")}
            />
            </SettingsRow>

            <SettingsRow title={t("settings.general.theme")}>
              <SegmentedControl<ThemeMode>
                value={theme}
                onChange={(value) => void setTheme(value)}
                data={themeOptions}
                color="cliPrimary"
                aria-label={t("settings.general.theme")}
              />
            </SettingsRow>

            <SettingsRow
              title={t("settings.general.settingsIcons")}
              description={t("settings.general.settingsIconsDescription")}
            >
              <Switch
                color="cliPrimary"
                checked={settingsIconStyle === "refined"}
                onChange={(event) => {
                  void update("settingsIconStyle", event.currentTarget.checked ? "refined" : "classic");
                }}
                aria-label={t(
                  settingsIconStyle === "refined"
                    ? "settings.general.disableSettingsIcons"
                    : "settings.general.enableSettingsIcons"
                )}
              />
            </SettingsRow>

            {showLightPalettes && (
              <Stack gap="xs">
                <Text size="xs" c="var(--on-surface-variant)">
                  {t("settings.general.lightTheme")}
                </Text>
                <div className="settings-palette-grid">
                  {LIGHT_PALETTE_OPTIONS.map((option) => (
                    <PaletteCard
                      key={option.value}
                      active={lightThemePalette === option.value}
                      label={t(option.labelKey)}
                      description={t(option.descriptionKey)}
                      activeLabel={t("common.current")}
                      swatches={option.swatches}
                      onClick={() => void update("lightThemePalette", option.value)}
                    />
                  ))}
                </div>
              </Stack>
            )}

            {showDarkPalettes && (
              <Stack gap="xs">
                <Text size="xs" c="var(--on-surface-variant)">
                  {t("settings.general.darkTheme")}
                </Text>
                <div className="settings-palette-grid">
                  {DARK_PALETTE_OPTIONS.map((option) => (
                    <PaletteCard
                      key={option.value}
                      active={darkThemePalette === option.value}
                      label={t(option.labelKey)}
                      description={t(option.descriptionKey)}
                      activeLabel={t("common.current")}
                      swatches={option.swatches}
                      onClick={() => void update("darkThemePalette", option.value)}
                    />
                  ))}
                </div>
              </Stack>
            )}

            <SettingsRow
              title={t("settings.general.uiFont")}
              description={systemFontsError ?? t("settings.general.uiFontDescription", { count: systemFonts.length })}
            >
            <FontFamilySelect
              value={normalizedUiFontFamily}
              onChange={(value) => {
                if (value) void update("uiFontFamily", normalizeFontFamilyStack(value, UI_FONT_FALLBACK));
              }}
              data={uiFontFamilyOptions}
              maxDropdownHeight={320}
              nothingFoundMessage={systemFontsLoading ? t("settings.general.uiFontLoading") : t("settings.general.uiFontEmpty")}
              size="xs"
              aria-label={t("settings.general.uiFont")}
            />
            </SettingsRow>

            <SettingsRow
              title={t("settings.general.uiFontSize")}
              description={t("settings.general.uiFontSizeDescription")}
            >
              <Group gap="sm" align="center" wrap="nowrap">
                <Slider
                  min={UI_FONT_SIZE_MIN}
                  max={UI_FONT_SIZE_MAX}
                  step={1}
                  value={uiFontSizeDraft}
                  onChange={setUiFontSizeDraft}
                  onChangeEnd={(value) => commitUiFontSize(value)}
                  color="cliPrimary"
                  style={{ width: 168, maxWidth: "100%" }}
                  aria-label={t("settings.general.uiFontSizeSlider")}
                />
                <NumberInput
                  min={UI_FONT_SIZE_MIN}
                  max={UI_FONT_SIZE_MAX}
                  value={uiFontSizeDraft}
                  onChange={(value) => setUiFontSizeDraft(typeof value === "number" ? value : Number(value))}
                  onBlur={() => commitUiFontSize()}
                  onKeyDown={(event) => {
                    if (event.key === "Enter") commitUiFontSize();
                  }}
                  size="xs"
                  w={68}
                  aria-label={t("settings.general.uiFontSizeValue")}
                />
              </Group>
            </SettingsRow>

            <SettingsRow
              title={t("settings.general.uiTextColor")}
              description={
                <Stack gap={2}>
                  <span>
                    {uiTextColor
                      ? t("settings.general.currentCustomColor", { color: uiTextColor })
                      : t("settings.general.currentThemeColor", { color: defaultUiTextColor })}
                  </span>
                  <Text size="xs" c={uiTextColorHintColor}>
                    {uiTextColorHint}
                  </Text>
                </Stack>
              }
            >
              <Group gap="xs" align="center" wrap="nowrap">
                <label className="settings-color-swatch-input" title={t("settings.general.uiTextColorPicker")}>
                  <input
                    type="color"
                    value={colorPickerValue}
                    onChange={(event) => {
                      // 原生取色器产出的总是合法 #rrggbb，onChange 直接提交实现实时生效；
                      // onBlur 保留作兜底（如浏览器实现差异导致 change 未触发）。
                      const value = event.currentTarget.value;
                      setUiTextColorDraft(value);
                      commitUiTextColor(value);
                    }}
                    onBlur={() => commitUiTextColor()}
                    aria-label={t("settings.general.uiTextColorPicker")}
                  />
                </label>
                <TextInput
                  value={uiTextColorDraft}
                  onChange={(event) => {
                    setUiTextColorDraft(event.currentTarget.value.trim());
                  }}
                  onBlur={() => commitUiTextColor()}
                  onKeyDown={(event) => {
                    if (event.key === "Enter") {
                      commitUiTextColor();
                    }
                  }}
                  placeholder={defaultUiTextColor}
                  size="xs"
                  w={104}
                  aria-label={t("settings.general.uiTextColorHex")}
                  aria-invalid={uiTextColorDraftInvalid}
                  styles={{ input: { fontFamily: "var(--font-ui-mono)", fontSize: 12 } }}
                />
                {uiTextColor && (
                  <Button
                    type="button"
                    size="xs"
                    variant="default"
                    onClick={() => {
                      setUiTextColorDraft("");
                      void update("uiTextColor", "");
                    }}
                    className="shrink-0"
                  >
                    {t("settings.general.restoreThemeColor")}
                  </Button>
                )}
              </Group>
            </SettingsRow>
        </Stack>
      </SettingsSection>

      {isWindows && (
        <SettingsSection title={t("settings.general.windowsIntegration")}>
          <Stack gap="sm">
            <SettingsRow
              title={t("settings.general.explorerContextMenu")}
              description={t("settings.general.explorerContextMenuDescription")}
            >
              <Switch
                  color="cliPrimary"
                  checked={windowsExplorerContextMenuEnabled}
                  onChange={(event) => {
                    const enabled = event.currentTarget.checked;
                    void invoke("set_windows_explorer_context_menu", { enabled })
                      .then(() => update("windowsExplorerContextMenuEnabled", enabled))
                      .catch((error) => {
                        toast.error(t("settings.general.explorerContextMenuUpdateFailed"), {
                          description: String(error),
                        });
                      });
                  }}
                  aria-label={t(
                    windowsExplorerContextMenuEnabled
                      ? "settings.general.disableExplorerContextMenu"
                      : "settings.general.enableExplorerContextMenu"
                  )}
                />
            </SettingsRow>
          </Stack>
        </SettingsSection>
      )}

      <SettingsSection title={t("settings.general.usageAnalysis")}>
        <Stack gap="sm">
            <SettingsRow
              title={t("settings.general.showStatsButton")}
              description={t("settings.general.showStatsButtonDescription")}
            >
              <Switch
                  color="cliPrimary"
                  checked={sidebarToolbarVisibility.stats}
                  onChange={(event) => void update("sidebarToolbarVisibility", {
                    ...sidebarToolbarVisibility,
                    stats: event.currentTarget.checked,
                  })}
                  aria-label={
                    sidebarToolbarVisibility.stats
                      ? t("settings.general.hideStatsButton")
                      : t("settings.general.showStatsButtonAria")
                  }
                />
            </SettingsRow>
        </Stack>
      </SettingsSection>

      <PerformanceSettingsSection />
      <DataStorageSection />

    </Stack>
  );
}
