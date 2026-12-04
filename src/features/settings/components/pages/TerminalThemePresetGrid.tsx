import { Check } from "lucide-react";
import { Box, Group, Stack, Text, UnstyledButton } from "@mantine/core";
import type { TerminalThemeGroupId, TerminalThemePreset } from "../../../../shared/lib/terminalThemes";
import { pickByLanguage, useI18n } from "../../../../shared/i18n/index";

export const SWATCH_KEYS = ["background", "foreground", "red", "green", "blue", "cyan"] as const;

export const TERMINAL_THEME_GROUP_LABEL_KEYS: Record<TerminalThemeGroupId, {
  label: Parameters<ReturnType<typeof useI18n>["t"]>[0];
  description: Parameters<ReturnType<typeof useI18n>["t"]>[0];
}> = {
  cool: {
    label: "settings.terminalTheme.group.cool.label",
    description: "settings.terminalTheme.group.cool.description",
  },
  warm: {
    label: "settings.terminalTheme.group.warm.label",
    description: "settings.terminalTheme.group.warm.description",
  },
  nature: {
    label: "settings.terminalTheme.group.nature.label",
    description: "settings.terminalTheme.group.nature.description",
  },
  "pink-purple": {
    label: "settings.terminalTheme.group.pinkPurple.label",
    description: "settings.terminalTheme.group.pinkPurple.description",
  },
  "high-contrast": {
    label: "settings.terminalTheme.group.highContrast.label",
    description: "settings.terminalTheme.group.highContrast.description",
  },
  "light-office": {
    label: "settings.terminalTheme.group.lightOffice.label",
    description: "settings.terminalTheme.group.lightOffice.description",
  },
};

export interface TerminalThemePresetGridGroup {
  id: TerminalThemeGroupId;
  presets: TerminalThemePreset[];
}

interface TerminalThemePresetGridProps {
  groups: TerminalThemePresetGridGroup[];
  isSelected: (preset: TerminalThemePreset) => boolean;
  onSelect: (preset: TerminalThemePreset) => void;
}

/**
 * Shared preset picker for every terminal theme library surface (terminal theme and
 * preview theme). Filtering, search, and mode special cases stay with the host section;
 * this component only renders groups, cards, and the selected state.
 */
export function TerminalThemePresetGrid({ groups, isSelected, onSelect }: TerminalThemePresetGridProps) {
  const { language, t } = useI18n();
  const text = (zh: string, en: string) => pickByLanguage(language, zh, en);

  return (
    <Stack gap="md">
      {groups.map((group) => (
        <section key={group.id}>
          <Group mb="xs" gap="xs" align="baseline">
            <Text size="xs" fw={600} c="var(--on-surface)">
              {t(TERMINAL_THEME_GROUP_LABEL_KEYS[group.id].label)}
            </Text>
            <Text size="xs" c="var(--text-muted)">
              {t(TERMINAL_THEME_GROUP_LABEL_KEYS[group.id].description)}
            </Text>
          </Group>
          <div className="settings-palette-grid settings-terminal-palette-grid">
            {group.presets.map((preset) => {
              const active = isSelected(preset);
              const bg = preset.theme.background ?? "var(--surface-container-lowest)";
              const fg = preset.theme.foreground ?? "var(--on-surface)";
              const promptGreen = preset.theme.green ?? "var(--success)";
              const branchCyan = preset.theme.cyan ?? preset.theme.blue ?? fg;
              return (
                <UnstyledButton
                  key={preset.id}
                  onClick={() => onSelect(preset)}
                  className="settings-choice settings-palette-card"
                  data-selected={active ? "true" : "false"}
                  aria-pressed={active}
                  w="100%"
                >
                  <div
                    className="settings-terminal-mini-preview"
                    style={{ backgroundColor: bg, color: fg }}
                    aria-hidden="true"
                  >
                    <span style={{ color: promptGreen }}>❯</span>
                    <span>cli</span>
                    <span style={{ color: branchCyan, opacity: 0.9 }}>main</span>
                  </div>
                  <Stack gap={8} style={{ minWidth: 0 }}>
                    <Group justify="space-between" align="flex-start" gap={8} wrap="nowrap">
                      <Stack gap={2} style={{ minWidth: 0 }}>
                        <Text
                          size="sm"
                          fw={600}
                          c="var(--on-surface)"
                          style={{ whiteSpace: "normal", overflowWrap: "anywhere", lineHeight: 1.25 }}
                        >
                          {preset.nameKey ? t(preset.nameKey) : preset.name}
                        </Text>
                        <Text
                          size="xs"
                          lh={1.45}
                          c="var(--settings-muted)"
                          style={{ whiteSpace: "normal", overflowWrap: "anywhere" }}
                        >
                          {preset.tone === "light" ? text("浅色", "Light") : text("深色", "Dark")}{preset.family ? ` · ${preset.family}` : ""}
                        </Text>
                      </Stack>
                      {active && (
                        <span className="settings-palette-check" role="img" aria-label={t("common.current")}>
                          <Check size={11} strokeWidth={2.5} aria-hidden="true" />
                        </span>
                      )}
                    </Group>
                    <Group gap={5}>
                      {SWATCH_KEYS.map((key) => (
                        <Box
                          key={key}
                          component="span"
                          w={15}
                          h={15}
                          className="rounded-[4px] border"
                          style={{
                            backgroundColor:
                              (preset.theme as Record<string, string | undefined>)[key] ??
                              "var(--surface-container-lowest)",
                            borderColor: active ? "color-mix(in srgb, var(--primary) 48%, var(--settings-line))" : "var(--settings-line)",
                            boxShadow: "none",
                          }}
                        />
                      ))}
                    </Group>
                  </Stack>
                </UnstyledButton>
              );
            })}
          </div>
        </section>
      ))}
      {groups.length === 0 && (
        <div className="settings-empty-box">
          <Text size="xs" c="var(--on-surface-variant)">
            {text("未找到匹配主题", "No matching themes")}
          </Text>
        </div>
      )}
    </Stack>
  );
}
