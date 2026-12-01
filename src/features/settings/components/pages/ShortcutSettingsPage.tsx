import { SettingsRow, SettingsSection } from "../SettingsPrimitives";
import { useCallback, useEffect, useMemo, useState } from "react";
import { Badge, Box, Button, Group, Kbd, SegmentedControl, Stack, Switch, Text } from "@mantine/core";
import {
  DEFAULT_KEYBOARD_SHORTCUTS,
  useSettingsStore,
  type ShortcutAction,
  type KeyboardShortcutMap,
  type TabSwitchShortcutModifier,
  type TerminalNewlineShortcut,
} from "../../../../shared/preferences/settingsStore";
import { eventToCombo } from "../../../workspace/api/useKeyboardShortcuts";
import { useI18n, type TranslationKey } from "../../../../shared/i18n/index";

const SHORTCUT_LABELS: Record<ShortcutAction, TranslationKey> = {
  newTerminal: "settings.shortcuts.action.newTerminal",
  closeTerminal: "settings.shortcuts.action.closeTerminal",
  nextTab: "settings.shortcuts.action.nextTab",
  prevTab: "settings.shortcuts.action.prevTab",
  commandPalette: "settings.shortcuts.action.commandPalette",
  sessionHistory: "settings.shortcuts.action.sessionHistory",
  copyAi: "settings.shortcuts.action.copyAi",
  copyTerminalSelection: "settings.shortcuts.action.copyTerminalSelection",
  scrollToTop: "terminal.scrollToTop",
  scrollToBottom: "terminal.scrollToBottom",
  pageUp: "settings.shortcuts.action.pageUp",
  pageDown: "settings.shortcuts.action.pageDown",
  toggleSidebar: "settings.shortcuts.action.toggleSidebar",
  toggleTerminalFullscreen: "settings.shortcuts.action.toggleTerminalFullscreen",
};

const TERMINAL_NEWLINE_OPTIONS: { value: TerminalNewlineShortcut; label: string }[] = [
  { value: "Shift+Enter", label: "Shift + Enter" },
  { value: "Ctrl+Enter", label: "Ctrl + Enter" },
  { value: "Alt+Enter", label: "Alt + Enter" },
];

const TAB_SWITCH_OPTIONS: { value: TabSwitchShortcutModifier; labelKey: TranslationKey }[] = [
  { value: "Alt", labelKey: "settings.shortcuts.tabModifier.alt" },
  { value: "Ctrl", labelKey: "settings.shortcuts.tabModifier.ctrl" },
  { value: "Shift", labelKey: "settings.shortcuts.tabModifier.shift" },
];

interface ShortcutSettingsPageProps {
  searchValue: string;
}

export function ShortcutSettingsPage({ searchValue }: ShortcutSettingsPageProps) {
  const { t } = useI18n();
  const shortcuts = useSettingsStore((s) => s.keyboardShortcuts);
  const terminalNewlineShortcut = useSettingsStore((s) => s.terminalNewlineShortcut);
  const osc52ClipboardEnabled = useSettingsStore((s) => s.osc52ClipboardEnabled);
  const osc52ClipboardQueryEnabled = useSettingsStore((s) => s.osc52ClipboardQueryEnabled);
  const update = useSettingsStore((s) => s.update);
  const [recording, setRecording] = useState<ShortcutAction | null>(null);

  const currentTabSwitchModifier = useMemo<TabSwitchShortcutModifier | null>(() => {
    const option = TAB_SWITCH_OPTIONS.find(
      (opt) => shortcuts.prevTab === `${opt.value}+ArrowLeft` && shortcuts.nextTab === `${opt.value}+ArrowRight`
    );
    return option?.value ?? null;
  }, [shortcuts.prevTab, shortcuts.nextTab]);

  const updateTabSwitchModifier = useCallback(
    (modifier: TabSwitchShortcutModifier) => {
      void update("keyboardShortcuts", {
        ...shortcuts,
        prevTab: `${modifier}+ArrowLeft`,
        nextTab: `${modifier}+ArrowRight`,
      });
      setRecording(null);
    },
    [shortcuts, update]
  );

  const handleRecord = useCallback(
    (event: KeyboardEvent) => {
      if (!recording) return;
      event.preventDefault();
      event.stopPropagation();
      const combo = eventToCombo(event);
      if (!combo) return;
      const next: KeyboardShortcutMap = { ...shortcuts, [recording]: combo };
      void update("keyboardShortcuts", next);
      setRecording(null);
    },
    [recording, shortcuts, update]
  );

  useEffect(() => {
    if (!recording) return;
    window.addEventListener("keydown", handleRecord, true);
    return () => window.removeEventListener("keydown", handleRecord, true);
  }, [recording, handleRecord]);

  const resetDefaults = () => {
    void update("keyboardShortcuts", DEFAULT_KEYBOARD_SHORTCUTS);
    setRecording(null);
  };

  const clearShortcut = useCallback(
    (action: ShortcutAction) => {
      void update("keyboardShortcuts", { ...shortcuts, [action]: "" });
      setRecording(null);
    },
    [shortcuts, update]
  );

  const keyword = searchValue.trim().toLowerCase();
  const visibleActions = useMemo(() => {
    const all = Object.keys(SHORTCUT_LABELS) as ShortcutAction[];
    if (!keyword) return all;
    return all.filter((action) => t(SHORTCUT_LABELS[action]).toLowerCase().includes(keyword));
  }, [keyword, t]);

  const conflictMap = useMemo(() => {
    const comboToActions = new Map<string, ShortcutAction[]>();
    (Object.keys(SHORTCUT_LABELS) as ShortcutAction[]).forEach((action) => {
      const key = shortcuts[action].trim().toLowerCase();
      if (!key) return;
      const group = comboToActions.get(key) ?? [];
      group.push(action);
      comboToActions.set(key, group);
    });
    const conflictByAction = new Map<ShortcutAction, string>();
    comboToActions.forEach((actions) => {
      if (actions.length <= 1) return;
      actions.forEach((action) => {
        const peer = actions.find((candidate) => candidate !== action);
        if (peer) {
          conflictByAction.set(action, t("settings.shortcuts.conflictWith", { action: t(SHORTCUT_LABELS[peer]) }));
        }
      });
    });
    return conflictByAction;
  }, [shortcuts, t]);

  return (
    <Stack gap="md">
      <SettingsSection title={t("settings.shortcuts.terminalGroup")}>
        <Stack gap={0}>
          <SettingsRow
            title={t("settings.shortcuts.terminalKeys")}
            description={t("settings.shortcuts.terminalKeysDescription")}
          >
            <SegmentedControl
              size="xs"
              value={terminalNewlineShortcut}
              onChange={(value) => {
                if (value !== terminalNewlineShortcut) {
                  void update("terminalNewlineShortcut", value as TerminalNewlineShortcut);
                }
              }}
              data={TERMINAL_NEWLINE_OPTIONS}
              aria-label={t("settings.shortcuts.terminalNewlineAria")}
            />
          </SettingsRow>

          <SettingsRow
            title={t("settings.shortcuts.tabSwitch")}
            description={
              currentTabSwitchModifier === null ? (
                <Stack gap={2}>
                  <span>{t("settings.shortcuts.tabSwitchDescription")}</span>
                  <Text size="xs" c="var(--primary)">
                    {t("settings.shortcuts.customTabSwitch")}
                  </Text>
                </Stack>
              ) : (
                t("settings.shortcuts.tabSwitchDescription")
              )
            }
          >
            <Group gap="xs" wrap="wrap">
              {TAB_SWITCH_OPTIONS.map((opt) => {
                const active = currentTabSwitchModifier === opt.value;
                return (
                  <Button
                    key={opt.value}
                    type="button"
                    size="xs"
                    variant={active ? "light" : "default"}
                    color={active ? "cliPrimary" : "gray"}
                    onClick={() => {
                      if (!active) updateTabSwitchModifier(opt.value);
                    }}
                    aria-pressed={active}
                  >
                    {t(opt.labelKey)}
                  </Button>
                );
              })}
            </Group>
          </SettingsRow>
        </Stack>
      </SettingsSection>

      <SettingsSection title={t("settings.shortcuts.clipboardGroup")}>
        <Stack gap={0}>
          <SettingsRow
            title={t("settings.shortcuts.osc52ClipboardQuery")}
            description={t("settings.shortcuts.osc52ClipboardQueryDescription")}
          >
            <Switch
              color="cliPrimary"
              checked={osc52ClipboardQueryEnabled}
              onChange={(event) => void update("osc52ClipboardQueryEnabled", event.currentTarget.checked)}
              aria-label={t("settings.shortcuts.osc52ClipboardQueryAria")}
            />
          </SettingsRow>

          <SettingsRow
            title={t("settings.shortcuts.osc52Clipboard")}
            description={t("settings.shortcuts.osc52ClipboardDescription")}
          >
            <Switch
              color="cliPrimary"
              checked={osc52ClipboardEnabled}
              onChange={(event) => void update("osc52ClipboardEnabled", event.currentTarget.checked)}
              aria-label={t("settings.shortcuts.osc52ClipboardAria")}
            />
          </SettingsRow>
        </Stack>
      </SettingsSection>

      <SettingsSection
        title={t("settings.shortcuts.bindings")}
        actions={
          <Button type="button" size="xs" variant="default" onClick={resetDefaults}>
            {t("settings.shortcuts.resetDefault")}
          </Button>
        }
      >
        <Stack gap={0}>
          {visibleActions.map((action) => {
            const conflict = conflictMap.get(action);
            const isRecording = recording === action;
            return (
              <div
                key={action}
                className="settings-shortcut-row"
                data-conflict={conflict ? "true" : undefined}
              >
                <Box className="min-w-0 flex-1">
                  <Text size="sm" fw={500} c="var(--on-surface)">
                    {t(SHORTCUT_LABELS[action])}
                  </Text>
                  {conflict && (
                    <Text mt={2} size="xs" c="var(--warning)">
                      {conflict}
                    </Text>
                  )}
                </Box>
                <Group gap="xs" className="shrink-0">
                  {isRecording ? (
                    <>
                      <Badge color="cliPrimary" variant="filled" className="animate-pulse">
                        {t("settings.shortcuts.recording")}
                      </Badge>
                      <Button
                        type="button"
                        size="xs"
                        variant="default"
                        onClick={() => clearShortcut(action)}
                      >
                        {t("settings.shortcuts.clear")}
                      </Button>
                      <Button
                        type="button"
                        size="xs"
                        variant="subtle"
                        color="gray"
                        onClick={() => setRecording(null)}
                      >
                        {t("common.cancel")}
                      </Button>
                    </>
                  ) : (
                    <>
                      <Kbd
                        className="settings-kbd"
                        style={{ color: shortcuts[action].trim() ? "var(--on-surface)" : "var(--settings-muted)" }}
                      >
                        {shortcuts[action].trim() || t("settings.shortcuts.notSet")}
                      </Kbd>
                      <Button
                        type="button"
                        size="xs"
                        variant="default"
                        onClick={() => setRecording(action)}
                      >
                        {t("settings.shortcuts.change")}
                      </Button>
                    </>
                  )}
                </Group>
              </div>
            );
          })}
          {visibleActions.length === 0 && (
            <Box py="lg" ta="center">
              <Text size="xs" c="var(--settings-muted)">
                {t("settings.shortcuts.noMatches")}
              </Text>
            </Box>
          )}
        </Stack>
      </SettingsSection>
    </Stack>
  );
}
