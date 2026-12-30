// CLI-Manager Pi bridge: scoped, ordered lifecycle signals only. No message text leaves Pi.
import { spawn } from "node:child_process";
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";

const enabled = __MASK__;
export default function (pi: ExtensionAPI) {
  if (!process.env.CLI_MANAGER_AGENT_CHANNEL || process.env.CLI_MANAGER_AGENT_CHANNEL === "disabled") return;
  const host = globalThis as typeof globalThis & { cliManagerLease?: symbol };
  if (host.cliManagerLease || (process.env.CLI_MANAGER_PI_PID && process.env.CLI_MANAGER_PI_PID !== String(process.pid))) return;
  process.env.CLI_MANAGER_PI_PID = String(process.pid);
  const owner = host.cliManagerLease = Symbol();
  let session = "", turn = 0, active = false, failure = "";
  let reported = false, settle: ReturnType<typeof setTimeout> | undefined;
  let queue = Promise.resolve();
  const send = (name: string) => {
    const id = session;
    queue = queue.then(() => new Promise<void>(done => {
      if (host.cliManagerLease !== owner || id !== session) return done();
      const child = spawn(__BINARY__, ["--subagent-hook", "pi", name], {
        timeout: 2500, windowsHide: true, stdio: ["pipe", "ignore", "ignore"]
      });
      child.on("error", () => done());
      child.on("close", () => done());
      child.stdin.on("error", () => {});
      child.stdin.end(JSON.stringify({sessionId:id}));
    })).catch(() => {});
  };
  const owns = (id: string) => host.cliManagerLease === owner && id === session;
  pi.on("session_start", (_, ctx) => {
    if (host.cliManagerLease !== owner) return;
    session = ctx.sessionManager.getSessionId();
    clearTimeout(settle);
    ++turn;
    active = false;
    if (enabled & 1) send("SessionStart");
  });
  pi.on("session_shutdown", (event, ctx) => {
    if (!owns(ctx.sessionManager.getSessionId())) return;
    clearTimeout(settle);
    ++turn;
    active = false;
    if (!event.reason || event.reason === "reload" || event.reason === "quit") delete host.cliManagerLease;
  });
  const begin = () => {
    clearTimeout(settle);
    reported = false;
    ++turn;
    active = true;
    failure = "";
  };
  pi.on("before_agent_start", (_, ctx) => {
    if (owns(ctx.sessionManager.getSessionId())) begin();
  });
  pi.on("agent_start", (_, ctx) => {
    if (!owns(ctx.sessionManager.getSessionId())) return;
    clearTimeout(settle);
    if (!active) begin();
    if ((enabled & 2) && !reported) {
      reported = true;
      send("UserPromptSubmit");
    }
  });
  pi.on("message_end", (event, ctx) => {
    if (owns(ctx.sessionManager.getSessionId()) && event.message.role === "assistant") {
      const reason = event.message.stopReason;
      failure = reason === "error" ? "StopFailure" : reason === "aborted" ? "Interrupt" : "";
    }
  });
  pi.on("agent_settled", (event, ctx) => {
    const generation = turn;
    if (!owns(ctx.sessionManager.getSessionId()) || !active) return;
    clearTimeout(settle);
    settle = setTimeout(() => {
      if (!owns(ctx.sessionManager.getSessionId()) || !active || generation !== turn || !ctx.isIdle() || ctx.hasPendingMessages()) return;
      active = false;
      if (enabled & 4) send(event.aborted ? "Interrupt" : failure || "Stop");
    }, 0);
  });
}
