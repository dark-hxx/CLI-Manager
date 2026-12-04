import { Fragment, useMemo } from "react";
import { useI18n } from "../../../shared/i18n/index";
import { useSettingsStore } from "../../../shared/preferences/settingsStore";
import type { SettingsIconComponent } from "./SettingsIcons";

export interface SettingsNavTab<T extends string> {
  id: T;
  label: string;
  icon: SettingsIconComponent;
  group?: string;
  groupLabel?: string;
}

interface SettingsNavProps<T extends string> {
  tabs: SettingsNavTab<T>[];
  activeTab: T;
  onChange: (tab: T) => void;
}

export function SettingsNav<T extends string>({ tabs, activeTab, onChange }: SettingsNavProps<T>) {
  const { t } = useI18n();
  const iconStyle = useSettingsStore((s) => s.settingsIconStyle);
  const refined = iconStyle === "refined";

  const sections = useMemo(() => {
    const grouped: { groupKey: string; groupLabel?: string; items: SettingsNavTab<T>[] }[] = [];
    for (const tab of tabs) {
      const groupKey = tab.group ?? "";
      const last = grouped[grouped.length - 1];
      if (last && last.groupKey === groupKey) {
        last.items.push(tab);
      } else {
        grouped.push({ groupKey, groupLabel: tab.groupLabel, items: [tab] });
      }
    }
    return grouped;
  }, [tabs]);

  return (
    <aside className="ui-settings-nav settings-nav">
      <span className="settings-nav-title">
        {t("settings.navTitle")}
      </span>
      <nav className="settings-nav-list" aria-label={t("settings.navTitle")}>
        {sections.map((section) => (
          <Fragment key={section.groupKey || "_default"}>
            {section.groupLabel && (
              <div className="settings-nav-group-label">{section.groupLabel}</div>
            )}
            {section.items.map((tab) => {
              const active = tab.id === activeTab;
              const Icon = tab.icon;
              return (
                <button
                  key={tab.id}
                  type="button"
                  onClick={() => onChange(tab.id)}
                  className="settings-nav-item"
                  data-selected={active}
                  data-icon-style={iconStyle}
                  aria-pressed={active}
                >
                  {refined ? (
                    <Icon size={18} className="shrink-0" aria-hidden="true" />
                  ) : (
                    <Icon size={17} strokeWidth={1.65} className="shrink-0" aria-hidden="true" />
                  )}
                  <span className="truncate">{tab.label}</span>
                </button>
              );
            })}
          </Fragment>
        ))}
      </nav>
    </aside>
  );
}
