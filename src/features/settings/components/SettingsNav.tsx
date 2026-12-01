import { Fragment, useMemo, useState } from "react";
import { X } from "lucide-react";
import { Search } from "../../../shared/ui/icons";
import { useI18n } from "../../../shared/i18n/index";
import { useSettingsStore } from "../../../shared/preferences/settingsStore";
import type { SettingsIconComponent } from "./SettingsIcons";

export interface SettingsNavTab<T extends string> {
  id: T;
  label: string;
  icon: SettingsIconComponent;
  group?: string;
  groupLabel?: string;
  keywords?: string;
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
  const [query, setQuery] = useState("");
  const normalizedQuery = query.trim().toLowerCase();

  const visibleSections = useMemo(() => {
    const filtered = normalizedQuery
      ? tabs.filter((tab) =>
          tab.label.toLowerCase().includes(normalizedQuery) ||
          tab.id.toLowerCase().includes(normalizedQuery) ||
          (tab.keywords?.toLowerCase().includes(normalizedQuery) ?? false),
        )
      : tabs;

    const sections: { groupKey: string; groupLabel?: string; items: SettingsNavTab<T>[] }[] = [];
    for (const tab of filtered) {
      const groupKey = tab.group ?? "";
      const last = sections[sections.length - 1];
      if (last && last.groupKey === groupKey) {
        last.items.push(tab);
      } else {
        sections.push({ groupKey, groupLabel: tab.groupLabel, items: [tab] });
      }
    }
    return sections;
  }, [normalizedQuery, tabs]);

  return (
    <aside className="ui-settings-nav settings-nav">
      <span className="settings-nav-title">
        {t("settings.navTitle")}
      </span>
      <div className="settings-nav-search">
        <Search size={13} strokeWidth={1.75} className="settings-nav-search-icon" aria-hidden="true" />
        <input
          type="text"
          value={query}
          onChange={(event) => setQuery(event.currentTarget.value)}
          onKeyDown={(event) => {
            if (event.key === "Escape" && query.length > 0) {
              event.preventDefault();
              event.stopPropagation();
              setQuery("");
            }
          }}
          placeholder={t("settings.nav.searchPlaceholder")}
          aria-label={t("settings.nav.searchPlaceholder")}
          className="settings-nav-search-input"
        />
        {query.length > 0 && (
          <button
            type="button"
            onClick={() => setQuery("")}
            className="settings-nav-search-clear"
            aria-label={t("settings.nav.searchClear")}
            title={t("settings.nav.searchClear")}
          >
            <X size={12} strokeWidth={1.75} aria-hidden="true" />
          </button>
        )}
      </div>
      <nav className="settings-nav-list" aria-label={t("settings.navTitle")}>
        {visibleSections.length === 0 ? (
          <div className="settings-nav-empty">{t("settings.nav.searchEmpty")}</div>
        ) : (
          visibleSections.map((section) => (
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
          ))
        )}
      </nav>
    </aside>
  );
}
