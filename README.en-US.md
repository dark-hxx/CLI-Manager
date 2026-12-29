# CLI-Manager

> **Language**: English | [简体中文](README.md)

<div align="center">

**Native Rust + GPUI Multi-Project AI CLI Workspace**

[![Rust](https://img.shields.io/badge/Rust-edition%202024-orange?logo=rust)](rust-toolchain.toml)
[![GPUI](https://img.shields.io/badge/GPUI-0.3-blue)](Cargo.toml)
[![Platform](https://img.shields.io/badge/platform-Windows%20x64%20%7C%20macOS%20Preview-lightgrey)](https://github.com/dark-hxx/CLI-Manager)
[![License: AGPL-3.0-or-later](https://img.shields.io/badge/License-AGPL--3.0--or--later-blue)](LICENSE)

A native desktop workspace for parallel AI CLI development, without Tauri or WebView

[Preview](#-preview) • [Highlights](#-core-highlights) • [Quick Start](#-quick-start) • [Local Data](#-local-data-and-uninstall) • [Docs](#-documentation-and-scope) • [Community](#-community)

</div>

---

## 💡 Overview

CLI-Manager is a native desktop AI CLI workspace built with **Rust + GPUI**. It unifies built-in conversation mode, multi-pane terminal workspaces, Hook notifications and subagent splits, 13-source session history and usage analytics, provider failover relays, built-in file / Git tools, and a signed local plugin ecosystem.

> **Platform support**: Windows x64 (primary verified and released target) | macOS Apple Silicon (source adaptation and local developer preview; no formal installer released yet)

- ✅ **Native desktop performance** — Rendered directly in Rust + GPUI without WebView or React; ships bundled ConPTY and OpenConsole on Windows
- ✅ **Built-in conversation mode** — Interact with Claude Code, Codex, and Antigravity CLI in a chat timeline and switch back to the raw terminal anytime
- ✅ **Multi-project & nested splits** — Workspan layouts, cross-pane tab dragging, clean-exit split snapshot restore, and Windows Explorer context-menu launch
- ✅ **Hook alerts & subagent splits** — Native Hook bridge for 7 CLIs, desktop toasts, 11 third-party push channels, and automatic Claude / Codex subagent splits
- ✅ **13-source history & usage analytics** — Global search, change Diff view, multi-CLI native resume, analytics dashboard, and bottom-bar plan/balance quotas
- ✅ **Provider catalog & failover relay** — Native Codex / Claude Code providers, OS-encrypted keys, CC Switch import, and up to 8-provider loopback failover queues
- ✅ **Built-in file & Git tools** — Multi-tab code editor, Markdown / image preview, read-only Git Diff tabs, and local commits
- ✅ **Signed plugins & Theme Store** — Ed25519-verified `.fdplug` packages, built-in Claude + 24 classic palettes, and standalone plugins such as Tap Code

---

## 📸 Preview

<p align="center">
  <img src="docs/img/main-workspace.png" alt="FarDock main workspace: Workspan split panes, project groups, and live usage stats" width="96%" />
</p>
<p align="center"><sub>Main Workspace: project groups on the left, Workspan split terminals in the center, live session stats, token trends, and context composition on the right</sub></p>

<table>
  <tr>
    <td width="50%" valign="top">
      <p align="center"><img src="docs/img/conversation-mode.png" alt="Conversation Mode & Git Diff" width="100%" /></p>
      <p align="center"><strong>💬 Conversation Mode & Git Diff</strong><br /><sub>Structured bubbles, tool calls, Thinking blocks, and workspace diff side by side</sub></p>
    </td>
    <td width="50%" valign="top">
      <p align="center"><img src="docs/img/usage-analytics.png" alt="Usage & Model Cost Analytics" width="100%" /></p>
      <p align="center"><strong>📊 Usage & Cost Analytics</strong><br /><sub>Token breakdown, cache hit ratio, cost estimation, and usage trend charts</sub></p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <p align="center"><img src="docs/img/session-history.png" alt="Cross-CLI Session History & Search" width="100%" /></p>
      <p align="center"><strong>🕘 Cross-CLI Session History</strong><br /><sub>Unified session archive across CLIs with timeline search and quick resume</sub></p>
    </td>
    <td width="50%" valign="top">
      <p align="center"><img src="docs/img/theme-store.png" alt="Theme Store & Built-in Palettes" width="100%" /></p>
      <p align="center"><strong>🎨 Theme Store & Palettes</strong><br /><sub>Built-in Claude theme plus 24 classic palettes with instant light/dark switching</sub></p>
    </td>
  </tr>
</table>

---

## ✨ Core Highlights

### 💬 Built-in Conversation Mode & Terminal Workspace

- **Built-in conversation mode**: Supports Claude Code, Codex, and Antigravity CLI with collapsed round steps, outcome cards, prompt ticks, choice cards, `@` file references, image/long-paste pills, model and reasoning-effort sliders, queue/interrupt sending, and a pixel companion. Switch back to the terminal view anytime. See [Conversation Mode](docs/对话模式.md).
- **Terminal & Workspan**: Arbitrary nested splits with drag-and-drop, clean-exit snapshot restore, in-app background tabs, Windows bundled ConPTY + OpenConsole (improving Codex screen rendering), wrapped HTTP(S) / file link click-through, image pasting (`Ctrl+V` / `Alt+V`), and answer preview with Markdown, RaTeX math, and offline syntax highlighting.

<a id="subagents"></a>
### 🔔 Hook Bridge, Live Stats & Subagents

- **Hook bridge & subagent splits**: Manage local Hooks, diagnostics, and legacy `fardock.exe` callback repair under **Settings → Hook** for Claude Code, Codex, Kimi Code, Pi, Grok Build, OpenCode, and Antigravity CLI; automatic split views for local Claude Code / Codex subagents. Remove or repair Hooks before moving or uninstalling the app; managed Codex retains `fardock-p-*.config.toml` in the chosen Codex directory.
- **Live stats & notifications**: Sidebar displays live tokens, context composition, tool calls, and estimated cost; the bottom info bar queries built-in official accounts plus 17 third-party plan/balance APIs; supports desktop notifications and 11 webhook/push targets (DingTalk, Feishu, WeCom, Bark, Telegram, ntfy, etc.).

### 📜 Session History, Usage Analytics & CLI Status Line

- **History & resume**: Indexes 13 local CLI / agent history sources with global search (`Ctrl+K`), favorites/tags, change Diff view, and native resume across 8 CLIs.
- **Analytics & status line**: Usage Overview and Request Logs with token breakdown, activity heatmap, 24-hour distribution, and LiteLLM / OpenRouter price sync; visual status line builder for Claude Code (19 fields), Antigravity CLI (29 fields), and Codex (29 native fields) with 24 preset slots.

### 🔄 Provider Catalog, Failover Relay & 3-Tier Proxy

- **Provider management**: Native Codex / Claude Code provider catalog, shared Common Config (TOML / JSON), up to 32 encrypted API keys (DPAPI / Keychain), CC Switch read-only DB import, and previewed Global Provider apply/restore.
- **Failover & proxy**: Local loopback routing queue and automatic failover relay (up to 8 providers with retries and cooldown probing); 3-tier proxy across global, 14 agents, and per-project overrides (HTTP(S) / SOCKS5(H)).

### 🗂️ Project Management, Files & Git Tools

- **Project workflow**: Multi-level folder tree with drag reordering, batch launch, `Ctrl+P` command palette, 3-scope command templates, and Windows Explorer right-click launch.
- **Files & Git**: Built-in file tree, multi-tab code editor, Markdown / image preview, drag-to-terminal AI path insertion, grouped Git changes, central read-only Diff tabs, per-file staging, local commit, and Git log viewer.

### 🧩 Plugin Marketplace, Theme Store & Extensions

- **Local plugins & marketplace**: Supports `.fdplug` packages and the official signed catalog (`dark-hxx/CLI-Manager-plugins`) with Ed25519 verification, custom developer trust, and isolated plugin processes. See [Local Plugins](docs/本地插件.md).
- **Theme Store & standalone plugins**: Built-in Claude theme plus 24 classic palettes with a "Workbench follows theme" toggle; mobile access is provided by the standalone [Tap Code](examples/plugins/tap-code/README.md) plugin (Windows x64), and desktop pets by the standalone [Mikan](examples/plugins/desktop-pet/README.md) plugin example.

---

## 🛠️ Tech Stack

- **Desktop framework**: Rust (edition 2024; see [rust-toolchain.toml](rust-toolchain.toml)) + GPUI 0.3
- **Terminal & rendering**: `alacritty_terminal` + native PTY (Windows bundled ConPTY / OpenConsole), `pulldown-cmark`, `RaTeX`, `syntect` & `two-face`
- **Networking, verification & storage**: `tokio`, `hyper`, `reqwest` (rustls), `ed25519-dalek`, Windows DPAPI / macOS Keychain encryption, `workspace.json` (v11), and incremental `usage-v1.sqlite` cache

---

## 🚀 Quick Start

### Option 1: Download Releases

Download the latest Windows x64 installer or portable ZIP from [GitHub Releases](https://github.com/dark-hxx/CLI-Manager/releases/latest). See [CHANGELOG.md](CHANGELOG.md) for release notes.

### Option 2: Run from Source

- **Windows x64**: Install Rust (matching [rust-toolchain.toml](rust-toolchain.toml)), MSVC, and the Windows SDK, then run from the repository root:

  ```powershell
  cargo run --locked
  ```

  The debug binary is built at `target\debug\cli-manager.exe`. With Python 3 and NSIS 3 installed, run `.\scripts\package.ps1 -Profile dev` to build versioned test packages.

- **macOS (Apple Silicon local preview, unnotarized)**: Requires Rust, Xcode (with Metal toolchain), and Python 3 (plus Node.js 22.6+ for Pi extension verification when packaging):

  ```bash
  FARDOCK_HOME="$(mktemp -d)" cargo run --locked
  bash scripts/package-macos.sh
  ```

- **Common checks**: `cargo fmt --all -- --check`, `cargo check --workspace --locked`, `cargo test --workspace --locked`.

---

<a id="local-data-and-uninstall"></a>
## 💾 Local Data and Uninstall

- **Data directory**: Windows stores `data/workspace.json` next to the executable by default; macOS preview uses `~/Library/Application Support/CLI-Manager-GPUI`. Set `FARDOCK_HOME` to an absolute path on either platform to isolate data (Windows DPAPI and macOS Keychain ciphertexts are incompatible—do not share one data directory across OSes).
- **Compatibility & uninstall**: Workspace v11 reads v1–v10 and backs up legacy files before upgrading; uninstalling keeps user data by default unless deletion is checked. On Windows, you can toggle **Windows terminal compatibility fix** in **Settings → Terminal → Terminal behavior** and restart to switch back to the OS default runtime.

---

## 🔑 Default Shortcuts

| Shortcut | Action |
|---|---|
| `Ctrl+P` | Open command palette |
| `Ctrl+K` | Open session history |
| `Ctrl+O` | Open project folder (passed through to CLI when terminal is focused) |
| `Ctrl+Shift+T` | New terminal |
| `Ctrl+W` | Close active session |
| `Ctrl+Shift+D` | Split / unsplit pane |
| `Alt+←` / `Alt+→` | Cycle tabs (`Alt+Arrow` focuses split panes first when split; `Ctrl+Tab` cycles across panes) |
| `Ctrl+B` | Toggle sidebar |
| `Ctrl+F` | Find in terminal or document |
| `Ctrl+Home` / `Ctrl+End` / `PageUp` / `PageDown` | Terminal scrollback navigation |
| `F11` | Terminal fullscreen |
| `Ctrl+,` / `Esc` | Open settings / return to workspace |

> All 21 editable shortcuts can be customized in **Settings → Keyboard shortcuts** (`Cmd` / `Option` on macOS).

---

## 📚 Documentation and Scope

- **Features & design**: [Feature Matrix](docs/功能清单.md) · [Conversation Mode](docs/对话模式.md) · [Local Plugins](docs/本地插件.md) · [GPUI Migration Plan](docs/GPUI界面迁移与验收.md)
- **Plugins & SDK**: [Tap Code Plugin](examples/plugins/tap-code/README.md) · [Mikan Desktop Pet](examples/plugins/desktop-pet/README.md) · [Plugin SDK](plugin-sdk/README.md) · [Plugin Store Guide](plugin-store/README.md)
- **Releases, verification & attribution**: [Changelog](CHANGELOG.md) · [Verification & Limits](verification.md) · [Asset Provenance](assets/README.md) · [Development Guide](AGENTS.md)

> **Current branch scope**: The GPUI branch focuses on native local workflows and does not build in SSH host management, Git Worktree wizards, WebDAV cloud sync, cross-exit background daemons, or built-in MCP / Skills management; mobile access (Tap Code) and desktop pets (Mikan) are decoupled into standalone plugins. See [Feature Matrix](docs/功能清单.md) and [Verification & Limits](verification.md) for exact coverage and tested boundaries.

---

## 💬 Community

<div align="center">
<table>
<tr>
<th align="center">Author's WeChat</th>
<th align="center">CLI-Manager WeChat Group</th>
</tr>
<tr>
<td align="center">
  <img src="docs/img/wechat.jpg" height="280" alt="Author's personal WeChat QR code" />
</td>
<td align="center">
  <img src="docs/img/wechat-group-qr.png" height="280" alt="CLI-Manager WeChat group QR code" />
</td>
</tr>
<tr>
<td align="center"><sub>Please add the note <code>cli-manager</code> when adding the author.</sub></td>
<td align="center"><sub>Welcome to join the discussion.</sub></td>
</tr>
</table>
</div>

---

## 🎉 Acknowledgements

This project was promoted in the [LINUX DO](https://linux.do/) community. Thanks to the LINUX DO community for supporting and recognizing open-source projects.

---

## 📄 License

CLI-Manager is dual-licensed:

- **Open source**: [AGPL-3.0-or-later](LICENSE). Companies and individuals may use, study, modify, distribute, and provide network access to CLI-Manager under the AGPL terms.
- **Commercial**: Proprietary integration, closed-source modifications, internal productization where AGPL obligations are not acceptable, commercial redistribution, or hosted/managed offerings under proprietary terms require a separate commercial license. See [COMMERCIAL-LICENSE.md](COMMERCIAL-LICENSE.md).

Copyright © 2026 dark-hxx. See [NOTICE](NOTICE).

Ordinary use of the unmodified application does not require a commercial license. Open-source use that complies with AGPL-3.0-or-later does not require a commercial license.

---

## ⭐ Star History

<p align="center">
  <a href="https://www.star-history.com/?repos=dark-hxx%2FCLI-Manager&type=date&legend=top-left">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=dark-hxx/CLI-Manager&type=date&theme=dark&legend=top-left&sealed_token=yMb1FSvSFz9fR9h9JP66BSxsU5qTaxdVJhvVj9VVFTP-2EXQ-dKINdBrzJmByEJ542IYvMXVQOvabZJv8JIEMUUosdPAKlbfQIQbuP9pnRvVtSogPwHzdw" />
      <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/chart?repos=dark-hxx/CLI-Manager&type=date&legend=top-left&sealed_token=yMb1FSvSFz9fR9h9JP66BSxsU5qTaxdVJhvVj9VVFTP-2EXQ-dKINdBrzJmByEJ542IYvMXVQOvabZJv8JIEMUUosdPAKlbfQIQbuP9pnRvVtSogPwHzdw" />
      <img alt="CLI-Manager Star History Chart" src="https://api.star-history.com/chart?repos=dark-hxx/CLI-Manager&type=date&legend=top-left&sealed_token=yMb1FSvSFz9fR9h9JP66BSxsU5qTaxdVJhvVj9VVFTP-2EXQ-dKINdBrzJmByEJ542IYvMXVQOvabZJv8JIEMUUosdPAKlbfQIQbuP9pnRvVtSogPwHzdw" />
    </picture>
  </a>
</p>

---

<div align="center">

**⭐ If this project helps you, a Star is appreciated.**

[Submit Issue](https://github.com/dark-hxx/CLI-Manager/issues) • [Contribute](https://github.com/dark-hxx/CLI-Manager/pulls) • [Feature Matrix](docs/功能清单.md)

</div>
