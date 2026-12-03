import { useId } from "react";
import { ChevronDown, ChevronUp, Circle, CircleCheck, CircleDashed, CircleDot, ListTodo } from "lucide-react";
import { fill, type Translate } from "./i18n";
import type { SessionTodos } from "./tools";

/** Collapsible task progress drawer docked above the session composer. */
export function TaskDrawer({ todos, open, onToggle, t }: {
  todos: SessionTodos; open: boolean; onToggle: () => void; t: Translate;
}) {
  const listId = useId();
  const pct = Math.round((todos.done / Math.max(1, todos.total)) * 100);
  return <section className={`tap-task-card${open ? " is-open" : ""}`} aria-label={t("taskList")}>
    <button type="button" className="tap-task-head" aria-expanded={open} aria-controls={listId}
      aria-label={t(open ? "taskCollapse" : "taskExpand")} onClick={onToggle}>
      <ListTodo size={15} className="tap-task-icon" aria-hidden />
      <span className="tap-task-label">{fill(t("taskProgress"), { done: todos.done, total: todos.total })}</span>
      <span className="tap-task-meter" aria-hidden>
        <i style={{ width: `${pct}%` }} />
      </span>
      {todos.current && <span className="tap-task-current">{todos.current.text}</span>}
      {open ? <ChevronUp size={15} className="tap-task-chevron" aria-hidden />
        : <ChevronDown size={15} className="tap-task-chevron" aria-hidden />}
    </button>
    <ul id={listId} className="tap-task-list" hidden={!open}>
      {todos.items.map((item, index) => {
        const known = item.status === "completed" || item.status === "in_progress" || item.status === "pending";
        const Icon = item.status === "completed" ? CircleCheck : item.status === "in_progress" ? CircleDot
          : known ? Circle : CircleDashed;
        const status = item.status === "completed" ? t("todoCompleted") : item.status === "in_progress" ? t("todoInProgress")
          : known ? t("todoPending") : item.status;
        return <li key={index} className={`is-${known ? item.status : "other"}`}>
          <Icon size={14} role="img" aria-label={status} />
          <span>{item.text}</span>
          {!known && <small>{item.status}</small>}
        </li>;
      })}
    </ul>
  </section>;
}

/** Compact floating chip on the terminal overlay showing task completion progress. */
export function TerminalTaskPill({ todos, active, onClick, t }: {
  todos: SessionTodos; active: boolean; onClick: () => void; t: Translate;
}) {
  const label = fill(t("taskProgress"), { done: todos.done, total: todos.total });
  return <button type="button" className={`tap-terminal-chip tap-terminal-task-pill${active ? " is-active" : ""}`}
    aria-pressed={active} aria-label={label} title={label} onClick={onClick}>
    <CircleDot size={12} aria-hidden />
    <span>{todos.done}/{todos.total}</span>
  </button>;
}
