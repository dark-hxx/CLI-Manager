// CLI-Manager: forward lifecycle metadata only; never send prompt or message bodies.
import { spawnSync } from "node:child_process";
import type { ExtensionAPI } from "@mariozechner/pi-coding-agent";

export default function (pi: ExtensionAPI) {
  if (!process.env.CLI_MANAGER_AGENT_CHANNEL) return;
  const send = (event: string, sessionId: string) => {
    spawnSync(__BINARY__, ["--subagent-hook", "pi", event], {
      input: JSON.stringify({sessionId}), timeout: 2500,
      windowsHide: true, stdio: ["pipe", "ignore", "ignore"]
    });
  };
  pi.on("session_start", (_, ctx) => send("SessionStart", ctx.sessionManager.getSessionId()));
  pi.on("agent_start", (_, ctx) => send("UserPromptSubmit", ctx.sessionManager.getSessionId()));
  pi.on("agent_end", (_, ctx) => send("Stop", ctx.sessionManager.getSessionId()));
}
