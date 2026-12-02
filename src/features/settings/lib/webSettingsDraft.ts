export interface WebSettingsDraft<T> {
  values: T;
  baseline: T;
  revision: number;
  initialized: boolean;
  dirty: boolean;
}

type DraftAction<T> =
  | { type: "edit"; patch: Partial<T> }
  | { type: "status"; patch: Partial<T> }
  | { type: "saved"; patch: Partial<T>; revision: number }
  | { type: "reset" };

export function createWebSettingsDraft<T>(values: T): WebSettingsDraft<T> {
  return { values, baseline: values, revision: 0, initialized: false, dirty: false };
}

// 状态事件只初始化未编辑的表单；保存回执只应用到提交时的版本，避免覆盖期间的新输入。
export function webSettingsDraftReducer<T>(state: WebSettingsDraft<T>, action: DraftAction<T>): WebSettingsDraft<T> {
  if (action.type === "edit") {
    return { ...state, values: { ...state.values, ...action.patch }, revision: state.revision + 1, dirty: true };
  }
  if (action.type === "reset") {
    return { ...state, values: state.baseline, revision: state.revision + 1, dirty: false };
  }
  if (action.type === "saved") {
    const matched = action.revision === state.revision;
    const baseline = { ...state.baseline, ...action.patch };
    const values = matched ? { ...state.values, ...action.patch } : state.values;
    return {
      ...state,
      initialized: true,
      values,
      baseline: matched ? values : baseline,
      dirty: matched ? false : state.dirty,
    };
  }
  const sync = !state.initialized && state.revision === 0;
  const nextValues = sync ? { ...state.values, ...action.patch } : state.values;
  const nextBaseline = sync ? nextValues : state.baseline;
  return { ...state, initialized: true, values: nextValues, baseline: nextBaseline };
}
