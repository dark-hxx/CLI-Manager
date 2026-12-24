import { useEffect, useState } from "react";
import { fetchContextComposition, type ContextComposition } from "../../history/api/contextComposition";
import { debugConsoleError } from "../../../shared/platform/debugConsole";
import type { HistorySessionDetail } from "../../../shared/types/index";

interface CompositionState {
  scopeKey: string;
  value: ContextComposition | null;
  failed: boolean;
}

// 仅在会话文件变化或手动刷新时请求；结果带作用域，切换会话后旧数据与迟到响应都不会显示。
export function useContextComposition(session: HistorySessionDetail | null, enabled: boolean, refreshSeq: number) {
  const [state, setState] = useState<CompositionState | null>(null);
  const filePath = session?.file_path ?? "";
  const projectKey = session?.project_key ?? "";
  const source = session?.source ?? null;
  const updatedAt = session?.updated_at ?? 0;
  const fileSize = session?.file_size ?? 0;
  const scopeKey = source && filePath ? JSON.stringify([source, filePath]) : "";

  useEffect(() => {
    if (!enabled || !source || !filePath) return;
    let cancelled = false;
    fetchContextComposition({ filePath, source, projectKey })
      .then((value) => {
        if (!cancelled) setState({ scopeKey, value, failed: false });
      })
      .catch((error: unknown) => {
        if (cancelled) return;
        debugConsoleError("Failed to load context composition:", error);
        // 瞬时失败保留同一会话的上次结果，避免卡片闪空。
        setState((current) => ({ scopeKey, value: current?.scopeKey === scopeKey ? current.value : null, failed: true }));
      });
    return () => {
      cancelled = true;
    };
    // updatedAt 与 fileSize 是文件变化信号，变化时重新请求。
  }, [enabled, filePath, fileSize, projectKey, refreshSeq, scopeKey, source, updatedAt]);

  const current = scopeKey && state?.scopeKey === scopeKey ? state : null;
  return { composition: current?.value ?? null, failed: current?.failed ?? false };
}
