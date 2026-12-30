// CLI-Manager OpenCode bridge: scoped root session signals only. No message text leaves OpenCode.
import { spawn } from "node:child_process";

const enabled = __MASK__;
const ROOT = /^ses_[A-Za-z0-9]+$/;

function idOf(value) {
  return typeof value === "string" && ROOT.test(value.trim()) ? value.trim() : null;
}

export const CliManagerSessionBridge = async () => {
  if (!process.env.CLI_MANAGER_AGENT_CHANNEL || process.env.CLI_MANAGER_AGENT_CHANNEL === "disabled") {
    return {};
  }
  const children = new Set();
  const deleted = new Set();
  let lastRoot = null;
  let lastSent = "";
  let queue = Promise.resolve();

  const send = (name, id) => {
    const key = `${id}:${name}`;
    if (lastSent === key) return;
    lastSent = key;
    queue = queue.then(() => new Promise((done) => {
      const child = spawn(__BINARY__, ["--subagent-hook", "opencode", name], {
        timeout: 2500, windowsHide: true, stdio: ["pipe", "ignore", "ignore"],
      });
      child.on("error", () => done());
      child.on("close", () => done());
      child.stdin.on("error", () => {});
      child.stdin.end(JSON.stringify({ sessionId: id }));
    })).catch(() => {});
  };

  return {
    event: async (input) => {
      const ev = input?.event ?? input;
      const type = typeof ev?.type === "string" ? ev.type.trim() : "";
      const props = ev?.properties ?? {};
      const id = idOf(props.sessionID) ?? idOf(props.info?.id);
      if (!id) return;
      if (type === "session.deleted") {
        deleted.add(id);
        if (lastRoot === id) lastRoot = null;
        return;
      }
      if (idOf(props.info?.parentID) || idOf(props.parentID)) {
        children.add(id);
        return;
      }
      if (children.has(id) || deleted.has(id)) return;
      if (type === "session.created") {
        lastRoot = id;
        if (enabled & 1) send("SessionStart", id);
        return;
      }
      if (lastRoot && lastRoot !== id) return;
      lastRoot = id;
      if (type === "session.idle") {
        if (enabled & 4) send("Stop", id);
        return;
      }
      if (type === "session.error") {
        if (enabled & 4) send("StopFailure", id);
        return;
      }
      if (type !== "session.status" && type !== "session.updated") return;
      const status = props.status?.type ?? props.status ?? props.info?.status;
      if ((status === "busy" || status === "running") && (enabled & 2)) {
        send("UserPromptSubmit", id);
      } else if (status === "idle" && (enabled & 4)) {
        send("Stop", id);
      } else if ((status === "error" || status === "failed") && (enabled & 4)) {
        send("StopFailure", id);
      }
    },
  };
};
